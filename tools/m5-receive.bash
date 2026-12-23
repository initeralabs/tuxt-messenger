#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# One authorized inbox scan, followed by a private offline TUI check.
set +x
set -euo pipefail
[[ -z ${CI:-} && $# == 1 && $UID != 0 && $UID == "$EUID" ]] || exit 2
exec 2>/dev/null
ulimit -c 0
umask 077
export PATH=/usr/bin:/bin LC_ALL=C.UTF-8
case "$1" in
    --rehearse|--rehearse-browse) families=AF_UNIX ;;
    --verified-live|--verified-live-browse) families="AF_UNIX AF_BLUETOOTH" ;;
    *) exit 2 ;;
esac
terminal_args=(--pipe)
if [[ $1 == *-browse ]]; then
    [[ -t 0 && -t 1 && -n ${TERM:-} && $TERM != dumb ]] || exit 2
    terminal_args=(--pty --setenv="TERM=$TERM")
fi
cd "$(dirname "$0")/.."
for binary in target/debug/tuxt{,d,-tui}; do
    [[ -f $binary && -x $binary && -O $binary && ! -L $binary ]] || exit 2
    flags=$(stat -c %a "$binary")
    (( (8#$flags & 06022) == 0 )) || exit 2
done
[[ $(stat -f -c %T /dev/shm) == tmpfs ]] || exit 2
exec systemd-run --user --quiet --wait --collect "${terminal_args[@]}" --working-directory="$PWD" \
    -p "RestrictAddressFamilies=$families" -p LimitCORE=0 -p MemorySwapMax=0 \
    -p NoNewPrivileges=yes -p UMask=0077 -p RuntimeMaxSec=480 \
    /usr/bin/python3 -I -B -c "$(cat <<'PY'
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile

sys.path[:0] = [str(Path(d).resolve()) for d in ("tests", "tools")]
from desktop import running, wait_for
from m5_clients import terminal
from m3_private import (cached_locator, cached_objects, check_scope, disposable_bus,
                        environment, require, restricted, swap_disabled, wait_scan)

live = sys.argv[1].startswith("--verified-live")
browse = sys.argv[1].endswith("-browse")
binaries = Path("target/debug").resolve()


def bonds():
    return {name for name, obj in cached_objects().items()
            if (dev := obj.get("org.bluez.Device1"))
            and dev["Paired"]["data"] is True and dev["Bonded"]["data"] is True}


def prompt(env, fixture=b""):
    reader, writer = socket.socketpair()
    with reader, writer:
        fd = writer.fileno()
        subprocess.run([sys.executable, "-I", "-B", "tools/m4_prompt.py", str(fd), "target"],
                       input=fixture, pass_fds=(fd,), env=env, timeout=165,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
        writer.close()
        reader.settimeout(2)
        return reader.recv(18, socket.MSG_WAITALL)


def identify(root):
    env = dict(environment(root), GDK_BACKEND="wayland", GTK_A11Y="none",
               GSK_RENDERER="cairo", LANG="C.UTF-8", GSETTINGS_BACKEND="memory")
    if live:
        display = Path(os.environ["XDG_RUNTIME_DIR"]) / os.environ["WAYLAND_DISPLAY"]
        require(display.is_absolute() and display.is_socket() and display.stat().st_uid == os.getuid())
        expected = prompt(dict(env, WAYLAND_DISPLAY=str(display)))
        require(len(expected) == 17)
        return cached_locator(True, expected=expected)
    config = root / "sway.conf"
    config.write_text("output * mode 1100x760\nxwayland disable\n")
    env.update(WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_LIBINPUT_NO_DEVICES="1")
    with running(env, "sway", "-c", config) as sway:
        wait_for(sway, lambda: any(p.is_socket() for p in root.glob("wayland-*")))
        env["WAYLAND_DISPLAY"] = next(p.name for p in root.glob("wayland-*") if p.is_socket())
        fixture = secrets.token_bytes(6).hex(":").encode()
        require(not prompt(env, b"cancel") and prompt(env, fixture) == fixture)
        return fixture


def check(root, locator):
    global stage
    env = environment(root)
    path = root / "tuxt/tuxt.sock"

    def cli(command, *args, payload=b""):
        require(command in {"status", "devices", "save-device", "select-device", "setup",
                            "outbox", "pause", "connect"})
        reply = subprocess.run([binaries / "tuxt", command, *args], input=payload,
                               env=env, check=True, capture_output=True, timeout=60)
        return json.loads(reply.stdout)

    with disposable_bus(root, env):
        daemon = env.copy()
        if live:
            daemon["DBUS_SYSTEM_BUS_ADDRESS"] = "unix:path=/run/dbus/system_bus_socket"
        with running(daemon, binaries / "tuxtd", "--validation-receive-only", drain=55) as service:
            wait_for(service, path.is_socket)
            require(cli("status")["locked"] and not cli("setup")["locked"])
            device = cli("save-device", payload=locator)["device_id"]
            rev = cli("select-device", "--revision", "0", payload=device.encode())["revision"]
            initial = check_scope(cli, device, rev)
            require(rev == 1 and initial["validation"]["empty"])
            final = initial
            if live:
                stage = "recheck"
                require(cached_locator(True, allow_unresolved=True, expected=locator) == locator)
                require(check_scope(cli, device, rev) == initial)
                stage = "connection"
                try:
                    require(cli("connect")["connected"] is True)
                    stage = "scan"
                    wait_scan(cli, rev)
                    state = cli("status")
                    require(state["revision"] == rev and state["paired"] and state["map"]
                            and state["mns"] and not state["gap"] and not state["paused"]
                            and not state["locked"] and not state["permission_required"]
                            and not state["pbap"] and not state["ancs"])
                    print("map=verified mns=verified inbox_scan=complete", flush=True)
                finally:
                    require(cli("pause")["connected"] is False)
                    final = check_scope(cli, device, rev)
                    print("closeout=paused_empty_queue", flush=True)
                stage = "inbox"
                require(not final["gap"] and not final["permission_required"])
                require(final["sequence"] >= state["sequence"])
        require(service.returncode == 0 and not path.exists())
        evidence = final["validation"]
        empty = evidence["empty"]
        require((empty and not evidence["observed"]) or (not empty and evidence["matched"]))
        # Validation mode never grants terminal access. Reopen only the paused
        # disposable database with an absent system bus and no pending work.
        stage = "offline_tui"
        require(not (root / "absent").exists())
        with running(env, binaries / "tuxtd") as offline:
            wait_for(offline, path.is_socket)
            require(check_scope(cli, device, rev)["sequence"] == final["sequence"])
            if browse:
                require(os.isatty(0) and os.isatty(1))
                subprocess.run([binaries / "tuxt-tui"], env=dict(env, TERM=os.environ["TERM"]),
                               stderr=subprocess.DEVNULL, check=True)
            else:
                with terminal(dict(env, TERM="xterm-256color"), binaries / "tuxt-tui") as expect:
                    expect(b"Paused")
                    expect(b"No cached messages" if empty else b"> ")
            require(check_scope(cli, device, rev)["sequence"] == final["sequence"])
        require(offline.returncode == 0 and not path.exists())
        print("offline_tui=empty" if empty else "offline_tui=populated", flush=True)


stage = "isolation"
try:
    require(restricted() and swap_disabled())
    if live:
        require(subprocess.run(["pgrep", "-u", str(os.getuid()), "-x", "tuxtd"],
                               capture_output=True, timeout=5).returncode == 1)
    stage = "identification"
    with tempfile.TemporaryDirectory(prefix="tuxt-prompt-", dir="/dev/shm") as tmp:
        locator = identify(Path(tmp))
    if live:
        before = bonds()
        require(before)
    stage = "disposable_setup"
    try:
        with tempfile.TemporaryDirectory(prefix="tuxt-check-", dir="/dev/shm") as tmp:
            check(Path(tmp), locator)
        require(not Path(tmp).exists())
        print("cleanup=complete", flush=True)
    finally:
        if live:
            require(bonds() == before)
            print("bonds=unchanged", flush=True)
except Exception:
    print(f"m5_receive={stage}_incomplete")
    sys.exit(1)
print("m5_receive=pass" if live else "m5_rehearsal=pass")
PY
)" "$1"
