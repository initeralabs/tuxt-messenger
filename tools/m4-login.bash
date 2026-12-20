#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run as the operator. Only the locked disposable account runs the probe.
set -euo pipefail
[[ $UID != 0 && -z ${CI:-} && $# == 1 ]] || exit 2
cd "$(dirname "$0")/.."
name=tuxt-m4-check
entry=$(getent passwd "$name")
IFS=: read -r user _ uid gid description home shell <<< "$entry"
[[ $user == "$name" && $uid != "$UID" && $uid -ge 1000 && $home == /home/$name &&
    $description == 'Tuxt temporary M4 check' && $shell == /usr/bin/nologin &&
    $(id -G "$name") == "$gid" && ! -e /var/lib/systemd/linger/$name &&
    -d $home && ! -L $home && $(stat -c %u "$home") == "$uid" ]] || exit 2
cmp -s packaging/systemd/tuxtd.service /usr/lib/systemd/user/tuxtd.service
case $1 in
    --prepare)
        [[ ! -e /run/user/$uid ]] || exit 2
        sudo -H -u "$name" /usr/bin/python3 -I -B - "$1" < tools/m4_login.py ;;
    --first|--second|--disabled)
        if [[ -e /run/user/$uid ]]; then echo previous_session_still_active; exit 2; fi
        sudo -H -u "$name" /usr/bin/python3 -I -B - --preflight < tools/m4_login.py
        sudo systemd-run --quiet --pipe --wait --collect --uid="$name" -p PAMName=login \
            --working-directory="$home" --setenv="HOME=$home" --setenv="XDG_RUNTIME_DIR=/run/user/$uid" \
            --setenv="DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$uid/bus" \
            /usr/bin/python3 -I -B - "$1" < tools/m4_login.py ;;
    *) exit 2 ;;
esac
