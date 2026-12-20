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
import json, os, secrets, socket, subprocess, sys, tempfile, time
sys.path[:0]=[str(Path(d).resolve()) for d in ("tests","tools")]
from desktop import running, wait_for
from m3_private import access_denial, cached_objects, check_scope, disposable_bus, environment, require, restricted, swap_disabled

mode=sys.argv[1]
live=mode=="--live"
binaries=Path("target/debug").resolve()

def report(value):
    print(("synthetic_" if mode=="--rehearse" else "first_pair_")+value,flush=True)

MNS="00001133-0000-1000-8000-00805f9b34fb"

def publication(objects):
    radio,=(obj["org.bluez.Adapter1"] for obj in objects.values() if "org.bluez.Adapter1" in obj)
    require(radio["Powered"]["data"] is True)
    ids=radio["UUIDs"]["data"]
    require(isinstance(ids,list))
    return any(value.lower()==MNS for value in ids)

# Fixed debug events from the selected device only. Never print a datagram
# before exact validation. BlueZ resolving the phone is the reverse direction
# from the phone browsing our MNS record.
UNSAFE={b"blocked",b"bond_lost",b"link_down",b"watch_ended",b"watch_failed",
        b"pause_disconnected",b"pause_unknown",b"sdp_failed",b"sdp_ended"}
PAUSED={b"pause_resolved",b"pause_unresolved"}
CHECKPOINTS=[b"mns_before_pair",b"mns_after_pair",b"sdp_open"]
TRACE=UNSAFE | PAUSED | set(CHECKPOINTS) | {b"link_up",
                         b"bluez_resolved",b"bluez_unresolved",b"bond_seen"}

def diagnostic(events):
    if UNSAFE.intersection(events):
        return "stopped"
    phases=[e for e in events if e in PAUSED or e in CHECKPOINTS]
    if phases[:-1]==CHECKPOINTS and phases[-1] in PAUSED:
        return "observed"
    return "incomplete"

def permission_safe(status, steps, trace):
    # The bond can be visible while the bounded SDP open is still pending.
    # Require full evidence by the prompt, and keep profiles off until Resume.
    if b"prompt" in steps and diagnostic(trace)!="observed":
        return False
    return b"resume" in steps or (status["paused"] and not status["map"] and not status["mns"])

def run(root,display):
    with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as monitor:
        monitor.bind(str(root/"steps"))
        monitor.setblocking(False)
        return session(root,display,monitor)

def session(root,display,monitor):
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
            daemon["TUXT_PAIR_MONITOR"]=str(root/"steps")
            daemon["DBUS_SYSTEM_BUS_ADDRESS"]="unix:path=/run/dbus/system_bus_socket"
        with running(daemon,binaries/"tuxtd",drain=55) as service:
            wait_for(service,(root/"tuxt/tuxt.sock").is_socket)
            require(cli("status")["locked"] is True)
            gui=dict(env,TUXT_PAIR_MONITOR=str(root/"steps"),GDK_BACKEND="wayland",GTK_A11Y="none",GSK_RENDERER="cairo",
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
            steps=[]
            trace=[]
            sequence=[b"prompt",b"review",b"confirmed",b"resume",b"composer"]
            def milestones():
                while True:
                    try:
                        event=monitor.recv(32)
                    except BlockingIOError:
                        return
                    if event in TRACE:
                        trace.append(event)
                        report(f"{event.decode()}_seconds={int(time.monotonic()-start)}")
                        continue
                    if event == b"setup_resume":
                        require(steps == [b"prompt", b"review"])
                        sequence[2:2] = [b"setup_resume", b"setup_done"]
                    if event == b"setup_stopped":
                        require(steps == sequence[:3] and steps[-1] == b"setup_resume")
                        report("setup=stopped")
                        steps.append(event)
                        continue
                    require(event in sequence)
                    if event==b"composer" and (not ready or event in steps):
                        continue
                    if event==b"composer":
                        report(f"composer_elapsed_ms={int((time.monotonic()-start)*1000)}")
                    require(sequence[len(steps):len(steps)+1] == [event])
                    steps.append(event)
                    report(f"{event.decode()}_seconds={int(time.monotonic()-start)}")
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
                # An explicit opening clears cached provider state until
                # BlueZ checks the bond again. Require pairing throughout
                # review and again once either messaging profile is ready.
                opening = (b"resume" in steps or b"setup_resume" in steps and b"setup_done" not in steps)
                if "paired" in seen and not status["paired"] and (not opening or status["map"] or status["mns"]):
                    return False
                return all(key not in seen or status[key] for key in ("map","mns"))
            if live:
                stage="publication_baseline"
                require(not publication(cached_objects()))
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
                            milestones()
                            if diagnostic(trace)=="stopped":
                                ready=False
                                break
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
                                if b"setup_stopped" in steps:
                                    ready=False
                                    break
                                if not permission_safe(status,steps,trace):
                                    report("permission_gate=incomplete")
                                    ready=False
                                    break
                                if b"mns_before_pair" in trace and b"resume" not in steps:
                                    if not publication(cached_objects()):
                                        report("local_mns=absent")
                                        ready=False
                                        break
                                    if "publication" not in seen:
                                        seen.add("publication")
                                        report("local_mns=present")
                                verify_empty()
                                ready=profiles_ready(status)
                                if ready and "ready" not in seen:
                                    seen.add("ready")
                                    report(f"profiles_ready_seconds={int(time.monotonic()-start)}")
                            else:
                                require(not seen)
                        milestones()
                        report("window_end="+("runner_stop" if app.poll() is None else "gui_exit"))
                        ordered=steps[:len(sequence)-1]==sequence[:-1]
                        report("permission_sequence="+("observed" if ordered else "unverified"))
                        report("pair_diagnostics="+diagnostic(trace))
                        ready=ready and steps==sequence and diagnostic(trace)=="observed"
                        ready=ready and app.poll()==0
                        report(f"window_end_seconds={int(time.monotonic()-start)}")
                else:
                    radio={"Powered":{"data":True},"UUIDs":{"data":[]}}
                    objects={"fixture":{"org.bluez.Adapter1":radio}}
                    require(not publication(objects))
                    radio["UUIDs"]["data"].append(MNS.upper())
                    require(publication(objects))
                    radio["UUIDs"]["data"].clear()
                    require(not publication(objects))
                    report("local_mns_check=pass")
                    before=[b"mns_before_pair",b"link_up",b"bond_seen",b"mns_after_pair"]
                    require(diagnostic(before+[b"pause_resolved"])=="incomplete")
                    before.append(b"sdp_open")
                    require(diagnostic(before)=="incomplete")
                    require(diagnostic(before[::-1]+[b"pause_resolved"])=="incomplete")
                    for event in before+[b"pause_unresolved",b"bluez_resolved"]:
                        monitor.sendto(event,str(root/"steps"))
                    milestones()
                    require(not steps and diagnostic(trace)=="observed")
                    for event in UNSAFE:
                        require(diagnostic(trace+[event])=="stopped")
                    monitor.sendto(b"invalid_fixture",str(root/"steps"))
                    try:
                        milestones()
                    except RuntimeError:
                        pass
                    else:
                        raise RuntimeError
                    report("pair_diagnostics=pass")
                    ready=True
                    for event in sequence:
                        monitor.sendto(event,str(root/"steps"))
                    milestones()
                    require(steps==sequence)
                    sample=cli("status")
                    require(observe(sample) and seen=={"selection"})
                    paired=dict(sample,paired=True,paused=True)
                    require(permission_safe(paired,[],before[:-1]))
                    require(not permission_safe(paired,[b"prompt"],before[:-1]))
                    require(permission_safe(paired,[b"prompt"],trace))
                    for key in ("map","mns"):
                        require(not permission_safe(dict(paired,**{key:True}),sequence[:3],trace))
                    require(not permission_safe(dict(paired,paused=False),sequence[:3],trace))
                    require(permission_safe(dict(paired,paused=False,map=True),sequence[:4],trace))
                    steps.clear()
                    for event in [b"prompt", b"review", b"setup_resume", b"setup_done"]:
                        monitor.sendto(event,str(root/"steps"))
                    milestones()
                    require(steps==sequence[:4] and permission_safe(paired,steps,trace))
                    require(not permission_safe(dict(paired,map=True),steps,trace))
                    require(not permission_safe(dict(paired,paused=False),steps,trace))
                    for event in [b"confirmed",b"resume",b"composer"]:
                        monitor.sendto(event,str(root/"steps"))
                    milestones()
                    require(steps==sequence)
                    report("permission_gate=pass")
                    verify_empty()
                    synthetic=dict(sample,paired=True,map=True,mns=True,gap=False,paused=False)
                    require(profiles_ready(synthetic))
                    for key in ("paired","map","mns","gap","paused","permission_required"):
                        require(not profiles_ready(dict(synthetic,**{key:not synthetic[key]})))
                    require(observe(synthetic) and {"map","mns","scan_complete"} <= seen)
                    require(not observe(dict(synthetic,mns=False)))
                    require(not observe(dict(synthetic,paired=False)))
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
