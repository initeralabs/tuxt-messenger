#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Synthetic phone. Only --rehearse stays off the desktop bus.
set -euo pipefail
[[ -z ${CI:-} && $UID != 0 && $# == 1 ]] || exit 2
case $1 in --rehearse|--installed|--history|--locked) ;; *) exit 2 ;; esac
cd "$(dirname "$0")/.."
testbin=$(cargo test --locked -p tuxtd --no-run --message-format=json |
    python3 -I -c 'import json,sys
path, = (v["executable"] for v in map(json.loads,sys.stdin) if v.get("executable"))
print(path)')
exec systemd-run --user --quiet --wait --collect --pipe --working-directory="$PWD" \
    -p RestrictAddressFamilies=AF_UNIX -p LimitCORE=0 -p MemorySwapMax=0 \
    -p NoNewPrivileges=yes -p UMask=0077 /usr/bin/python3 -I -B - "$1" "$testbin" <<'PY'
import os, sys, tempfile, subprocess, re, time
from pathlib import Path
from contextlib import ExitStack
sys.path[:0] = [str(Path(d).resolve()) for d in ("tests","tools")]
from desktop import running, wait_for
from m3_private import environment, require, restricted, swap_disabled

def locked():
    status = subprocess.run(["/usr/bin/omarchy-hyprland-session-locked"], timeout=3,
                            capture_output=True).returncode
    require(status in (0, 1))
    return status == 0

def privacy_check(root, child, mode):
    deadline = time.monotonic() + 35
    while not (root/"ready").exists():
        require(child.poll() is None and time.monotonic() < deadline)
        time.sleep(0.1)
    require(not locked())
    expected = mode == "locked"
    if expected:
        print("privacy=lock_now", flush=True)
        deadline = time.monotonic() + 130
        while not locked():
            require(child.poll() is None and time.monotonic() < deadline)
            time.sleep(0.5)
        time.sleep(3)
    else:
        print("privacy=alert_in_eight_seconds", flush=True)
        time.sleep(8)
    require(locked() == expected)
    (root/"submit").touch()
    wait_for(child, (root/"submitted").exists)
    require(locked() == expected)
    print("privacy=generic_submitted", flush=True)

def run(root, stack, mode):
    require(restricted() and swap_disabled())
    visible = sys.argv[1] != "--rehearse"
    env = dict(environment(root), GTK_A11Y="none", GDK_BACKEND="wayland",
               GSK_RENDERER="cairo", GSETTINGS_BACKEND="memory", LANG="C.UTF-8")
    name = "org.tuxt.Messenger.service"
    services = root/"services"
    services.mkdir()
    template = (Path("packaging/desktop")/name).read_text()
    binary = Path("/usr/bin/tuxt-gui")
    if visible:
        require((Path("/usr/share/dbus-1/services")/name).read_text() == template)
        require(binary.is_file() and binary.stat().st_uid == 0)
        runtime = Path(os.environ["XDG_RUNTIME_DIR"])
        display = runtime / os.environ["WAYLAND_DISPLAY"]
        require(display.is_socket() and display.stat().st_uid == os.getuid())
        env["WAYLAND_DISPLAY"] = str(display)
    else:
        binary = Path("target/debug/tuxt-gui").resolve()
        require(binary.is_file())
        template = template.replace("/usr/bin/tuxt-gui",str(binary))
        config = root/"sway.conf"
        config.write_text("output * mode 1100x760\nxwayland disable\n")
        env.update(WLR_BACKENDS="headless",WLR_RENDERER="pixman",WLR_LIBINPUT_NO_DEVICES="1")
        sway = stack.enter_context(running(env,"sway","-c",config))
        wait_for(sway,lambda:any(p.is_socket() for p in root.glob("wayland-*")))
        env["WAYLAND_DISPLAY"] = next(root.glob("wayland-*")).name
        stack.enter_context(running(env, "wtype", "-s", "20000"))
    (services/name).write_text(template)
    conf = root/"bus.conf"
    conf.write_text(f"""<busconfig><type>session</type><listen>unix:path={root}/session</listen>
        <auth>EXTERNAL</auth><servicedir>{services}</servicedir>
        <policy context="default"><allow user="{os.getuid()}"/><allow own="*"/>
        <allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>""")
    bus = stack.enter_context(running(env,"dbus-daemon","--nofork",f"--config-file={conf}"))
    wait_for(bus, (root/"session").is_socket)
    env["TUXT_ROUTING_BIN"] = str(binary.with_name("tuxt"))
    if visible:
        env["TUXT_ROUTING_ALERT"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]
        print("routing_alert=ready",flush=True)
    env["TUXT_ROUTING_PRIVACY"] = mode
    args = [sys.argv[2],"operator_gui_routing","--ignored"]
    if visible and mode:
        with running(env, *args, capture=True) as child:
            privacy_check(root, child, mode)
            require(child.wait(timeout=25) == 0 and b"1 passed" in child.stdout.read())
        return
    result = subprocess.run(args,env=env,
                            capture_output=True,timeout=55)
    if result.returncode:
        for line in re.findall(rb"notifications/tests.rs:(\d+)",result.stdout+result.stderr):
            print("fixture_line="+line.decode())
    require(result.returncode==0 and b"1 passed" in result.stdout)

try:
    modes = {"--rehearse": ("", "history", "locked"), "--installed": ("",),
             "--history": ("history",), "--locked": ("locked",)}
    for mode in modes[sys.argv[1]]:
        with tempfile.TemporaryDirectory(prefix="tuxt-check-", dir="/dev/shm") as d, ExitStack() as stack:
            run(Path(d),stack,mode)
except Exception:
    print("routing=incomplete")
    sys.exit(1)
print("routing=pass")
PY
