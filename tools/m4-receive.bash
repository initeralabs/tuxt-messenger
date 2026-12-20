#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# --rehearse uses an absent system bus and disposable headless display.
# --background waits for an inbound change after exit, then opens offline history.
# --check-only reads cached properties. --live requires private operator consent.
set +x
set -euo pipefail
[[ -z ${CI:-} ]] || exit 2
exec 2>/dev/null
ulimit -c 0
umask 077
export PATH=/usr/bin:/bin LC_ALL=C.UTF-8
fail() { echo "m4_receive=$1"; exit 2; }
((UID != 0 && UID == EUID && $# == 1)) || fail invalid_invocation
case $1 in
    --rehearse|--check-only|--rehearse-contacts|--rehearse-email) families=AF_UNIX ;;
    --live|--background|--contacts|--email) families="AF_UNIX AF_BLUETOOTH" ;;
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
    -p NoNewPrivileges=yes -p UMask=0077 -p RuntimeMaxSec=780 \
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


def arrived(before, after):
    require(after["revision"] == before["revision"] and after["map"] and after["mns"])
    require(not after["locked"] and not after["paused"] and not after["permission_required"])
    return (after["sequence"] > before["sequence"] and after["validation"]["matched"]
            and after["validation"]["identity"] != before["validation"]["identity"])


def validate(root, locator, live, display):
    env = environment(root)
    binaries = Path("target/debug").resolve()
    def cli(command, *args, payload=b""):
        require(command in ("status","setup","devices","select-device","save-device","outbox","pause","contacts"))
        require(command != "contacts" or not args)
        response = subprocess.run([binaries/"tuxt", command, *args], input=payload, env=env,
                                  check=True, timeout=45, capture_output=True)
        return json.loads(response.stdout)

    with disposable_bus(root,env):
        daemon = env.copy()
        if live:
            daemon["DBUS_SYSTEM_BUS_ADDRESS"]="unix:path=/run/dbus/system_bus_socket"
        email = mode in ("--email","--rehearse-email")
        contacts = email or mode in ("--contacts", "--rehearse-contacts")
        flag = "--validation-gui-contacts" if contacts else "--validation-gui"
        if email:
            flag = "--validation-gui-email"
        with running(daemon,binaries/"tuxtd",flag,drain=55) as service:
            wait_for(service,(root/"tuxt/tuxt.sock").is_socket)
            require(cli("status")["locked"] and not cli("setup")["locked"])
            device=cli("save-device",payload=locator)["device_id"]
            revision=cli("select-device","--revision","0",payload=device.encode())["revision"]
            initial=check_scope(cli,device,revision)
            require(initial["validation"]["empty"])
            gui=dict(env, GDK_BACKEND="wayland", GTK_A11Y="none", GSK_RENDERER="cairo",
                     LANG="C.UTF-8", GSETTINGS_BACKEND="memory", TUXT_GUI_RECEIVE_ONLY="1")
            if contacts:
                gui["TUXT_CHECK_CONTACTS"]="email" if email else "1"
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
                base=dict(initial,map=True,mns=True,paused=False)
                updated=dict(base,sequence=base["sequence"]+1)
                require(not arrived(base,base) and not arrived(base,updated))
                require(arrived(base,dict(updated,validation=dict(identity="fixture",matched=True))))
                print("m4_rehearsal=pass")
                return
            require(cached_locator(True, allow_unresolved=True) == locator)
            gui["WAYLAND_DISPLAY"]=str(display)
            try:
                with running(gui,binaries/"tuxt-gui") as app:
                    time.sleep(1)
                    require(app.poll() is None)
                    print("m4_window=ready",flush=True)
                    ready=False
                    imported=False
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
                        if contacts and not imported and status["pbap"]:
                            imported=True
                            print("m4_pbap=completed",flush=True)
                        time.sleep(2)
                    require(app.poll()==0)
                    after=cli("status")
                    require(ready and after["map"] and after["mns"] and not after["gap"])
                    print("m4_after_exit=connected",flush=True)
                    if mode=="--background":
                        deadline=time.monotonic()+240
                        while time.monotonic()<deadline:
                            time.sleep(2)
                            if arrived(after,cli("status")):
                                print("m4_background_change=observed",flush=True)
                                break
                        else:
                            print("m4_background_change=timeout",flush=True)
                            return sys.exit(1)
            finally:
                require(cli("pause")["connected"] is False)
            final=check_scope(cli,device,revision)
            require(final["validation"]["empty"] or final["validation"]["matched"])
            print("m4_inbox=empty" if final["validation"]["empty"] else "m4_inbox=observed")
            if contacts:
                require(imported or after["pbap"])
                cache=cli("contacts")["contacts"]
                print("m4_contacts=cached" if cache else "m4_contacts=empty")
                if email:
                    print("m4_email=cached" if any("@" in c["address"] for c in cache) else "m4_email=absent")
            if mode=="--background":
                with running(gui,binaries/"tuxt-gui") as app:
                    print("m4_offline_window=ready",flush=True)
                    require(app.wait(timeout=140)==0)
                require(check_scope(cli,device,revision)==final)
                print("m4_offline=paused")


stage="isolation"
try:
    require(restricted() and swap_disabled())
    mode=sys.argv[1]
    display=None
    if mode in ("--rehearse","--rehearse-contacts","--rehearse-email"):
        locator=secrets.token_bytes(6).hex(":").encode()
    else:
        stage="desktop"
        display=Path(os.environ["XDG_RUNTIME_DIR"])/os.environ["WAYLAND_DISPLAY"]
        require(display.is_absolute() and display.is_socket() and display.stat().st_uid==os.getuid())
        stage="existing_daemon"
        require(subprocess.run(["pgrep","-u",str(os.getuid()),"-x","tuxtd"],
                               capture_output=True,timeout=5).returncode==1)
        stage="cached_bond"
        locator=cached_locator(True)
        if mode=="--check-only":
            print("m4_prerequisites=pass")
            sys.exit(0)
    stage="session"
    with tempfile.TemporaryDirectory(prefix="tuxt-check-",dir="/dev/shm") as directory:
        validate(Path(directory),locator,mode in ("--live","--background","--contacts","--email"),display)
except Exception:
    print(f"m4_receive={stage}_incomplete")
    sys.exit(1)
PY
