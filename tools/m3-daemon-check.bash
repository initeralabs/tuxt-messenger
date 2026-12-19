#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# --check-only never launches a daemon. Obtain explicit approval for
# --disposable-offline (synthetic) or --cached-bond (one cached MAP bond).
# --rehearse uses a synthetic locator with Unix sockets only.
# Only the --live-* modes contact a phone. Confirm authorization
# for private Inbox retrieval and follow the Step 19 operator checklist.
set +x
set -euo pipefail
exec 2>/dev/null
ulimit -c 0
umask 077
export PATH=/usr/bin:/bin LC_ALL=C
if (( UID == 0 || UID != EUID || $# != 1 )); then
    echo 'daemon_check=invalid_invocation'
    exit 2
fi
case "$1" in
    --check-only|--disposable-offline|--cached-bond) families= ;;
    --rehearse|--rehearse-restart|--rehearse-recovery|--rehearse-switch|--rehearse-lock|--rehearse-physical) families=AF_UNIX ;;
    --live-inbox|--live-restart|--live-recovery|--live-switch|--live-lock|--live-physical|--live-sharing|--live-reboot|--live-suspend|--live-adapter|--live-bluez|--live-denial) families='AF_UNIX AF_BLUETOOTH' ;;
    *) echo 'daemon_check=invalid_invocation'; exit 2 ;;
esac
cd /home/exobo/Work/tuxt-messenger || exit 2
for binary in target/debug/tuxt target/debug/tuxtd; do
    if ! flags=$(stat -c %a "$binary") || [[ ! -f $binary || -L $binary || ! -O $binary || ! -x $binary ]] ||
        (( 8#$flags & 06022 )); then
        echo 'daemon_check=unsafe_or_missing_binary'
        exit 2
    fi
done
for tool in python3 dbus-daemon dbus-send gnome-keyring-daemon; do
    command -v "$tool" >/dev/null || { echo 'daemon_check=missing_dependency'; exit 2; }
done
if [[ $(stat -f -c %T /dev/shm) != tmpfs || ! -w /dev/shm ]]; then
    echo 'daemon_check=tmpfs_unavailable'
    exit 2
fi
if [[ $1 == --check-only ]]; then
    echo 'offline_prerequisites=pass'
    exit 0
fi

runner=()
if [[ -n $families ]]; then
    # Never fall back to an unrestricted process if systemd refuses the unit.
    runtime=540
    if [[ $1 == --live-reboot || $1 == --live-suspend || $1 == --live-adapter || $1 == --live-bluez ]]; then runtime=900; fi
    runner=(systemd-run --user --quiet --wait --collect --pipe
        -p "RestrictAddressFamilies=$families" -p LimitCORE=0
        -p MemorySwapMax=0 -p NoNewPrivileges=yes -p UMask=0077 -p "RuntimeMaxSec=$runtime"
        --working-directory="$PWD")
fi
exec "${runner[@]}" /usr/bin/python3 -I -B - "$1" <<'PY'
import json
import os
from pathlib import Path
import re
import secrets
import signal
import stat
import subprocess
import sys
import tempfile
import time
from uuid import UUID

sys.path.insert(0, str(Path("tests").resolve()))
from desktop import running, wait_for


sys.path.insert(0, str(Path("tools").resolve()))
from m3_private import (cached_locator, check_scope, disposable_bus, environment,
                        require, restricted, swap_disabled, wait_scan)


def receive_once(cli, locator, device, revision, baseline, automatic=False):
    if not automatic:
        require(cached_locator(True) == locator)
        require(check_scope(cli, device, revision) == baseline)
    # A lost connect response may still mean a running scan. Always request pause.
    try:
        if not automatic:
            require(cli("connect")["connected"] is True)
        wait_scan(cli, revision, automatic=automatic)
    finally:
        require(cli("pause")["connected"] is False)
    final = check_scope(cli, device, revision)
    require(final["gap"] is False and final["permission_required"] is False)
    require(final["sequence"] >= baseline["sequence"])
    return final


def observe_sharing(cli, locator, device, revision, baseline):
    # No recovery worker. Observe the existing session through its next poll,
    # never reconnect while the operator has sharing disabled.
    require(cached_locator(True) == locator)
    require(check_scope(cli, device, revision) == baseline)
    try:
        require(cli("connect")["connected"] is True)
        wait_scan(cli, revision)
        first = cli("status")
        require(first["map"] and first["mns"] and not first["gap"] and not first["polled"])
        require(first["sequence"] > baseline["sequence"])
        print("sharing_baseline=ready", flush=True)
        deadline = time.monotonic() + 110
        callback_lost = False
        while True:
            time.sleep(1)
            state = cli("status")
            require(state["revision"] == revision and state["configured"] is True)
            require(all(state[k] is False for k in ("locked", "paused", "pbap", "ancs")))
            if not state["mns"] and not callback_lost:
                callback_lost = True
                print("callback_loss=observed", flush=True)
            if state["permission_required"]:
                result = "permission_denied"
            elif not state["map"]:
                result = "transport_closed"
            elif state["polled"]:
                result = "poll_completed"
            elif time.monotonic() >= deadline:
                result = "poll_inconclusive"
            else:
                continue
            print("existing_session=" + result, flush=True)
            print("sync_gap=" + ("observed" if state["gap"] else "clear"), flush=True)
            break
    finally:
        require(cli("pause")["connected"] is False)
    check_scope(cli, device, revision)


def observe_denial(cli, locator, device, revision, baseline):
    require(cached_locator(True) == locator)
    require(check_scope(cli, device, revision) == baseline)
    try:
        try:
            require(cli("connect")["connected"] is True)
        except subprocess.CalledProcessError as exc:
            require(exc.returncode == 1 and not exc.stdout and json.loads(exc.stderr) == {"error": "offline"})
        deadline = time.monotonic() + 50
        while True:
            state = cli("status")
            require(state["revision"] == revision and state["configured"] is True)
            require(all(state[key] is False for key in ("locked", "pbap", "ancs")))
            require(all(type(state[key]) is bool for key in ("permission_required", "map", "gap")))
            if state["permission_required"]:
                stage = state.get("denial_stage")
                require(stage in ("blocked", "handshake", "navigation", "notifications", "listing"))
                print("denial_stage=" + stage, flush=True)
                break
            if not state["map"]:
                print("sharing_off=offline_without_explicit_denial", flush=True)
                break
            if not state["gap"] or time.monotonic() >= deadline:
                print("sharing_off=access_observed" if not state["gap"] else "sharing_off=inconclusive",
                      flush=True)
                break
            time.sleep(1)
    finally:
        require(cli("pause")["connected"] is False)
    final = check_scope(cli, device, revision)
    return final["sequence"] > baseline["sequence"]


def suspend_offset(*, initial):
    # Upper bound before suspend, lower bound afterwards. Scheduling delays
    # between the two clock reads cannot manufacture sleep.
    if initial:
        active = time.clock_gettime_ns(time.CLOCK_MONOTONIC)
        return time.clock_gettime_ns(time.CLOCK_BOOTTIME) - active
    boot = time.clock_gettime_ns(time.CLOCK_BOOTTIME)
    return boot - time.clock_gettime_ns(time.CLOCK_MONOTONIC)


def cycle_power(cli, locator, revision):
    candidate, adapter, powered, connected = cached_locator(power_check=True)
    require(candidate == locator and powered and connected)
    command = ["/usr/bin/busctl", "--system", "--auto-start=no",
               "--allow-interactive-authorization=no", "--timeout=5", "set-property",
               "org.bluez", adapter, "org.bluez.Adapter1", "Powered", "b"]
    # The independent timer can restore power even if this process dies.
    start = time.monotonic()
    unit = "tuxt-restore-" + secrets.token_hex(12)
    subprocess.run(["systemd-run", "--user", "--quiet", "--collect", "--unit=" + unit, "--on-active=20s",
                    "--timer-property=AccuracySec=1s", "-p", "StandardOutput=null",
                    "-p", "StandardError=null", "-p", "RestrictAddressFamilies=AF_UNIX",
                    *command, "true"], check=True, capture_output=True, timeout=5)
    try:
        print("power_restore=scheduled", flush=True)
        require(cached_locator(power_check=True) == (locator, adapter, True, True))
        require(time.monotonic() - start < 10)
    except BaseException:
        # Before any off request, avoid overriding an independent power change.
        subprocess.run(["systemctl", "--user", "stop", unit + ".timer"],
                       check=True, capture_output=True, timeout=5)
        raise
    off = gap = restored = False
    try:
        subprocess.run([*command, "false"], check=True, capture_output=True, timeout=7)
        while time.monotonic() - start < 32:
            time.sleep(1)
            candidate, current, powered, connected = cached_locator(power_check=True)
            require(candidate == locator and current == adapter)
            if not powered and not connected and not off:
                off = True
                print("adapter_off=confirmed", flush=True)
            if off and powered:
                restored = True
                print("adapter_on=confirmed", flush=True)
                return gap
            if off and not gap:
                state = cli("status")
                require(state["revision"] == revision and state["configured"] is True)
                require(all(state[k] is False for k in
                            ("locked", "paused", "permission_required", "pbap", "ancs")))
                if state["gap"] is True:
                    gap = True
                    print("sync_gap=observed", flush=True)
        raise TimeoutError
    finally:
        if not restored:
            subprocess.run([*command, "true"], check=True, capture_output=True, timeout=7)
            print("power_restore=requested", flush=True)


def bluez_owner():
    # Ask the bus for its unique owner. Never activate BlueZ or print a name.
    reply = subprocess.run(["busctl", "--system", "--auto-start=no", "--timeout=5",
                            "--json=short", "call", "org.freedesktop.DBus",
                            "/org/freedesktop/DBus", "org.freedesktop.DBus",
                            "GetNameOwner", "s", "org.bluez"], capture_output=True, timeout=7)
    if reply.returncode:
        return None
    data = json.loads(reply.stdout)
    require(data["type"] == "s")
    owner, = data["data"]
    require(re.fullmatch(r":[0-9]+[.][0-9]+", owner))
    return owner


def restart_bluez(locator):
    old = bluez_owner()
    require(old is not None)
    candidate, adapter, powered, connected = cached_locator(power_check=True)
    require(candidate == locator and powered and connected)
    result = subprocess.run(["systemctl", "--system", "--no-ask-password", "try-restart",
                             "bluetooth.service"], capture_output=True, timeout=45)
    if result.returncode:
        denied = any(msg in result.stderr.lower() for msg in
                     (b"access denied", b"authentication required", b"permission denied"))
        if denied and bluez_owner() == old:
            print("bluez_restart=operator_required", flush=True)
        else:
            raise RuntimeError
    deadline = time.monotonic() + (180 if result.returncode else 30)
    while time.monotonic() < deadline:
        time.sleep(1)
        owner = bluez_owner()
        if owner is not None and owner != old:
            print("bluez_owner=changed", flush=True)
            # Allow BlueZ to repopulate its adapter and bond cache. Never
            # substitute another candidate or request a second connection.
            for _ in range(15):
                time.sleep(1)
                try:
                    current, radio, powered, _ = cached_locator(power_check=True)
                except (KeyError, ValueError, subprocess.CalledProcessError):
                    continue
                require(current == locator and radio == adapter)
                if powered:
                    require(bluez_owner() == owner)
                    return
            raise RuntimeError
    print("monitor_stop=bluez_unchanged", flush=True)
    raise TimeoutError


def physical_cycle(cli, locator, device, revision, baseline, *, reboot=False, suspend=False,
                   adapter_test=False, bluez=False):
    require(cached_locator(True, allow_unresolved=True) == locator)
    require(check_scope(cli, device, revision) == baseline)
    try:
        require(cli("connect")["connected"] is True)
        wait_scan(cli, revision)
        first = cli("status")
        require(first["sequence"] > baseline["sequence"] and first["revision"] == revision)
        require(all(first[k] is True for k in ("map", "mns", "paired", "configured")))
        require(all(first[k] is False for k in ("locked", "paused", "permission_required", "gap", "pbap", "ancs")))
        original = identity(first, False, True)
        generation = first["generation"]
        if suspend:
            offset = suspend_offset(initial=True)
        print("physical_baseline=ready", flush=True)
        down = 0
        lost = gap = restored = False
        last_services = None
        probe_seen = stream_seen = False
        deadline = time.monotonic() + 150
        if bluez:
            restart_bluez(locator)
            lost = True
            deadline = time.monotonic() + 420
        if adapter_test:
            gap = cycle_power(cli, locator, revision)
            lost = True
            deadline = time.monotonic() + 420
        while time.monotonic() < deadline:
            time.sleep(0.5 if suspend else 1)
            if suspend and not lost and suspend_offset(initial=False) - offset >= 5_000_000_000:
                lost = True
                deadline = time.monotonic() + 420
                print("host_resume=confirmed", flush=True)
            try:
                candidate, connected, resolved = cached_locator(monitor=True)
                require(candidate == locator)
            except Exception:
                print("monitor_stop=bond_or_cache", flush=True)
                raise
            try:
                state = cli("status")
                require(state["revision"] == revision and state["configured"] is True)
            except Exception:
                print("monitor_stop=status_or_scope", flush=True)
                raise
            if lost and not stream_seen and state.get("waiting_on_stream") is True:
                print("secure_stream_grace=observed", flush=True)
                stream_seen = True
            if lost and not probe_seen and state.get("unresolved_probe") is True:
                print("direct_map_lookup=attempted", flush=True)
                probe_seen = True
            for key in ("permission_required", "paused", "locked", "pbap", "ancs"):
                if type(state.get(key)) is not bool:
                    print("monitor_stop=status_or_scope", flush=True)
                    raise RuntimeError
                if state[key]:
                    if key == "permission_required":
                        stage = state.get("denial_stage")
                        if stage in ("blocked", "handshake", "navigation", "notifications", "listing"):
                            print("denial_stage=" + stage, flush=True)
                        print("services_at_stop=" + ("resolved" if resolved else "unresolved"), flush=True)
                    print("monitor_stop=" + key, flush=True)
                    raise RuntimeError
            down = 0 if connected else down + 1
            if suspend and not lost:
                continue
            if (bluez or adapter_test or suspend or down) and state["gap"] is True and not gap:
                gap = True
                print("sync_gap=observed", flush=True)
            if not suspend and not lost and down >= 2:
                lost = True
                deadline = time.monotonic() + (420 if reboot else 210)
                print("physical_disconnect=confirmed", flush=True)
            if lost and connected:
                if not restored:
                    restored = True
                    print("resume_link=connected" if suspend else
                          "bluez_link=connected" if bluez else "physical_reconnect=confirmed", flush=True)
                if resolved != last_services:
                    print("bluez_services=" + ("resolved" if resolved else "unresolved"), flush=True)
                    last_services = resolved
                # A fresh MAP session and matched rescan establish profile recovery.
                # The discovery cache alone can neither prove nor disprove it.
                if (gap and type(state["generation"]) is int and state["generation"] > generation
                        and state["map"] is True and state["mns"] is True
                        and state["gap"] is False and state["paired"] is True
                        and state["validation"]["matched"] is True):
                    require(identity(state, False, True) == original)
                    print("services_at_rescan=" + ("resolved" if resolved else "unresolved"), flush=True)
                    break
        else:
            print("monitor_stop=timeout", flush=True)
            raise TimeoutError
    finally:
        require(cli("pause")["connected"] is False)
    final = check_scope(cli, device, revision)
    require(final["gap"] is False and final["permission_required"] is False)
    require(identity(final, False, True) == original)
    print("automatic_profiles=restored", flush=True)
    print("physical_rescan=stable", flush=True)


def poll_before_interruption(cli, locator, device, revision, baseline):
    require(cached_locator(True) == locator)
    require(check_scope(cli, device, revision) == baseline)
    try:
        require(cli("connect")["connected"] is True)
        wait_scan(cli, revision)
        first = cli("status")
        require(first["polled"] is False and first["sequence"] > baseline["sequence"])
        original = identity(first, False, True)
        print("initial_sync=pass", flush=True)
        wait_scan(cli, revision, scheduled=True)
        repeated = cli("status")
        require(repeated["map"] is True and repeated["mns"] is True and repeated["gap"] is False)
        require(identity(repeated, False, True) == original)
        print("scheduled_poll=pass", flush=True)
        return original
    except BaseException:
        cli("pause")
        raise


def identity(state, empty, observed):
    proof = state["validation"]
    require(proof["empty"] is empty and proof["observed"] is observed)
    require(proof["matched"] is (observed and not empty))
    require(re.fullmatch("[0-9a-f]{64}", proof["identity"]))
    return state["revision"], state["sequence"], proof["identity"]


def switch_offline(cli, locator, device, revision, baseline, live):
    if live:
        require(cached_locator(True) == locator)
        require(check_scope(cli, device, revision) == baseline)
    try:
        if live:
            require(cli("connect")["connected"] is True)
            wait_scan(cli, revision)
        current = cli("status")
        original = identity(current, not live, live)
        require(original[0] == revision and (not live or original[1] > baseline["sequence"]))
        synthetic = secrets.token_bytes(6).hex(":").encode()
        require(synthetic.lower() != locator.lower())
        saved = cli("save-device", payload=synthetic)
        other = saved["device_id"]
        require(str(UUID(other)) == other and other != device and saved["revision"] == revision)
        if live:
            require(cli("status")["map"] is True)
        for target, inactive in ((other, device), (device, other)):
            result = cli("select-device", "--revision", str(revision), payload=target.encode())
            require(result["device_id"] == target and result["revision"] == revision + 1)
            cli("outbox", "--revision", str(revision), denied="expired")
            revision += 1
            state = check_scope(cli, target, revision, other=inactive)
            proof = identity(state, target == other or not live, False)
            require(proof[1] == original[1])
            if target == other:
                require(proof[2] == identity(baseline, True, False)[2])
                if live:
                    time.sleep(2)
                    require(cached_locator(True) == locator)
            else:
                require(proof[2] == original[2])
    finally:
        if live:
            require(cli("pause")["connected"] is False)


def lose_keyring(cli, ring, locator, device, revision, baseline, live):
    if live:
        require(cached_locator(True) == locator)
        require(check_scope(cli, device, revision) == baseline)
        require(cli("connect")["connected"] is True)
        wait_scan(cli, revision)
        synced = cli("status")
        require(identity(synced, False, True)[1] > baseline["sequence"])
        require(synced["map"] is True and synced["mns"] is True and synced["gap"] is False)
    # Terminate only the Secret Service child created inside this temporary root.
    require(ring.poll() is None)
    ring.terminate()
    ring.wait(timeout=5)
    for _ in range(2):
        locked = cli("status")
        require(locked["locked"] is True and "validation" not in locked and "sequence" not in locked)
        cli("outbox", "--revision", str(revision), denied="locked")
        cli("devices", denied="locked")
    if live:
        # The locked status deliberately masks readiness. Verify actual MNS
        # teardown via BlueZ while the daemon is still running.
        time.sleep(18)
        require(cached_locator(True) == locator)
        require(cli("status")["locked"] is True)


def validate(root, locator, live, rehearse, restart, recovery, switch, lock):
    env = environment(root)
    binaries = Path("target/debug").resolve()
    socket = root / "tuxt/tuxt.sock"
    db = root / "tuxt/history.db"

    def cli(command, *args, payload=b"", denied=None):
        require(command in {"status", "setup", "devices", "save-device", "select-device", "outbox"}
                or (live and command in {"connect", "pause"}))
        reply = subprocess.run([binaries / "tuxt", command, *args], input=payload,
                               capture_output=True, timeout={"connect": 100, "pause": 175}.get(command, 15),
                               env=env, check=denied is None)
        if denied is not None:
            require(command in ("outbox", "devices") and reply.returncode == 1 and not reply.stdout)
            require(json.loads(reply.stderr) == {"error": denied})
            return
        return json.loads(reply.stdout)

    with disposable_bus(root, env) as ring:
        require(not db.exists() and not socket.exists())
        daemon_env = env.copy()
        flags = []
        advanced = False
        if live:
            daemon_env["DBUS_SYSTEM_BUS_ADDRESS"] = "unix:path=/run/dbus/system_bus_socket"
        if live or rehearse:
            flags = ["--validation-physical" if physical else "--validation-receive-only"]
        for start in range(2 if restart or not flags else 1):
            automatic = recovery and live and start == 1
            if restart and start:
                flags = ["--validation-recover-once" if automatic else "--validation-reopen"]
            if automatic:
                require(cached_locator(True) == locator)
            with running(daemon_env, binaries / "tuxtd", *flags,
                         secret=locator if automatic else None) as service:
                def bound():
                    try:
                        return socket.is_socket() and (not (recovery and start)
                                or socket.stat().st_ctime_ns != stale)
                    except FileNotFoundError:
                        return False
                wait_for(service, bound)
                require(stat.S_IMODE(socket.stat().st_mode) == 0o600)
                if start == 0:
                    require(cli("status")["locked"] is True)
                    require(cli("setup")["locked"] is False)
                    require(cli("devices") == dict(revision=0, devices=[]))
                    device = cli("save-device", payload=locator)["device_id"]
                    require(str(UUID(device)) == device)
                    require(cli("devices") == dict(revision=0, devices=[
                        dict(device_id=device, selected=False)]))
                    selected = cli("select-device", "--revision", "0", payload=device.encode())
                    require(selected["device_id"] == device)
                    revision = selected["revision"]
                    require(type(revision) is int and revision > 0)
                    baseline = check_scope(cli, device, revision)
                    if restart:
                        original = identity(baseline, True, False)
                    if rehearse:
                        require(check_scope(cli, device, revision) == baseline)
                    if live:
                        require(stat.S_IMODE(db.lstat().st_mode) == 0o600)
                    if denial:
                        advanced = observe_denial(cli, locator, device, revision, baseline)
                    elif sharing:
                        observe_sharing(cli, locator, device, revision, baseline)
                        advanced = True
                    elif physical and live:
                        physical_cycle(cli, locator, device, revision, baseline,
                                       reboot=sys.argv[1] == "--live-reboot",
                                       suspend=sys.argv[1] == "--live-suspend",
                                       adapter_test=sys.argv[1] == "--live-adapter",
                                       bluez=sys.argv[1] == "--live-bluez")
                        advanced = True
                    elif lock:
                        lose_keyring(cli, ring, locator, device, revision, baseline, live)
                        advanced = live
                    elif switch:
                        switch_offline(cli, locator, device, revision, baseline, live)
                        advanced = live
                    elif live:
                        if recovery:
                            original = poll_before_interruption(cli, locator, device, revision, baseline)
                            advanced = True
                        else:
                            final = receive_once(cli, locator, device, revision, baseline)
                            advanced = final["sequence"] > baseline["sequence"]
                            if restart:
                                require(advanced)
                                original = identity(final, False, True)
                    if recovery:
                        # Only our private child. Leave its socket and store for crash recovery.
                        stale = socket.stat().st_ctime_ns
                        require(service.poll() is None)
                        service.kill()
                        require(service.wait(timeout=10) == -signal.SIGKILL)
                elif automatic:
                    reopened = check_scope(cli, device, revision, paused=False)
                    require(identity(reopened, False, False) == original)
                    print("unpaused_reopen=pass", flush=True)
                    final = receive_once(cli, locator, device, revision, reopened, automatic=True)
                    require(identity(final, False, True) == original)
                elif restart:
                    reopened = check_scope(cli, device, revision)
                    require(identity(reopened, not live, False) == original)
                    print("paused_reopen=pass", flush=True)
                    if live:
                        final = receive_once(cli, locator, device, revision, reopened)
                        require(identity(final, False, True) == original)
                else:
                    time.sleep(4)  # Span a recovery tick while paused.
                    require(check_scope(cli, device, revision) == baseline)
            if recovery and start == 0:
                require(service.returncode == -signal.SIGKILL and socket.is_socket())
                print("private_daemon_interruption=pass", flush=True)
            else:
                require(service.returncode == 0 and not socket.exists())
            info = db.lstat()
            require(stat.S_ISREG(info.st_mode) and stat.S_IMODE(info.st_mode) == 0o600)
            with db.open("rb") as store:
                header = store.read(16)
            require(len(header) == 16 and not header.startswith(b"SQLite format 3"))
            if live and restart and start == 0:
                time.sleep(2)
                require(cached_locator(True) == locator)
                print("first_scan_and_teardown=pass", flush=True)

    return advanced


def interrupt(*_):
    raise InterruptedError


try:
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, interrupt)
    live = sys.argv[1].startswith("--live-")
    sharing = sys.argv[1] == "--live-sharing"
    denial = sys.argv[1] == "--live-denial"
    physical = sys.argv[1] in ("--live-physical", "--rehearse-physical", "--live-reboot", "--live-suspend", "--live-adapter", "--live-bluez")
    lock = sys.argv[1] in ("--live-lock", "--rehearse-lock")
    rehearse = sys.argv[1].startswith("--rehearse")
    switch = sys.argv[1] in ("--live-switch", "--rehearse-switch")
    recovery = sys.argv[1] in ("--live-recovery", "--rehearse-recovery")
    restart = recovery or sys.argv[1] in ("--live-restart", "--rehearse-restart")
    if live or rehearse:
        require(swap_disabled() and restricted())
        require(subprocess.run(["pgrep", "-u", str(os.getuid()), "-x", "tuxtd"],
                               capture_output=True, timeout=5).returncode == 1)
    cached = live or sys.argv[1] == "--cached-bond"
    if live and physical:
        locator = cached_locator(True, allow_unresolved=True, admission=True)
    else:
        locator = cached_locator(live) if cached else secrets.token_bytes(6).hex(":").encode()
    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="tuxt-check-") as directory:
        advanced = validate(Path(directory), locator, live, rehearse, restart, recovery, switch, lock)
    if live:
        time.sleep(2)
        require(cached_locator(True, allow_unresolved=physical) == locator)
except (Exception, KeyboardInterrupt):
    print("live_check=incomplete" if sys.argv[1].startswith("--live-") else "offline_daemon=incomplete")
    sys.exit(1)
if switch:
    print("switch_isolation=pass\nstale_revisions=denied\npaused_return=pass")
if cached:
    print("cached_bond_selected=pass")
if live:
    if recovery:
        print("automatic_recovery=pass")
    if restart:
        print("repeated_identities=pass\nsequence_unchanged=pass")
    if not sharing and not denial:
        print("map_mns=pass\nscan_gap=clear")
    print("locked_teardown=pass" if lock else "paused_teardown=pass")
    print("sequence_advanced=" + ("yes" if advanced else "no"))
elif rehearse:
    print("offline_rehearsal=pass")
else:
    print("offline_daemon=pass")
    print("paused_restart=pass")
print("two_clients=agree")
if lock:
    print("key_loss=locked\noutbox_before_lock=empty\nlocked_access=denied")
else:
    print("outbox=empty")
print("temporary_cleanup=pass")
PY
