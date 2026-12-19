#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# --rehearse uses an absent system bus and disposable headless display.
# --check-only reads cached properties. --live requires private operator consent.
set +x
set -euo pipefail
exec 2>/dev/null
ulimit -c 0
umask 077
export PATH=/usr/bin:/bin LC_ALL=C.UTF-8
fail() { echo "m4_receive=$1"; exit 2; }
((UID != 0 && UID == EUID && $# == 1)) || fail invalid_invocation
case $1 in
    --rehearse|--check-only) families=AF_UNIX ;;
    --live) families="AF_UNIX AF_BLUETOOTH" ;;
    *) fail invalid_invocation ;;
esac
cd "$(dirname "$0")/.." || fail checkout
for binary in target/debug/tuxt{,d,-gui}; do
    [[ -f $binary && -x $binary && -O $binary && ! -L $binary ]] || fail binary
    flags=$(stat -c %a "$binary")
    (( (8#$flags & 06022) == 0 )) || fail permissions
done
[[ $(stat -f -c %T /dev/shm) == tmpfs ]] || fail tmpfs
exec systemd-run --user --quiet --wait --collect --pipe --working-directory="$PWD" \
    -p "RestrictAddressFamilies=$families" -p LimitCORE=0 -p MemorySwapMax=0 \
    -p NoNewPrivileges=yes -p UMask=0077 -p RuntimeMaxSec=420 \
    /usr/bin/python3 -I -B - "$1" <<'PY'
from pathlib import Path
import json
import os
import secrets
import subprocess
import sys
import tempfile
import time

sys.path[:0] = [str(Path(d).resolve()) for d in ("tests","tools")]
from desktop import running, wait_for
from m3_private import cached_locator, check_scope, disposable_bus, environment, require, restricted, swap_disabled


def validate(root, locator, live, display):
    env = environment(root)
    binaries = Path("target/debug").resolve()
    def cli(command, *args, payload=b""):
        require(command in ("status","setup","devices","select-device","save-device","outbox","pause"))
        response = subprocess.run([binaries/"tuxt", command, *args], input=payload, env=env,
                                  check=True, timeout=45, capture_output=True)
        return json.loads(response.stdout)

    with disposable_bus(root,env):
        daemon = env.copy()
        if live:
            daemon["DBUS_SYSTEM_BUS_ADDRESS"]="unix:path=/run/dbus/system_bus_socket"
        with running(daemon,binaries/"tuxtd","--validation-gui",drain=35) as service:
            wait_for(service,(root/"tuxt/tuxt.sock").is_socket)
            require(cli("status")["locked"] and not cli("setup")["locked"])
            device=cli("save-device",payload=locator)["device_id"]
            revision=cli("select-device","--revision","0",payload=device.encode())["revision"]
            initial=check_scope(cli,device,revision)
            require(initial["validation"]["empty"])
            gui=dict(env, GDK_BACKEND="wayland", GTK_A11Y="none", GSK_RENDERER="cairo",
                     LANG="C.UTF-8", GSETTINGS_BACKEND="memory", TUXT_GUI_RECEIVE_ONLY="1")
            if not live:
                config=root/"sway.conf"
                config.write_text("output * mode 1100x760\nxwayland disable\n")
                gui.update(WLR_BACKENDS="headless",WLR_RENDERER="pixman",WLR_LIBINPUT_NO_DEVICES="1")
                with running(gui,"sway","-c",config) as sway:
                    wait_for(sway,lambda:any(p.is_socket() for p in root.glob("wayland-*")))
                    gui["WAYLAND_DISPLAY"]=next(p.name for p in root.glob("wayland-*") if p.is_socket())
                    gui["SWAYSOCK"]=str(next(root.glob(f"sway-ipc.*.{sway.pid}.sock")))
                    with running(gui,binaries/"tuxt-gui") as app:
                        def mapped():
                            tree=subprocess.run(["swaymsg","-t","get_tree","-r"],env=gui,
                                                capture_output=True,timeout=3,check=True)
                            return b"Receive-only check" in tree.stdout
                        wait_for(app,mapped)
                        check_scope(cli,device,revision)
                print("m4_rehearsal=pass")
                return
            require(cached_locator(True)==locator)
            gui["WAYLAND_DISPLAY"]=str(display)
            try:
                with running(gui,binaries/"tuxt-gui") as app:
                    time.sleep(1)
                    require(app.poll() is None)
                    print("m4_window=ready",flush=True)
                    ready=False
                    deadline=time.monotonic()+270
                    while app.poll() is None and time.monotonic()<deadline:
                        status=cli("status")
                        require(status["revision"]==revision and not status["locked"])
                        if status["permission_required"]:
                            print("m4_permission=required",flush=True)
                            break
                        if not ready and status["map"] and status["mns"] and not status["gap"]:
                            print("m4_map_mns=ready",flush=True)
                            ready=True
                        time.sleep(2)
                    require(app.poll()==0)
                    after=cli("status")
                    require(ready and after["map"] and after["mns"] and not after["gap"])
                    print("m4_after_exit=connected",flush=True)
            finally:
                require(cli("pause")["connected"] is False)
            final=check_scope(cli,device,revision)
            require(final["validation"]["empty"] or final["validation"]["matched"])
            print("m4_inbox=empty" if final["validation"]["empty"] else "m4_inbox=observed")


stage="isolation"
try:
    require(restricted() and swap_disabled())
    mode=sys.argv[1]
    display=None
    if mode=="--rehearse":
        locator=secrets.token_bytes(6).hex(":").encode()
    else:
        stage="desktop"
        display=Path(os.environ["XDG_RUNTIME_DIR"])/os.environ["WAYLAND_DISPLAY"]
        require(display.is_absolute() and display.is_socket() and display.stat().st_uid==os.getuid())
        stage="cached_bond"
        locator=cached_locator(True)
        if mode=="--check-only":
            print("m4_prerequisites=pass")
            sys.exit(0)
    stage="session"
    with tempfile.TemporaryDirectory(prefix="tuxt-check-",dir="/dev/shm") as directory:
        validate(Path(directory),locator,mode=="--live",display)
except Exception:
    print(f"m4_receive={stage}_incomplete")
    sys.exit(1)
PY
