#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# --rehearse uses an absent system bus and disposable headless display.
# --background waits for an inbound change after exit, then opens offline history.
# --verified-check-only adds a masked local choice to the passive cache check. --live requires private operator consent.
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
    --rehearse|--check-only|--verified-check-only|--rehearse-contacts|--rehearse-email) families=AF_UNIX ;;
    --verified-live|--live|--background|--contacts|--email) families="AF_UNIX AF_BLUETOOTH" ;;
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
import socket
import subprocess
import sys
import tempfile
import time

sys.path[:0] = [str(Path(d).resolve()) for d in ("tests","tools")]
from desktop import running, wait_for
from m3_private import access_denial, cached_locator, cached_objects, check_scope, disposable_bus, environment, require, restricted, swap_disabled


def private_target(env, fixture=None):
    # Keep the blocking monitor free of GTK and Wayland connections. Wait for
    # the prompt process to exit before admission, even on cancellation.
    require(fixture is None or mode == "--rehearse")
    reader, writer = socket.socketpair()
    with reader, writer:
        fd = writer.fileno()
        subprocess.run([sys.executable, "-I", "-B", "tools/m4_prompt.py", str(fd), "target"],
                       input=fixture or b"", pass_fds=(fd,), env=env, timeout=165,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
        writer.close()
        reader.settimeout(2)
        return reader.recv(18, socket.MSG_WAITALL)


def bonded_paths(objects):
    # Compare the paired set only in memory. Never print device paths.
    return {path for path, obj in objects.items() if (phone := obj.get("org.bluez.Device1"))
            and phone["Paired"]["data"] is True and phone["Bonded"]["data"] is True}


def progress(status):
    gates = set()
    if status["map"] and status["paired"] and not status["paused"]:
        gates.add("map")
        if not status["gap"]:
            gates.add("inbox_scan")
    if status["mns"]:
        gates.add("mns")
    return gates


def synchronized(status, revision):
    check = status["validation"]
    return (status["revision"] == revision
            and all(status[k] is True for k in ("paired", "map", "mns"))
            and all(status[k] is False for k in ("gap", "paused", "locked", "permission_required"))
            and ((check["empty"] is True and check["observed"] is False)
                 or (check["empty"] is False and check["matched"] is True)))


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
                    if mode == "--rehearse":
                        require(not private_target(gui, b"cancel"))
                        require(private_target(gui, locator) == locator)
                        def prompt_gone():
                            tree=subprocess.run(["swaymsg","-t","get_tree","-r"],env=gui,
                                                capture_output=True,timeout=3,check=True)
                            return b"Identify test iPhone" not in tree.stdout
                        wait_for(sway, prompt_gone)
                        require("gi.repository.Gtk" not in sys.modules)
                        print("synthetic_prompt=closed",flush=True)
                    with running(gui,binaries/"tuxt-gui") as app:
                        def mapped():
                            tree=subprocess.run(["swaymsg","-t","get_tree","-r"],env=gui,
                                                capture_output=True,timeout=3,check=True)
                            return b"Receive-only check" in tree.stdout
                        wait_for(app,mapped)
                        check_scope(cli,device,revision)
                        # Ask only the synthetic window to close via xdg_toplevel.
                        require(not live and gui["SWAYSOCK"].startswith(str(root)+"/"))
                        subprocess.run(["swaymsg", f"[pid={app.pid}]", "kill"], env=gui,
                                       capture_output=True,timeout=3,check=True)
                        require(app.wait(timeout=5)==0)
                        check_scope(cli,device,revision)
                        print("synthetic_window=closed",flush=True)
                base=dict(initial,paired=True,map=True,mns=True,gap=False,paused=False)
                require(synchronized(base,revision))
                require(progress(initial)==set())
                require(progress(dict(base,mns=False,gap=True))=={"map"})
                require(progress(dict(base,mns=False))=={"map","inbox_scan"})
                require(progress(base)=={"map","mns","inbox_scan"})
                fixture={"org.bluez.Device1":{"Paired":{"data":True},"Bonded":{"data":True}}}
                require(bonded_paths({"first":fixture,"second":fixture})=={"first","second"})
                require(not synchronized(base,revision+1))
                for field in ("paired","map","mns","gap","paused","locked","permission_required"):
                    require(not synchronized(dict(base,**{field:not base[field]}),revision))
                pending=dict(base,validation=dict(empty=False,observed=True,matched=False))
                require(not synchronized(pending,revision))
                pending["validation"]["matched"]=True
                require(synchronized(pending,revision))
                updated=dict(base,sequence=base["sequence"]+1)
                require(not arrived(base,base) and not arrived(base,updated))
                require(arrived(base,dict(updated,validation=dict(identity="fixture",matched=True))))
                print("m4_rehearsal=pass")
                return
            require(cached_locator(True, allow_unresolved=True, expected=locator if mode=="--verified-live" else None) == locator)
            gui["WAYLAND_DISPLAY"]=str(display)
            try:
                with running(gui,binaries/"tuxt-gui") as app:
                    time.sleep(1)
                    require(app.poll() is None)
                    print("m4_window=ready",flush=True)
                    seen=set()
                    ready=False
                    imported=False
                    deadline=time.monotonic()+270
                    while app.poll() is None and time.monotonic()<deadline:
                        status=cli("status")
                        require(status["revision"]==revision and not status["locked"])
                        if denial := access_denial(status):
                            print("m4_permission=required",flush=True)
                            print("m4_denial_stage="+denial,flush=True)
                            sys.exit(1)
                        if mode=="--verified-live":
                            require(not status["pbap"] and not status["ancs"])
                            gates=progress(status)
                            for gate in sorted(gates-seen):
                                print(f"m4_{gate}=ready",flush=True)
                            require((seen & {"map","mns"}) <= gates)
                            seen.update(gates)
                        if ready:
                            require(status["map"] and status["mns"] and not status["paused"])
                        elif synchronized(status,revision):
                            print("m4_map_mns=ready",flush=True)
                            ready=True
                        if contacts and not imported and status["pbap"]:
                            imported=True
                            print("m4_pbap=completed",flush=True)
                        time.sleep(2)
                    if app.poll() != 0:
                        print("m4_window=timeout" if app.poll() is None else "m4_window=abnormal_exit",flush=True)
                        raise RuntimeError
                    print("m4_window=closed",flush=True)
                    after=cli("status")
                    require(ready and synchronized(after,revision))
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
                print("m4_closeout=paused_empty_queue",flush=True)
            check=final["validation"]
            require((check["empty"] and not check["observed"]) or check["matched"])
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
        expected=None
        if mode in ("--verified-live","--verified-check-only"):
            stage="verification"
            with tempfile.TemporaryDirectory(prefix="tuxt-prompt-",dir="/dev/shm") as temp:
                env=dict(environment(Path(temp)), WAYLAND_DISPLAY=str(display), GDK_BACKEND="wayland",
                         GTK_A11Y="none", GSK_RENDERER="cairo", LANG="C.UTF-8", GSETTINGS_BACKEND="memory")
                expected=private_target(env)
                require(len(expected)==17)
            stage="cached_bond"
        locator=cached_locator(True, expected=expected)
        if mode in ("--check-only","--verified-check-only"):
            print("m4_prerequisites=pass")
            sys.exit(0)
    if mode=="--verified-live":
        bonds=bonded_paths(cached_objects())
        require(bonds)
    stage="session"
    try:
        with tempfile.TemporaryDirectory(prefix="tuxt-check-",dir="/dev/shm") as directory:
            validate(Path(directory),locator,mode in ("--verified-live","--live","--background","--contacts","--email"),display)
    finally:
        if mode=="--verified-live":
            require(bonded_paths(cached_objects())==bonds)
            print("m4_bonds=unchanged",flush=True)
            print("m4_cleanup=complete",flush=True)
except Exception:
    print(f"m4_receive={stage}_incomplete")
    sys.exit(1)
PY
