# SPDX-License-Identifier: MPL-2.0
"""Operate the built GTK client over a private AT-SPI bus with an isolated daemon."""
import json
from contextlib import contextmanager
import os
from pathlib import Path
import runpy
import secrets
import subprocess
import sys
import tempfile
import time


def probe(pid, step):
    # Called in a fresh process with only disposable desktop services available.
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi

    recipient, draft = json.load(sys.stdin)
    Atspi.set_timeout(1000, 1000)
    desktop = Atspi.get_desktop(0)

    def walk(node):
        if node is None:
            return
        yield node
        for i in range(node.get_child_count()):
            yield from walk(node.get_child_at_index(i))

    nodes = []
    for i in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(i)
        if app and app.get_process_id() == pid:
            nodes.extend(walk(app))
    names = [node.get_name() for node in nodes]
    if step == "preview":
        success = recipient in names and draft in names
    elif step in ("setup", "open"):
        target = "Set up encrypted history" if step == "setup" else recipient
        success = any(node.get_role() == Atspi.Role.PUSH_BUTTON and node.get_name() == target
                      and node.get_n_actions() and node.do_action(0) for node in nodes)
    elif step == "ready":
        success = "No phone selected" in names
    else:
        loaded = any(node.get_role() == Atspi.Role.TEXT and
                     Atspi.Text.get_text(node, 0, -1) == draft for node in nodes)
        if step == "draft":
            success = loaded and recipient in names
        elif step == "outage":
            success = not loaded and recipient not in names and "Refresh" in names
        elif step == "changed":
            success = not loaded and recipient not in names and "Phone selection changed." in names
        elif step == "locked":
            success = not loaded and recipient not in names and draft not in names and "Unlock history" in names
        else:
            raise ValueError("Unexpected desktop test step")
    print("ok" if success else "pending")
    Atspi.exit()


@contextmanager
def desktop(root, password, home=None):
    helpers = runpy.run_path(str(Path(__file__).with_name("desktop.py")))
    running, wait_for = helpers["running"], helpers["wait_for"]
    registry = next(p for p in (Path("/usr/lib/at-spi2-registryd"),
                                Path("/usr/libexec/at-spi2-registryd")) if p.is_file())
    control = root / "keyring"
    control.mkdir(mode=0o700)
    session, access = root / "session", root / "access"
    env = dict(HOME=str(root), XDG_RUNTIME_DIR=str(root), XDG_DATA_HOME=str(root),
               XDG_CACHE_HOME=str(root), XDG_CONFIG_HOME=str(root), PATH="/usr/bin:/bin",
               GNOME_KEYRING_CONTROL=str(control), WLR_BACKENDS="headless", WLR_RENDERER="pixman",
               WLR_LIBINPUT_NO_DEVICES="1", DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={root}/absent",
               DBUS_SESSION_BUS_ADDRESS=f"unix:path={session}", GDK_BACKEND="wayland",
               GSK_RENDERER="cairo", LANG="C.UTF-8", GTK_A11Y="atspi",
               AT_SPI_BUS_ADDRESS=f"unix:path={access}", GSETTINGS_BACKEND="memory")

    def bus(path, kind):
        conf = path.with_suffix(".conf")
        conf.write_text(f"""<busconfig>
          <type>{kind}</type><listen>unix:path={path}</listen><auth>EXTERNAL</auth>
          <policy context="default">
            <allow user="{os.getuid()}"/><allow own="*"/>
            <allow send_destination="*"/><allow receive_sender="*"/>
          </policy></busconfig>""")
        return running(env, "dbus-daemon", "--nofork", f"--config-file={conf}")

    def command(*args, payload=b""):
        return subprocess.run(args, env=env, check=True, capture_output=True,
                              input=payload, timeout=10).stdout

    if home is not None:
        env.update(HOME=str(home), XDG_DATA_HOME=str(home / ".local/share"))

    def inspect(app, step, recipient, draft):
        deadline = time.monotonic() + 20
        while app.poll() is None and time.monotonic() < deadline:
            try:
                state = command(
                    "/usr/bin/python3", "-I", "-B", "-c",
                    "import runpy,sys;runpy.run_path(sys.argv[1])['probe']("
                    "int(sys.argv[2]),sys.argv[3])", __file__, str(app.pid), step,
                    payload=json.dumps([recipient, draft]).encode())
            except subprocess.CalledProcessError as failure:
                if b"GLib.GError" in failure.stderr and step in ("draft", "locked", "ready", "outage", "changed", "preview"):
                    time.sleep(0.25)
                    continue
                raise
            if state.strip() == b"ok":
                print("Isolated GTK", step, "passed", flush=True)
                return
            time.sleep(0.25)
        raise RuntimeError(f"Isolated GTK {step} failed")

    def owns(name, address):
        return b"boolean true" in command(
            "dbus-send", "--bus=" + address, "--print-reply", "--dest=org.freedesktop.DBus",
            "/org/freedesktop/DBus", "org.freedesktop.DBus.NameHasOwner", "string:" + name)

    config = root / "sway.conf"
    config.write_text("output * mode 1440x900 scale 1.25\nxwayland disable\n")
    with bus(session, "session") as dbus, bus(access, "accessibility") as atspi:
        wait_for(dbus, session.exists)
        wait_for(atspi, access.exists)
        with (running(env, "sway", "-c", config) as sway, running(env, registry) as reg,
              running(env, "gnome-keyring-daemon", "--foreground", "--unlock",
                      "--components=secrets", f"--control-directory={control}",
                      secret=password.encode()) as ring):
            wait_for(sway, lambda: any(p.is_socket() for p in root.glob("wayland-*")))
            env["WAYLAND_DISPLAY"] = next(p.name for p in root.glob("wayland-*") if p.is_socket())
            wait_for(reg, lambda: owns("org.a11y.atspi.Registry", env["AT_SPI_BUS_ADDRESS"]))
            wait_for(ring, lambda: owns("org.freedesktop.secrets", env["DBUS_SESSION_BUS_ADDRESS"]))
            yield env, running, wait_for, ring, command, inspect


def run(root, binaries, *, migration=None):
    def cli(*args, payload=b""):
        return json.loads(command(binaries / "tuxt", *args, payload=payload))

    def verify_paused(ring, revision):
        status = cli("status")
        if ring.poll() is not None:
            raise RuntimeError(f"Private keyring exited unexpectedly ({ring.returncode})")
        if status.get("locked") is not False:
            raise RuntimeError("Expected unlocked history while verifying the paused route")
        if status.get("paused") is not True or status.get("revision") != revision:
            raise RuntimeError("Expected the same paused device selection")

    recipient = secrets.token_hex(6) + "@example.invalid"
    draft = secrets.token_hex(12) + "\n" + secrets.token_hex(12)
    password = secrets.token_hex(32)
    home = None
    if migration is not None:
        # Only the disposable account's data and keyring persist across
        # transactions. Each login gets new sockets and desktop processes.
        home, password, recipient, draft = migration

    with desktop(root, password, home) as (env, running, wait_for, ring, command, probe_step):
        def inspect(app, step):
            probe_step(app, step, recipient, draft)

        with running(env, binaries / "tuxtd") as service:
            wait_for(service, (root / "tuxt/tuxt.sock").exists)
            if migration is not None:
                revision = cli("status")["revision"]
                verify_paused(ring, revision)
                with running(env, binaries / "tuxt-gui") as app:
                    inspect(app, "open")
                    inspect(app, "draft")
                saved = cli("draft", "--revision", str(revision), payload=recipient.encode())
                assert saved["draft_revision"] == 1 and saved["text"] == draft
                assert not cli("outbox", "--revision", str(revision))["rows"]
                return
            assert cli("status")["locked"]
            with running(env, binaries / "tuxt-gui") as app:
                inspect(app, "setup")
                inspect(app, "ready")
            # A saved synthetic route stays paused. Never pair, resume or submit.
            device = cli("save-device", payload=secrets.token_bytes(6).hex(":").encode())
            result = cli("select-device", "--revision", "0", payload=device["device_id"].encode())
            verify_paused(ring, result["revision"])
            edit = dict(recipient=recipient, text=draft, revision=result["revision"], draft_revision=0)
            cli("update-draft", "--stdin", payload=json.dumps(edit).encode())
            with running(env, binaries / "tuxt-gui") as app:
                inspect(app, "open")
                inspect(app, "draft")
                service.terminate()
                assert service.wait(timeout=15) == 0
                inspect(app, "outage")
                time.sleep(1)  # Miss more than one retry. No manual Refresh.
                with running(env, binaries / "tuxtd", drain=25):
                    inspect(app, "draft")
                    verify_paused(ring, result["revision"])
                    saved = cli("draft", "--revision", str(result["revision"]), payload=recipient.encode())
                    assert saved["draft_revision"] == 1 and saved["text"] == draft
                inspect(app, "outage")
                # Change the selection while the GUI's socket is absent.
                alternate = root / "other-runtime"
                alternate.mkdir(mode=0o700)
                env["XDG_RUNTIME_DIR"] = str(alternate)
                with running(env, binaries / "tuxtd") as other:
                    wait_for(other, (alternate / "tuxt/tuxt.sock").exists)
                    second = cli("save-device", payload=secrets.token_bytes(6).hex(":").encode())
                    changed = cli("select-device", "--revision", str(result["revision"]),
                                  payload=second["device_id"].encode())
                env["XDG_RUNTIME_DIR"] = str(root)
                with running(env, binaries / "tuxtd", drain=25):
                    inspect(app, "changed")
                    # Put private content back on screen before checking key loss.
                    cli("select-device", "--revision", str(changed["revision"]),
                        payload=device["device_id"].encode())
                    inspect(app, "open")
                    inspect(app, "draft")
                    ring.terminate()
                    ring.wait(timeout=5)
                    inspect(app, "locked")
                    assert cli("status")["locked"]
if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as directory:
        run(Path(directory), Path("target/debug").resolve())
