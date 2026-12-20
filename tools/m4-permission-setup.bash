#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# One explicit setup handshake on an existing bond. No pairing, normal
# connection, mailbox, notifications, submission or recovery in this policy.
set +x
set -euo pipefail
umask 077
ulimit -c 0
export PATH=/usr/bin:/bin LC_ALL=C.UTF-8
[[ $# == 1 && -z ${CI:-} && $UID != 0 && $UID == "$EUID" ]] || exit 2
case "$1" in
    --rehearse) families=AF_UNIX ;;
    --live) families="AF_UNIX AF_BLUETOOTH" ;;
    *) exit 2 ;;
esac
cd "$(dirname "$0")/.."
for binary in target/debug/tuxt{,d}; do
    [[ -f $binary && -x $binary && -O $binary && ! -L $binary ]] || exit 2
    (( (8#$(stat -c %a "$binary") & 06022) == 0 )) || exit 2
done
[[ $(stat -f -c %T /dev/shm) == tmpfs ]] || exit 2
exec systemd-run --user --quiet --wait --collect --pipe --working-directory="$PWD" \
    -p "RestrictAddressFamilies=$families" -p LimitCORE=0 -p MemorySwapMax=0 \
    -p NoNewPrivileges=yes -p UMask=0077 -p RuntimeMaxSec=510 \
    /usr/bin/python3 -I -B - "$1" 2>/dev/null <<'PY'
from pathlib import Path
import json, os, re, secrets, socket, subprocess, sys, tempfile, time
sys.path[:0] = [str(Path(d).resolve()) for d in ("tests","tools")]
from desktop import running, wait_for
from m3_private import (access_denial, cached_locator, cached_objects, check_scope,
                        disposable_bus, environment, require, restricted, swap_disabled)

live = sys.argv[1] == "--live"
binaries = Path("target/debug").resolve()
stage = "isolation"

def report(line):
    print(("setup_only_" if live else "synthetic_") + line, flush=True)

def prompt(env, mode, fixture=b""):
    require(not live or not fixture)
    reader, writer = socket.socketpair()
    with reader, writer:
        fd = writer.fileno()
        subprocess.run([sys.executable, "-I", "-B", "tools/m4_prompt.py", str(fd), mode],
                       input=fixture, pass_fds=(fd,), env=env, timeout=165,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
        writer.close()
        reader.settimeout(2)
        return reader.recv(18, socket.MSG_WAITALL)

def baseline(objects, expected):
    # Retain the paired set only in memory for an exact closeout comparison.
    radio, = [obj["org.bluez.Adapter1"] for obj in objects.values() if "org.bluez.Adapter1" in obj]
    require(radio["Powered"]["data"] is True and radio["Discovering"]["data"] is False)
    paired = {path: dev["Address"]["data"].upper().encode()
              for path, obj in objects.items() if (dev := obj.get("org.bluez.Device1"))
              and dev["Paired"]["data"] is True and dev["Bonded"]["data"] is True}
    path, = [p for p, value in paired.items() if value == expected]
    require(objects[path]["org.bluez.Device1"]["Blocked"]["data"] is False)
    ids = radio["UUIDs"]["data"]
    require(isinstance(ids, list))
    return paired, any(v.lower()=="00001133-0000-1000-8000-00805f9b34fb" for v in ids)

def idle():
    require(subprocess.run(["pgrep","-x","tuxtd"],capture_output=True,timeout=5).returncode==1)

def session(root, env, gui):
    global stage
    stage = "target"
    fake = secrets.token_bytes(6).hex(":").upper().encode() if not live else b""
    if not live:
        for mode in ("target", "permission"):
            require(not prompt(gui, mode, b"cancel"))
    target = prompt(gui, "target", fake).upper()
    require(re.fullmatch(rb"(?:[0-9A-F]{2}:){5}[0-9A-F]{2}",target))
    stage = "bond"
    if live:
        idle()
        bonds, present = baseline(cached_objects(), target)
        require(not present)
    else:
        require(target == fake)
        prop = lambda v: {"data":v}
        objects = {"radio":{"org.bluez.Adapter1":{"Powered":prop(True),"Discovering":prop(False),"UUIDs":prop([])}}}
        for key, addr in (("test",fake), ("other",secrets.token_bytes(6).hex(":").upper().encode())):
            objects[key] = {"org.bluez.Device1":dict(Address=prop(addr.decode()), Paired=prop(True),
                            Bonded=prop(True), Blocked=prop(False))}
        bonds, present = baseline(objects, fake)
        require(len(bonds) == 2 and not present)
        objects["test"]["org.bluez.Device1"]["Blocked"] = prop(True)
        try:
            baseline(objects, fake)
        except RuntimeError:
            pass
        else:
            raise RuntimeError
    report("target=verified")
    def cli(command,*args,payload=b""):
        require(command in ("status","setup","devices","save-device","select-device","outbox","pause"))
        result = subprocess.run([binaries/"tuxt",command,*args],env=env,input=payload,
                                capture_output=True,timeout=35,check=True)
        return json.loads(result.stdout)
    stage = "private_store"
    daemon = env.copy()
    if live:
        daemon["DBUS_SYSTEM_BUS_ADDRESS"]="unix:path=/run/dbus/system_bus_socket"
    success = False
    with disposable_bus(root,env) as ring:
        with running(daemon,binaries/"tuxtd","--validation-permission-setup",drain=40) as service:
            wait_for(service,(root/"tuxt/tuxt.sock").is_socket)
            require(cli("status")["locked"] and not cli("setup")["locked"])
            device = cli("save-device",payload=target)["device_id"]
            require(cli("select-device","--revision","0",payload=device.encode())["revision"]==1)
            before = check_scope(cli,device,1)
            report("route=paused_empty")
            stage = "confirmation"
            require(prompt(gui,"permission",fake)==b"resume")
            stage = "link_gate"
            require(check_scope(cli,device,1)==before)
            if live:
                require(baseline(cached_objects(),target)==(bonds,False))
                require(cached_locator(True,expected=target).upper()==target)
            require(ring.poll() is None and service.poll() is None)
            stage = "attempt"
            try:
                report("attempt=one")
                start = time.monotonic()
                reply = subprocess.run([binaries/"tuxt","validation-permission-setup"],env=env,
                                       input=b"",capture_output=True,timeout=50)
                report(f"elapsed_ms={int((time.monotonic()-start)*1000)}")
                after = check_scope(cli,device,1)
                require(after["sequence"] == before["sequence"])
                if not live:
                    require(reply.returncode==1 and json.loads(reply.stderr)=={"error":"offline"})
                    report("absent_bus=stopped")
                    success = True
                elif denial := access_denial(after):
                    report("denial="+denial)
                elif reply.returncode==0 and after["paired"] is True and json.loads(reply.stdout)=={
                        "revision":1, "handshake":True, "paused":True}:
                    report("handshake=closed")
                    success = True
                else:
                    report("outcome=unverified")
            finally:
                require(cli("pause")["connected"] is False)
                check_scope(cli,device,1)
                report("closeout=paused_empty")
    if live:
        stage = "cleanup"
        require(service.returncode==0)
        for _ in range(10):
            current,present = baseline(cached_objects(),target)
            require(current==bonds)
            if not present:
                break
            time.sleep(0.25)
        require(not present)
        report("bonds=unchanged local_mns=removed")
    return success

try:
    require(restricted() and swap_disabled())
    with tempfile.TemporaryDirectory(prefix="tuxt-check-",dir="/dev/shm") as folder:
        root = Path(folder)
        env = environment(root)
        gui = dict(env,GDK_BACKEND="wayland",GTK_A11Y="none",GSK_RENDERER="cairo",
                   LANG="C.UTF-8",GSETTINGS_BACKEND="memory")
        stage = "desktop"
        if live:
            display = Path(os.environ["XDG_RUNTIME_DIR"])/os.environ["WAYLAND_DISPLAY"]
            require(display.is_absolute() and display.is_socket() and display.stat().st_uid==os.getuid())
            idle()
            gui["WAYLAND_DISPLAY"] = str(display)
            ok = session(root,env,gui)
        else:
            config=root/"sway.conf"
            config.write_text("output * mode 1100x760\nxwayland disable\n")
            gui.update(WLR_BACKENDS="headless",WLR_RENDERER="pixman",WLR_LIBINPUT_NO_DEVICES="1")
            with running(gui,"sway","-c",config) as sway:
                wait_for(sway,lambda:any(p.is_socket() for p in root.glob("wayland-*")))
                gui["WAYLAND_DISPLAY"]=next(p.name for p in root.glob("wayland-*") if p.is_socket())
                ok = session(root,env,gui)
    report("cleanup=complete")
    sys.exit(0 if ok else 1)
except Exception:
    report(stage+"=incomplete")
    sys.exit(2)
PY
