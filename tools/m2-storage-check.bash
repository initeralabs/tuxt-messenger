#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# M2 step 2. Inspect metadata only. Never open history or query a keyring.

set -u
exec 2>/dev/null

stop_check() {
    printf '%s: CHECK REQUIRED\n' "$1"
    exit 1
}

cd /home/exobo/Work/tuxt-messenger || stop_check "Repository"
(( UID != 0 && UID == EUID )) || stop_check "Unprivileged session"
echo "Unprivileged session: PASS"

for binary in target/debug/tuxtd target/debug/tuxt; do
    [[ -f $binary && ! -L $binary && -x $binary ]] || stop_check "Executables"
    owner=$(stat -c %u -- "$binary") || stop_check "Executable owner"
    mode=$(stat -c %a -- "$binary") || stop_check "Executable permissions"
    (( (owner == UID || owner == 0) && (8#$mode & 06022) == 0 )) ||
        stop_check "Executable permissions"
done
echo "Executable permissions: PASS"

private_dir() {
    [[ -d $1 && ! -L $1 && -O $1 && -x $1 && -w $1 && $(stat -c %a -- "$1") == 700 ]]
}

private_file() {
    [[ -f $1 && ! -L $1 && -O $1 && $(stat -c '%a:%h' -- "$1") == 600:1 ]]
}

runtime=${XDG_RUNTIME_DIR:-}
[[ $runtime == /* ]] && private_dir "$runtime" || stop_check "Runtime directory"
echo "Runtime directory: PASS"
run=$runtime/tuxt
if [[ -e $run || -L $run ]]; then
    private_dir "$run" || stop_check "Tuxt runtime directory"
    [[ ! -e $run/tuxt.sock && ! -L $run/tuxt.sock ]] || stop_check "Existing socket"
    echo "Tuxt runtime directory: PASS"
else
    echo "Tuxt runtime directory: NOT CREATED"
fi

base=${XDG_DATA_HOME:-}
if [[ -z $base ]]; then
    [[ ${HOME:-} == /* ]] || stop_check "Home directory"
    base=$HOME/.local/share
fi
[[ $base == /* ]] || stop_check "Data location"
data=$base/tuxt
if [[ ! -e $data && ! -L $data ]]; then
    parent=$base
    while [[ ! -e $parent && ! -L $parent ]]; do
        parent=$(dirname -- "$parent") || stop_check "Data parent"
    done
    [[ -d $parent && -w $parent && -x $parent ]] || stop_check "Data parent"
    echo "Tuxt data directory: NOT CREATED"
    echo "History database: ABSENT"
    exit 0
fi

private_dir "$data" || stop_check "Tuxt data directory"
echo "Tuxt data directory: PASS"
db=$data/history.db
for file in "$data/writer.lock" "$db-journal" "$db-wal" "$db-shm"; do
    if [[ -e $file || -L $file ]]; then
        private_file "$file" || stop_check "Lock or sidecar permissions"
        [[ $file == "$data/writer.lock" || -f $db ]] || stop_check "Orphaned sidecar"
    fi
done
if [[ -e $db || -L $db ]]; then
    private_file "$db" && [[ -s $db ]] || stop_check "History database"
    echo "History database: PRESENT (metadata only)"
else
    echo "History database: ABSENT"
fi
