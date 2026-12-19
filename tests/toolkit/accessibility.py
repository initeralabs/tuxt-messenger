# SPDX-License-Identifier: MPL-2.0
"""Inspect synthetic toolkit fixtures on isolated headless Wayland and AT-SPI buses."""
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import time


def wait_for(test):
    for _ in range(100):
        if test():
            return
        time.sleep(0.05)
    raise RuntimeError("Private fixture did not become ready")


def run(root, binaries):
    helpers = runpy.run_path(str(Path(__file__).with_name("headless.py")))
    process = helpers["process"]
    config = root / "sway.conf"
    config.write_text("output * mode 1280x800 scale 1.25\nxwayland disable\n")
    session, access = root / "session", root / "access"
    env = dict(HOME=str(root), XDG_RUNTIME_DIR=str(root), PATH="/usr/bin:/bin",
               WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_LIBINPUT_NO_DEVICES="1",
               DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={root}/absent",
               DBUS_SESSION_BUS_ADDRESS=f"unix:path={session}", GDK_BACKEND="wayland",
               GSK_RENDERER="cairo", ICED_BACKEND="tiny-skia", LANG="C.UTF-8",
               GTK_A11Y="atspi", AT_SPI_BUS_ADDRESS=f"unix:path={access}",
               GSETTINGS_BACKEND="memory", LIBGL_ALWAYS_SOFTWARE="1")

    def bus(path, kind):
        conf = path.with_suffix(".conf")
        conf.write_text(f"""<busconfig>
          <type>{kind}</type><listen>unix:path={path}</listen><auth>EXTERNAL</auth>
          <policy context="default">
            <allow user="{os.getuid()}"/><allow own="*"/>
            <allow send_destination="*"/><allow receive_sender="*"/>
          </policy></busconfig>""")
        return process(env, "dbus-daemon", "--nofork", f"--config-file={conf}")

    def command(*args):
        return subprocess.run(args, env=env, check=True, timeout=4, capture_output=True).stdout

    with bus(session, "session"), bus(access, "accessibility"):
        wait_for(lambda: session.exists() and access.exists())
        with process(env, "/usr/lib/at-spi2-registryd"), process(env, "sway", "-c", config) as compositor:
            def ready():
                sockets = list(root.glob(f"sway-ipc.*.{compositor.pid}.sock"))
                displays = [p for p in root.glob("wayland-*") if p.is_socket()]
                if sockets and displays:
                    env.update(SWAYSOCK=str(sockets[0]), WAYLAND_DISPLAY=displays[0].name)
                    return True

            wait_for(ready)
            wait_for(lambda: b"org.a11y.atspi.Registry" in command(
                "busctl", "--address=" + env["AT_SPI_BUS_ADDRESS"], "--no-pager", "list"))
            for name, binary in zip(("gtk4", "iced"), binaries, strict=True):
                with process(env, binary) as child:
                    def mapped():
                        tree = json.loads(command("swaymsg", "-t", "get_tree", "-r"))
                        return helpers["contains"](tree, child.pid)

                    def snapshot(action=False):
                        # Import libatspi only inside the private environment.
                        data = command("/usr/bin/python3", "-I", "-B", "-c",
                                       "import runpy,sys;runpy.run_path(sys.argv[1])['probe']("
                                       "int(sys.argv[2]),sys.argv[3]=='group')",
                                       __file__, str(child.pid), "group" if action else "")
                        return json.loads(data)

                    wait_for(mapped)
                    time.sleep(1)
                    initial = snapshot()
                    print(name, "direct", initial, flush=True)
                    if name == "gtk4" and (initial.get("fields") != ["draft", "history", "search"]
                                           or initial["editable"] != 2 or initial["named_buttons"] != 7
                                           or not initial["schedule_sensitive"]):
                        raise RuntimeError("Missing GTK direct controls on private AT-SPI bus")
                    events = subprocess.run(
                        ["/usr/bin/python3", "-I", "-B", "-c",
                         "import runpy,sys;runpy.run_path(sys.argv[1])['listen'](int(sys.argv[2]))",
                         __file__, str(child.pid)], env=env, check=True, timeout=18,
                        stdout=subprocess.PIPE)
                    observed = json.loads(events.stdout)
                    print(name, "events", observed, flush=True)
                    if name == "gtk4" and (
                            observed["focus"][-3:] != ["draft", "search", "history"]
                            or observed["announcements"] != ["queued", "incoming", "uncertain"]
                            or not observed.get("uncertain") or not observed.get("incoming")
                            or observed["errors"]):
                        raise RuntimeError("Unexpected GTK AT-SPI events or history")
                    for step, key in (("draft", "F8"), ("search", "F9")):
                        # Keep the virtual keyboard attached during the state query.
                        with process(env, "wtype", "-s", "250", "-k", key, "-s", "5000") as keyboard:
                            time.sleep(0.75)
                            if keyboard.poll() is not None:
                                raise RuntimeError("Virtual keyboard unavailable")
                            sample = snapshot(step == "search")
                            print(name, step, sample, flush=True)
                    if name == "gtk4" and not sample.get("group_action"):
                        raise RuntimeError("GTK Group action unavailable")
                    if sample.get("group_action"):
                        time.sleep(0.6)
                        group = snapshot()
                        print(name, "after_group_action", group, flush=True)
                        if name == "gtk4" and (group.get("fields") != ["history", "search"]
                                               or group["editable"] != 1 or group["named_buttons"] != 7
                                               or group["schedule_sensitive"] or not group["read_only_notice"]):
                            raise RuntimeError("Unexpected GTK read-only controls")
                    if not mapped():
                        raise RuntimeError("Fixture exited during AT-SPI inspection")


def listen(pid):
    # Use a live listener to distinguish focus events from sampled state.
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib
    Atspi.set_timeout(1000, 1000)
    desktop = Atspi.get_desktop(0)
    result = dict(focus=[], announcements=[], history_updates=0, summary_updates=0)
    known = {"Message draft": "draft", "Search messages": "search",
             "Message history": "history", "Direct": "direct", "Group": "group"}
    errors = []

    def event(change, *_):
        try:
            node = change.source
            if node.get_process_id() != pid:
                return
            if change.type == "object:state-changed:focused" and change.detail1:
                result["focus"].append(known.get(node.get_name(), "other"))
            if change.type.startswith("object:announcement"):
                allowed = {"Message queued": "queued", "New message": "incoming",
                           "Submission uncertain": "uncertain", "Group is read only": "group"}
                result["announcements"].append(allowed.get(change.any_data, "unexpected"))
            if change.type.startswith("object:text-changed") and node.get_name() == "Message history":
                result["history_updates"] += 1
            if (change.type.startswith("object:property-change:accessible-name")
                    and node.get_role() == Atspi.Role.LABEL and node.get_name().startswith("Unread ")):
                result["summary_updates"] += 1
        except GLib.Error:
            errors.append(True)

    listener = Atspi.EventListener.new(event)
    for pattern in ("object:state-changed:focused", "object:announcement",
                    "object:text-changed", "object:property-change:accessible-name"):
        if not listener.register(pattern):
            raise RuntimeError("Could not subscribe to AT-SPI")
    loop = GLib.MainLoop()
    GLib.timeout_add(5200, loop.quit)
    keys = ["wtype", "-s", "400"]
    for key in ("F8", "F9", "Tab", "F3", "F4", "F5", "F5"):
        keys.extend(["-k", key, "-s", "550"])
    with subprocess.Popen(keys) as keyboard:
        loop.run()
        if keyboard.wait(timeout=2) != 0:
            raise RuntimeError("Virtual keyboard sequence failed")
    result["errors"] = len(errors)
    for i in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(i)
        if not app or app.get_process_id() != pid:
            continue
        todo = [app]
        while todo:
            item = todo.pop()
            if item.get_role() == Atspi.Role.TEXT and item.get_name() == "Message history":
                count = item.get_character_count()
                tail = Atspi.Text.get_text(item, max(0, count - 128), count)
                result["uncertain"] = "10000 Uncertain " in tail
                result["incoming"] = "10001 Incoming " in tail
            todo.extend(item.get_child_at_index(j) for j in range(item.get_child_count()))
    print(json.dumps(result))
    Atspi.exit()


def probe(pid, action):
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi
    Atspi.set_timeout(1000, 1000)
    desktop = Atspi.get_desktop(0)

    def walk(node):
        if node is None:
            return
        yield node
        for index in range(node.get_child_count()):
            yield from walk(node.get_child_at_index(index))

    apps = [app for app in (desktop.get_child_at_index(i) for i in range(desktop.get_child_count()))
            if app and app.get_process_id() == pid]
    result = {"applications": len(apps)}
    if apps:
        nodes = list(walk(apps[0]))
        buttons = [n for n in nodes if n.get_role() == Atspi.Role.PUSH_BUTTON]
        texts = [n for n in nodes if n.get_role() == Atspi.Role.TEXT]

        def has(node, state):
            return node.get_state_set().contains(state)

        state = Atspi.StateType
        fields = {"Search messages": "search", "Message history": "history", "Message draft": "draft"}
        result.update(buttons=len(buttons), named_buttons=sum(bool(b.get_name()) for b in buttons),
                      text=len(texts), named_text=sum(bool(t.get_name()) for t in texts),
                      fields=sorted(fields.get(t.get_name(), "other") for t in texts),
                      editable=sum(has(t, state.EDITABLE) for t in texts),
                      focused=[fields.get(t.get_name(), "other")
                               for t in texts if has(t, state.FOCUSED)],
                      schedule_sensitive=any(b.get_name() == "Schedule" and has(b, state.SENSITIVE)
                                             for b in buttons),
                      read_only_notice=any(n.get_role() == Atspi.Role.LABEL
                                           and n.get_name() == "Group is read only" for n in nodes))
        if action:
            result["group_action"] = any(b.get_name() == "Group" and b.get_n_actions() > 0
                                         and b.do_action(0) for b in buttons)
    print(json.dumps(result))
    Atspi.exit()


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("Supply the GTK4 and Iced fixture binaries")
    with tempfile.TemporaryDirectory(dir="/tmp") as directory:
        run(Path(directory), sys.argv[1:])
