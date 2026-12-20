#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# One ordinary connection, never request a send, pairing, refresh or retry.
set +x
set -euo pipefail
umask 077
ulimit -c 0
[[ $# == 1 && -z ${CI:-} && $UID != 0 && $UID == "$EUID" ]] || exit 2
cd "$(dirname "$0")/.."
case "$1" in --rehearse|--live) ;; *) exit 2 ;; esac
exec systemd-run --user --quiet --wait --collect --pipe --working-directory="$PWD"     -p RestrictAddressFamilies=AF_UNIX -p LimitCORE=0 -p MemorySwapMax=0     -p NoNewPrivileges=yes -p UMask=0077 -p RuntimeMaxSec=1100     /usr/bin/python3 -I -B -u - "$1" 2>/dev/null <<'PY'
from pathlib import Path
import os, json, subprocess, sys, socket, tempfile, time
sys.path.insert(0,str(Path("tools").resolve()))
from m3_private import require, cached_locator, environment, restricted, swap_disabled, access_denial
live=sys.argv[1]=="--live"
stage="isolation"

def cli(*args,payload=b""):
    require(live and args[0] in {"status","devices","save-device","select-device","outbox","connect","messages","pause"})
    return json.loads(subprocess.run(["/usr/bin/tuxt",*args],input=payload,capture_output=True,
                        check=True,timeout=110 if args[0]=="connect" else 18).stdout)

def target():
    display=Path(os.environ["XDG_RUNTIME_DIR"])/os.environ["WAYLAND_DISPLAY"]
    require(display.is_socket() and display.stat().st_uid==os.getuid())
    with tempfile.TemporaryDirectory(dir="/dev/shm") as tmp:
        env=dict(environment(Path(tmp)),WAYLAND_DISPLAY=str(display),GDK_BACKEND="wayland",
                 GTK_A11Y="none",GSK_RENDERER="cairo",LANG="C.UTF-8",GSETTINGS_BACKEND="memory")
        reader,writer=socket.socketpair()
        with reader,writer:
            fd=writer.fileno()
            subprocess.run([sys.executable,"-I","-B","tools/m4_prompt.py",str(fd)],
                input=b"",pass_fds=(fd,),env=env,capture_output=True,check=True,timeout=165)
            writer.close()
            reader.settimeout(2)
            expected=reader.recv(18,socket.MSG_WAITALL)
            require(len(expected)==17)
    return cached_locator(True,expected=expected)

def empty(page,rev):
    return page["revision"]==rev and page["truncated"] is False and page["rows"]==[]

def verify(rev,paused):
    s=checked(cli("status"),rev,paused)
    require(s["permission_required"] is False)
    return s

def checked(s,rev,paused):
    require(s["revision"]==rev and s["configured"] is True and s["paused"] is paused)
    require(all(s[k] is False for k in ("locked","pbap","ancs")))
    if paused:
        require(s["map"] is False and s["mns"] is False)
    else:
        require(s["map"] and s["paired"])
    return s

def gui():
    code=subprocess.run(["pgrep","-u",str(os.getuid()),"-x","tuxt-gui"],capture_output=True).returncode
    require(code in (0,1))
    return code==0

def ready(s):
    return s["mns"] is True and s["gap"] is False

def one(before,after):
    known={r["message_id"] for r in before["rows"]}
    new=[r for r in after["rows"] if r["message_id"] not in known]
    return (after["revision"]==before["revision"] and after["sequence"]==before["sequence"]+1
            and len(new)==1 and new[0]["status"]=="received" and new[0]["read_only"] is False)

def session(call,locator):
    global stage
    stage="selection"
    status=call("status")
    require(status["locked"] is False and (not status["configured"] or status["paused"] is True))
    rev=status["revision"]
    saved=call("save-device",payload=locator)
    require(saved["revision"]==rev)
    device=saved["device_id"]
    selected=call("select-device","--revision",str(rev),payload=device.encode())
    require(selected["device_id"]==device)
    rev=selected["revision"]
    require([r["device_id"] for r in call("devices")["devices"] if r["selected"]]==[device])
    require(empty(call("outbox","--revision",str(rev)),rev))
    return rev

def observe_launch(is_open, delay):
    # A short-lived GUI may have exited by the final duplicate check.
    # An observed process alone cannot establish which thread opened.
    seen=False
    for _ in range(22):
        if not seen and is_open():
            print("gui_launch=observed")
            seen=True
        delay(1)
    return seen

def monitor(rev):
    global stage
    stage="profiles"
    end=time.monotonic()+60
    while not ready(verify(rev,False)):
        require(time.monotonic()<end)
        time.sleep(1)
    print("secure_map=pass\nmns=pass\nscan=complete")
    stage="desktop"
    subprocess.run(["gio","launch","/usr/share/applications/org.tuxt.Messenger.desktop"],
                   capture_output=True,check=True,timeout=10)
    end=time.monotonic()+150
    opened=False
    while True:
        require(time.monotonic()<end and ready(verify(rev,False)))
        if gui():
            if not opened:
                print("gui=open")
            opened=True
        elif opened:
            break
        time.sleep(1)
    stage="baseline"
    before=cli("messages")
    require(before["revision"]==rev and ready(verify(rev,False)))
    require(empty(cli("outbox","--revision",str(rev)),rev))
    print("gui=closed\nbackground=ready")
    stage="incoming"
    end=time.monotonic()+300
    while time.monotonic()<end:
        time.sleep(1)
        s=verify(rev,False)
        require(ready(s))
        if s["sequence"]!=before["sequence"]:
            print("inbound_change=observed")
            observe_launch(gui,time.sleep)
            require(ready(verify(rev,False)) and one(before,cli("messages")))
            print("single_direct_commit=pass")
            print("gui_after_alert="+("open" if gui() else "closed"))
            return
    raise RuntimeError

def run():
    global stage
    require(not gui())
    stage="verification"
    locator=target()
    rev=session(cli,locator)
    verify(rev,True)
    stage="link"
    require(cached_locator(True,expected=locator,allow_unresolved=True)==locator)
    stage="connection"
    receive(cli,monitor,rev)

def receive(call,observe,rev):
    scope=("--revision",str(rev))
    try:
        require(call("connect",*scope)["connected"] is True)
        observe(rev)
    finally:
        # Disconnect preserves the denial stage. Never gate pause on status.
        try:
            require(call("pause",*scope)["connected"] is False)
            s=checked(call("status"),rev,True)
            if denial:=access_denial(s):
                print("denial="+denial)
            require(empty(call("outbox",*scope),rev))
        except Exception:
            print("closeout=unconfirmed")
            raise
        print("closeout=paused_empty")

def rehearse():
    before=dict(revision=1,sequence=3,rows=[])
    row=dict(message_id="fixture",status="received",read_only=False)
    after=dict(before,sequence=4,rows=[row])
    require(one(before,after) and not one(before,dict(after,sequence=5)))
    require(not one(before,dict(after,rows=[row,row])))
    require(not ready(dict(mns=False,gap=False)) and not ready(dict(mns=True,gap=True)))
    def fixture(cmd,*args,**kwargs):
        return {"status":dict(locked=False,configured=True,paused=True,revision=1),
            "save-device":dict(revision=1,device_id="fixture"),
            "select-device":dict(revision=1,device_id="fixture"),
            "devices":dict(devices=[dict(device_id="fixture",selected=True)]),
            "outbox":dict(before,truncated=False)}[cmd]
    require(session(fixture,b"fixture")==1)
    require(not empty(dict(before,truncated=True),1))
    samples=iter([False,True,False])
    require(observe_launch(lambda:next(samples),lambda _:None))
    require(not observe_launch(lambda:False,lambda _:None))
    from contextlib import redirect_stdout
    import io
    calls=[]
    def timeout(cmd,*args):
        calls.append((cmd,*args))
        if cmd=="status":
            raise TimeoutError
        return {"connected":cmd=="connect"}
    try:
        with redirect_stdout(io.StringIO()):
            receive(timeout,lambda _:None,1)
    except TimeoutError:
        require(calls==[("connect","--revision","1"),("pause","--revision","1"),("status",)])
    else:
        raise RuntimeError
    print("synthetic_installed=pass")


if __name__=="__main__":
    try:
        require(restricted() and swap_disabled())
        run() if live else rehearse()
    except Exception:
        print("incomplete="+stage)
        sys.exit(1)
PY
