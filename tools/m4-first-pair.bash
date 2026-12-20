#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# One manually operated Classic onboarding session. No automatic pairing or retry.
# The production GUI retains its ordinary controls. Never send, queue or import.
set -euo pipefail
set +x
umask 077
ulimit -c 0
cd "$(dirname "$0")/.."
[[ $# == 1 && -z ${CI:-} && $UID != 0 && $UID == "$EUID" ]] || exit 2
case "$1" in
    --check-desktop|--rehearse) families=AF_UNIX ;;
    --live) families="AF_UNIX AF_BLUETOOTH" ;;
    *) exit 2 ;;
esac
for binary in target/debug/tuxt{,d,-gui}; do
    [[ -f $binary && -x $binary && -O $binary && ! -L $binary ]] || exit 2
    (( (8#$(stat -c %a "$binary") & 06022) == 0 )) || exit 2
done
[[ $(stat -f -c %T /dev/shm) == tmpfs ]] || exit 2
export PATH=/usr/bin:/bin LC_ALL=C.UTF-8
exec systemd-run --user --quiet --wait --collect --pipe --working-directory="$PWD" \
    -p "RestrictAddressFamilies=$families" -p LimitCORE=0 -p MemorySwapMax=0 \
    -p NoNewPrivileges=yes -p UMask=0077 -p RuntimeMaxSec=540 \
    /usr/bin/python3 -I -B - "$1" 2>/dev/null <<'PY'
from pathlib import Path
import json, os, secrets, subprocess, sys, tempfile, time
sys.path[:0]=[str(Path(d).resolve()) for d in ("tests","tools")]
from desktop import running, wait_for
from m3_private import access_denial, check_scope, disposable_bus, environment, require, restricted, swap_disabled

mode=sys.argv[1]
live=mode=="--live"
binaries=Path("target/debug").resolve()

def report(value):
    print(("synthetic_" if mode=="--rehearse" else "first_pair_")+value,flush=True)

def run(root,display):
    global stage
    env=environment(root)
    def cli(command,*args,payload=b""):
        require(command in ("status","devices","outbox","pause") or
                (not live and command in ("setup","save-device","select-device")))
        result=subprocess.run([binaries/"tuxt",command,*args],env=env,input=payload,
                              capture_output=True,check=True,timeout=35)
        return json.loads(result.stdout)
    with disposable_bus(root,env) as ring:
        daemon=env.copy()
        if live:
            daemon["DBUS_SYSTEM_BUS_ADDRESS"]="unix:path=/run/dbus/system_bus_socket"
        with running(daemon,binaries/"tuxtd",drain=55) as service:
            wait_for(service,(root/"tuxt/tuxt.sock").is_socket)
            require(cli("status")["locked"] is True)
            gui=dict(env,GDK_BACKEND="wayland",GTK_A11Y="none",GSK_RENDERER="cairo",
                     LANG="C.UTF-8",GSETTINGS_BACKEND="memory")
            stage="window"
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
                            return b"Tuxt Messenger" in tree.stdout
                        wait_for(app,mapped)
                require(not cli("setup")["locked"])
                device=cli("save-device",payload=secrets.token_bytes(6).hex(":").encode())["device_id"]
                require(cli("select-device","--revision","0",payload=device.encode())["revision"]==1)
            else:
                gui["WAYLAND_DISPLAY"]=str(display)
            def verify_empty():
                page=cli("outbox","--revision","1")
                require(page["revision"]==1 and page["rows"]==[] and not page["truncated"])
            seen=set()
            ready=False
            def profiles_ready(status):
                return (all(status.get(key) is True for key in ("paired","map","mns"))
                        and all(status.get(key) is False for key in ("gap","paused","permission_required")))
            def observe(status):
                require(status["revision"]==1 and not status["pbap"] and not status["ancs"])
                for key,ok in (("selection",True),("paired",status["paired"]),
                               ("map",status["map"]),("mns",status["mns"]),
                               ("scan_complete",status["map"] and not status["gap"])):
                    if ok and key not in seen:
                        seen.add(key)
                        report(f"{key}_seconds={int(time.monotonic()-start)}")
                if denial := access_denial(status):
                    report("permission=required")
                    report("denial_stage="+denial)
                    return False
                return all(key not in seen or status[key] for key in ("paired","map","mns"))
            start=time.monotonic()
            try:
                if live:
                    with running(gui,binaries/"tuxt-gui") as app:
                        report("timer=started")
                        stage="session"
                        unlocked=False
                        while app.poll() is None and time.monotonic()-start<300:
                            time.sleep(1)
                            require(service.poll() is None and ring.poll() is None)
                            status=cli("status")
                            if status["locked"]:
                                require(not unlocked)
                                continue
                            if not unlocked:
                                report("history=unlocked")
                                unlocked=True
                            if status["configured"]:
                                if not observe(status):
                                    ready=False
                                    break
                                verify_empty()
                                ready=profiles_ready(status)
                                if ready and "ready" not in seen:
                                    seen.add("ready")
                                    report(f"profiles_ready_seconds={int(time.monotonic()-start)}")
                            else:
                                require(not seen)
                        ready=ready and app.poll()==0
                        report(f"window_end_seconds={int(time.monotonic()-start)}")
                else:
                    sample=cli("status")
                    require(observe(sample) and seen=={"selection"})
                    verify_empty()
                    synthetic=dict(sample,paired=True,map=True,mns=True,gap=False,paused=False)
                    require(profiles_ready(synthetic))
                    for key in ("paired","map","mns","gap","paused","permission_required"):
                        require(not profiles_ready(dict(synthetic,**{key:not synthetic[key]})))
                    require(observe(synthetic) and {"map","mns","scan_complete"} <= seen)
                    require(not observe(dict(synthetic,mns=False)))
                    require(not observe(sample))
                    require(not observe(dict(sample,permission_required=True,denial_stage="handshake")))
                    ready=True
            finally:
                stage="closeout"
                status=cli("status")
                if live:
                    ready=ready and profiles_ready(status)
                if not status["locked"] and status["configured"]:
                    require(cli("pause")["connected"] is False)
                    registry=cli("devices")
                    device,=registry["devices"]
                    check_scope(cli,device["device_id"],1)
                    report("closeout=paused_empty")
                else:
                    report("closeout=no_accessible_selection")
            return ready

stage="isolation"
try:
    require(restricted() and swap_disabled())
    display=None
    if mode!="--rehearse":
        stage="desktop"
        display=Path(os.environ["XDG_RUNTIME_DIR"])/os.environ["WAYLAND_DISPLAY"]
        require(display.is_absolute() and display.is_socket() and display.stat().st_uid==os.getuid())
        stage="competing_daemon"
        require(subprocess.run(["pgrep","-u",str(os.getuid()),"-x","tuxtd"],
                               capture_output=True,timeout=5).returncode==1)
        if mode=="--check-desktop":
            report("desktop=ready")
            sys.exit(0)
    stage="private_store"
    with tempfile.TemporaryDirectory(prefix="tuxt-check-",dir="/dev/shm") as directory:
        ready=run(Path(directory),display)
    report("cleanup=complete")
    if not live:
        report("rehearsal=pass")
    sys.exit(0 if ready else 1)
except Exception:
    report(stage+"=incomplete")
    sys.exit(2)
PY
