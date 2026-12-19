#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Private operator check. Every live invocation requires separate authorization.
set +x
set -euo pipefail
umask 077
ulimit -c 0
cd /home/exobo/Work/tuxt-messenger
if (( UID == 0 || UID != EUID || $# != 1 )) || [[ ! -t 0 || ! -t 1 || ! -t 2 ]]; then
    echo "Use a private, unprivileged terminal. Nothing submitted."
    exit 1
fi
case "$1" in
    --check-only|--one-send) ;;
    *) echo "Specify --check-only or --one-send."; exit 1 ;;
esac
exec systemd-run --user --quiet --wait --collect --pipe \
    -p 'RestrictAddressFamilies=AF_UNIX AF_BLUETOOTH' -p LimitCORE=0 \
    --working-directory="$PWD" /usr/bin/python3 -I -B tools/m2_send_check.py "$1"
