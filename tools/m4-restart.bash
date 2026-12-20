#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Offline only. A disposable user unit runs the normal daemon with a private
# session bus and no system bus. Never address the regular tuxtd.service.
set -euo pipefail
[[ -z ${CI:-} && $UID != 0 && $# == 1 ]] || exit 2
case $1 in --rehearse|--installed) ;; *) exit 2 ;; esac
cd "$(dirname "$0")/.."
exec systemd-run --user --quiet --wait --collect --pipe --working-directory="$PWD" \
    -p RestrictAddressFamilies=AF_UNIX -p LimitCORE=0 -p MemorySwapMax=0 \
    -p NoNewPrivileges=yes -p UMask=0077 /usr/bin/python3 -I -B - "$1" <<'PY'
from pathlib import Path
from contextlib import ExitStack
import json, os, secrets, subprocess, sys, tempfile, time
sys.path[:0] = [str(Path(d).resolve()) for d in ("tests", "tools")]
from desktop import running, wait_for
from m3_private import check_scope, disposable_bus, environment, require, restricted, swap_disabled

visible = sys.argv[1] == "--installed"
bins = Path("/usr/bin") if visible else Path("target/debug").resolve()
runtime = Path(os.environ["XDG_RUNTIME_DIR"])
unit = runtime / "systemd/user" / ("tuxt-check-" + secrets.token_hex(10) + ".service")

def ctl(*args):
    return subprocess.run(["systemctl", "--user", *args], capture_output=True,
                          timeout=215, check=True).stdout.strip()

def validate(root):
    global stage
    env = environment(root)
    address = "restart@example.invalid"
    marker = "Offline restart check"
    socket = root / "tuxt/tuxt.sock"

    def cli(command, *args, payload=b""):
        require(command in {"status","devices","setup","save-device","select-device",
                             "draft","update-draft","outbox"})
        return json.loads(subprocess.run([bins/"tuxt", command, *args], input=payload,
                          capture_output=True, env=env, timeout=10, check=True).stdout)

    def start(verb):
        ctl(verb, unit.name)
        pid = int(ctl("show", "-p", "MainPID", "--value", unit.name))
        require(pid > 1 and Path(f"/proc/{pid}/exe").samefile(bins/"tuxtd"))
        for _ in range(150):
            if socket.is_socket():
                return pid
            time.sleep(.05)
        raise TimeoutError

    def draft():
        return cli("draft", "--revision", str(revision), payload=address.encode())

    stage = "setup"
    first = start("start")
    require(cli("status")["locked"] and not cli("setup")["locked"])
    require(cli("devices") == dict(revision=0, devices=[]))
    device = cli("save-device", payload=secrets.token_bytes(6).hex(":").encode())["device_id"]
    revision = cli("select-device", "--revision", "0", payload=device.encode())["revision"]
    edit = dict(recipient=address, text=marker, revision=revision, draft_revision=0)
    require(cli("update-draft", "--stdin", payload=json.dumps(edit).encode())["draft_revision"] == 1)
    check_scope(cli, device, revision)
    stage = "window"
    gui = dict(env, GDK_BACKEND="wayland", GSK_RENDERER="cairo", GTK_A11Y="none",
               GSETTINGS_BACKEND="memory", LANG="C.UTF-8")
    with ExitStack() as stack:
        if visible:
            display = runtime / os.environ["WAYLAND_DISPLAY"]
            require(display.is_socket() and display.stat().st_uid == os.getuid())
            gui["WAYLAND_DISPLAY"] = str(display)
        else:
            config = root/"sway.conf"
            config.write_text("output * mode 1100x760\nxwayland disable\n")
            gui.update(WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_LIBINPUT_NO_DEVICES="1")
            sway = stack.enter_context(running(gui, "sway", "-c", config))
            wait_for(sway, lambda: any(p.is_socket() for p in root.glob("wayland-*")))
            gui["WAYLAND_DISPLAY"] = next(root.glob("wayland-*")).name
            gui["SWAYSOCK"] = str(next(root.glob(f"sway-ipc.*.{sway.pid}.sock")))
        app = stack.enter_context(running(gui, bins/"tuxt-gui"))
        if not visible:
            def mapped():
                return b"Tuxt Messenger" in subprocess.run(["swaymsg","-t","get_tree","-r"],
                    env=gui, capture_output=True, timeout=3, check=True).stdout
            wait_for(app, mapped)
        time.sleep(1)
        require(app.poll() is None)
        print("restart_window=ready", flush=True)
        stage = "before"
        def keys(*args):
            require(not visible and app.poll() is None)
            subprocess.run(["wtype", "-s", "250", *args], env=gui, check=True,
                           timeout=10, capture_output=True)

        if visible:
            deadline = time.monotonic()+240
            while draft()["text"] == marker:
                require(app.poll() is None and time.monotonic() < deadline)
                time.sleep(.6)
            time.sleep(2)
        else:
            # Only the private headless display receives virtual input.
            keys("-M", "ctrl", "-k", "f", "-m", "ctrl", "-s", "200", "-k", "Return",
                 "-s", "600", "-k", "F8", "-k", "End", "-k", "x", "-s", "800")
            require(draft()["text"] == marker + "x")
        before = draft()
        require(before["text"] and app.poll() is None)
        scope = check_scope(cli, device, revision)
        stage = "restart"
        require(start("restart") != first)
        require(check_scope(cli, device, revision) == scope and draft() == before)
        require(app.poll() is None)
        print("same_window_process=alive\nsaved_draft=preserved\nservice_restart=pass", flush=True)
        stage = "after"
        if visible:
            require(app.wait(timeout=300) == 0)
            after = draft()
            require(after["draft_revision"] > before["draft_revision"] and after["text"] != before["text"])
            print("post_restart_edit=pass")
        else:
            require(mapped())
            # No manual Refresh or conversation selection after restart.
            time.sleep(2)
            keys("-k", "F8", "-k", "End", "-k", "y", "-s", "800")
            require(draft()["text"] == marker + "xy")
            print("automatic_recovery_edit=pass")
        check_scope(cli, device, revision)
        print("paused_outbox=empty")

stage = "isolation"
try:
    require(restricted() and swap_disabled())
    require(subprocess.run(["pgrep","-u",str(os.getuid()),"-x","tuxtd"],
                           capture_output=True).returncode == 1)
    template = Path("packaging/systemd/tuxtd.service").read_text()
    if visible:
        require(template == Path("/usr/lib/systemd/user/tuxtd.service").read_text())
    else:
        template = template.replace("/usr/bin/tuxtd", str(bins/"tuxtd"))
    require(template.count("ExecStart=") == 1)
    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="tuxt-check-") as directory:
        root = Path(directory)
        env = environment(root)
        with disposable_bus(root, env):
            stage = "unit"
            unit.parent.mkdir(parents=True, exist_ok=True)
            with unit.open("x") as f:
                f.write(template.split("[Install]")[0])
                f.write("\nRestrictAddressFamilies=\nRestrictAddressFamilies=AF_UNIX\n")
                f.write("MemorySwapMax=0\nRuntimeMaxSec=660\nStandardOutput=null\nStandardError=null\n")
                for k,v in env.items():
                    f.write(f'Environment="{k}={v}"\n')
            try:
                ctl("daemon-reload")
                validate(root)
            finally:
                try:
                    ctl("stop", unit.name)
                    require(not (root/"tuxt/tuxt.sock").exists())
                finally:
                    unit.unlink()
                    ctl("daemon-reload")
    print("temporary_cleanup=pass")
except Exception:
    print(f"restart_check={stage}_incomplete")
    sys.exit(1)
PY
