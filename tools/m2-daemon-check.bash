#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Step 3. Test first startup without setup, keyring or radio access.
set -uo pipefail
umask 077
exec 2>/dev/null

fail_check() {
    printf '%s: CHECK REQUIRED\n' "$1"
    exit 1
}

cd /home/exobo/Work/tuxt-messenger || fail_check "Repository"
command -v python3 >/dev/null || fail_check "Python 3"
tools/m2-storage-check.bash >/dev/null || fail_check "Step 2 preconditions"
run=$XDG_RUNTIME_DIR/tuxt
data=${XDG_DATA_HOME:-$HOME/.local/share}/tuxt
socket=$run/tuxt.sock

check_empty_history() {
    local file
    for file in "$data/history.db"{,-journal,-wal,-shm}; do
        [[ ! -e $file && ! -L $file ]] || fail_check "History must be absent"
    done
}

check_empty_history
# Restrict this process tree to the local Tuxt socket for this check.
export DBUS_SESSION_BUS_ADDRESS=unix:path=/dev/null
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/dev/null

pid=
stop_test_daemon() {
    [[ -n $pid ]] || return 0
    kill -TERM "$pid" || return 1
    wait "$pid" || return 1
    pid=
}
trap 'stop_test_daemon' EXIT
trap 'exit 1' HUP INT TERM
target/debug/tuxtd </dev/null >/dev/null 2>&1 &
pid=$!

for ((try=0; try<100; try++)); do
    kill -0 "$pid" || fail_check "Daemon startup"
    [[ -S $socket && $(stat -c %a -- "$socket") == 600 ]] && break
    sleep 0.05
done
[[ -S $socket && -O $socket && ! -L $socket && $(stat -c %a -- "$socket") == 600 ]] ||
    fail_check "Private socket"
echo "Private socket: PASS"

timeout 10s target/debug/tuxt status --json | python3 -I -c '
import json, sys
status = json.load(sys.stdin)
if status.get("locked") is not True:
    sys.exit(1)
if any(status.get(profile) is not False for profile in ("map","mns","pbap","ancs")):
    sys.exit(1)
' || fail_check "CLI and locked status"
echo "CLI connection: PASS"
echo "History: LOCKED"
echo "Bluetooth profiles: INACTIVE"

stop_test_daemon || fail_check "Daemon shutdown"
trap - EXIT
[[ ! -e $socket && ! -L $socket ]] || fail_check "Socket cleanup"
echo "Daemon shutdown: PASS"
tools/m2-storage-check.bash >/dev/null || fail_check "Private directories and lock"
check_empty_history
echo "Private directories and lock: PASS"
echo "History database: ABSENT"
