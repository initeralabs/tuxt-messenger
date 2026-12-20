#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Synthetic graphical startup. A private session bus has no service activation.
set -euo pipefail
[[ -z ${CI:-} && $UID != 0 && $# == 1 ]] || exit 2
cd "$(dirname "$0")/.."
if [[ $1 != --rehearse ]]; then
    name=tuxt-m4-check
    entry=$(getent passwd "$name")
    IFS=: read -r user _ uid gid description home shell <<< "$entry"
    [[ $user == "$name" && $uid != "$UID" && $uid -ge 1000 && $home == /home/$name &&
       $description == 'Tuxt graphical M4 check' && $shell == /usr/bin/bash &&
       $(id -G "$name") == "$gid" && ! -e /var/lib/systemd/linger/$name &&
       ! -e /run/user/$uid && -d $home && ! -L $home &&
       $(stat -c %u "$home") == "$uid" ]] || exit 2
    cmp -s packaging/systemd/tuxtd.service /usr/lib/systemd/user/tuxtd.service
    case $1 in
        --prepare|--resume)
            files=(tools/m4_graphical.py tools/m4_login.py tests/desktop.py tests/gui_desktop.py)
            if [[ $1 == --prepare ]]; then
                first=$(sudo -H -u "$name" find "$home" -mindepth 1 -print -quit)
                [[ -z $first ]] || exit 2
            else
                files=(tools/m4_graphical.py)
                sudo -H -u "$name" test ! -e "$home/.local/share/tuxt"
            fi
            for file in "${files[@]}"; do
                sudo -H -u "$name" /usr/bin/python3 -I -B -c '
import os, sys
os.umask(0o077)
with open(sys.argv[1]+".new", "xb") as f:
    f.write(sys.stdin.buffer.read())
os.replace(sys.argv[1]+".new", sys.argv[1])' "$home/${file##*/}" < "$file"
            done
            exec sudo systemd-run --quiet --pty --wait --collect --uid="$name" \
                --working-directory="$home" --setenv="HOME=$home" -p RestrictAddressFamilies=AF_UNIX \
                -p LimitCORE=0 -p MemorySwapMax=0 -p NoNewPrivileges=yes -p UMask=0077 \
                /usr/bin/dbus-run-session -- /usr/bin/python3 -I -B "$home/m4_graphical.py" seed ;;
        --login)
            [[ -f /etc/pam.d/omarchy-login && -f /etc/pam.d/login ]] || exit 2
            sudo -H -u "$name" test -f "$home/.bash_profile"
            sudo -H -u "$name" /usr/bin/python3 -I -B - --graphical-preflight < tools/m4_login.py
            exec sudo systemd-run --quiet --pty --wait --collect -p LimitCORE=0 \
                -p BindReadOnlyPaths=/etc/pam.d/omarchy-login:/etc/pam.d/login \
                /usr/bin/login "$name" ;;
        *) exit 2 ;;
    esac
fi
exec systemd-run --user --quiet --wait --collect --pipe --working-directory="$PWD" \
    -p RestrictAddressFamilies=AF_UNIX -p LimitCORE=0 -p MemorySwapMax=0 \
    -p NoNewPrivileges=yes -p UMask=0077 /usr/bin/python3 -I -B - <<'PY'
import json, os, secrets, subprocess, sys, tempfile, time
from pathlib import Path
from contextlib import contextmanager
sys.path[:0] = [str(Path(d).resolve()) for d in ("tests", "tools")]
from desktop import running, wait_for
from m3_private import environment, restricted, require, swap_disabled
from gui_desktop import run

bins = Path("target/debug").resolve()
stage = "isolation"

def check(home):
    global stage
    require(restricted() and swap_disabled())
    password = secrets.token_hex(32)
    address = secrets.token_hex(8) + "@example.invalid"
    text = secrets.token_hex(16)
    base = home/"session"
    base.mkdir(mode=0o700)
    env = dict(environment(base), HOME=str(home), XDG_DATA_HOME=str(home/".local/share"))
    control = base/"keyring"
    control.mkdir(mode=0o700)
    conf = base/"dbus.conf"
    conf.write_text(f"""<busconfig><type>session</type><listen>unix:path={base}/session</listen>
    <auth>EXTERNAL</auth><policy context="default"><allow user="{os.getuid()}"/>
    <allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>""")

    def cli(verb, *args, payload=b""):
        require(verb in {"status","setup","save-device","select-device","update-draft","outbox"})
        return json.loads(subprocess.run([bins/"tuxt",verb,*args], input=payload, env=env,
                                         capture_output=True, check=True, timeout=10).stdout)

    @contextmanager
    def ring():
        with running(env, "gnome-keyring-daemon","--foreground","--unlock","--components=secrets",
                     f"--control-directory={control}", secret=password.encode()) as child:
            def unlocked():
                reply = subprocess.run(["dbus-send","--session","--print-reply",
                    "--dest=org.freedesktop.secrets","/org/freedesktop/secrets/collection/login",
                    "org.freedesktop.DBus.Properties.Get","string:org.freedesktop.Secret.Collection",
                    "string:Locked"], env=env, capture_output=True, timeout=2)
                return reply.returncode == 0 and b"boolean false" in reply.stdout
            wait_for(child, unlocked)
            yield

    stage = "seed"
    socket = base/"tuxt/tuxt.sock"
    with running(env, "dbus-daemon","--nofork",f"--config-file={conf}") as bus:
        wait_for(bus,(base/"session").exists)
        with ring(), running(env,bins/"tuxtd") as service:
            wait_for(service,socket.is_socket)
            require(not cli("setup")["locked"])
            device = cli("save-device",payload=secrets.token_bytes(6).hex(":").encode())
            rev = cli("select-device","--revision","0",payload=device["device_id"].encode())["revision"]
            edit = dict(recipient=address,text=text,revision=rev,draft_revision=0)
            require(cli("update-draft","--stdin",payload=json.dumps(edit).encode())["draft_revision"]==1)
            require(cli("status")["paused"] and not cli("outbox","--revision",str(rev))["rows"])
        stage = "delayed"
        with running(env,bins/"tuxtd") as service:
            wait_for(service,socket.is_socket)
            require(cli("status")["locked"])
            with ring():
                time.sleep(2)
                require(cli("status")["locked"])
                print("late_keyring_history=locked",flush=True)
    stage = "graphical"
    runtime = home/"next"
    runtime.mkdir(mode=0o700)
    run(runtime,bins,migration=(home,password,address,text))

try:
    with tempfile.TemporaryDirectory(dir="/dev/shm",prefix="tuxt-check-") as directory:
        check(Path(directory))
except Exception:
    print("rehearsal_incomplete="+stage)
    sys.exit(1)
print("graphical_rehearsal=pass")
PY
