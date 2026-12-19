#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# M2 step 4. First setup only. Keep the key and database after shutdown.
set -uo pipefail
umask 077
exec 2>/dev/null
ulimit -c 0 || exit 1

fail_check() {
    printf '%s: CHECK REQUIRED\n' "$1"
    exit 1
}

cd /home/exobo/Work/tuxt-messenger || fail_check "Repository"
command -v python3 >/dev/null && command -v timeout >/dev/null || fail_check "Prerequisites"
tools/m2-storage-check.bash >/dev/null || fail_check "Private storage preflight"
db=${XDG_DATA_HOME:-$HOME/.local/share}/tuxt/history.db
socket=$XDG_RUNTIME_DIR/tuxt/tuxt.sock
for file in "$db"{,-journal,-wal,-shm}; do
    [[ ! -e $file && ! -L $file ]] || fail_check "Existing storage (setup skipped)"
done

# Keep the desktop session bus available for Secret Service only.
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/dev/null
pid=
stop_own_daemon() {
    [[ -n $pid ]] || return 0
    local child=$pid
    pid=
    kill -TERM "$child" && wait "$child" && [[ ! -e $socket && ! -L $socket ]]
}
trap 'stop_own_daemon' EXIT
trap 'exit 1' HUP INT TERM

start_own_daemon() {
    [[ ! -e $socket && ! -L $socket ]] || fail_check "Existing socket"
    target/debug/tuxtd </dev/null >/dev/null 2>&1 &
    pid=$!
    for ((try=0; try<400; try++)); do
        kill -0 "$pid" || fail_check "Daemon startup"
        if [[ -S $socket && -O $socket && ! -L $socket && $(stat -c %a -- "$socket") == 600 ]]; then
            return 0
        fi
        sleep 0.05
    done
    fail_check "Daemon readiness"
}

check_status() {
    timeout 20s target/debug/tuxt status --json | python3 -I -c '
import json, sys
s = json.load(sys.stdin)
locked = sys.argv[1] == "locked"
if s.get("locked") is not locked:
    sys.exit(1)
if any(s.get(p) is not False for p in ("map", "mns", "pbap", "ancs")):
    sys.exit(1)
if not locked and (s.get("configured") is not False or s.get("sequence") != 0):
    sys.exit(1)
' "$1"
}

start_own_daemon
check_status locked || fail_check "Initial locked state"
echo "Initial locked state: PASS"
echo "Setup: requesting desktop keyring access"
timeout 110s target/debug/tuxt setup --json </dev/null >/dev/null ||
    fail_check "Setup (preserve any key and database)"
check_status unlocked || fail_check "New store status"
echo "Keyring and database setup: PASS"
stop_own_daemon || fail_check "First shutdown"

tools/m2-storage-check.bash >/dev/null || fail_check "Private storage permissions"
[[ -f $db && ! -L $db && -O $db && $(stat -c %a -- "$db") == 600 ]] ||
    fail_check "Database permissions"
python3 -I - "$db" <<'PY' || fail_check "Database header"
import sys
with open(sys.argv[1], "rb") as database:
    header = database.read(16)
sys.exit(len(header) != 16 or header == b"SQLite format 3\0")
PY
echo "Private database and non-plaintext header: PASS"

start_own_daemon
check_status unlocked || fail_check "Reopen with stored key"
echo "Reopen after daemon restart: PASS"
echo "Phone unconfigured and profiles inactive: PASS"
stop_own_daemon || fail_check "Final shutdown"
echo "Daemon shutdown: PASS"
