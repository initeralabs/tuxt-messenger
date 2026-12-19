#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Never repeat a submission. Each live use requires fresh operator authorization.
set +x
set -euo pipefail
umask 077
ulimit -c 0
export PATH=/usr/bin:/bin LC_ALL=C
cd /home/exobo/Work/tuxt-messenger
if (( UID == 0 || UID != EUID || $# != 1 )); then exit 2; fi
case "$1" in
    --rehearse) families=AF_UNIX ;;
    --one-send)
        [[ -t 0 && -t 1 && -t 2 ]] || { echo 'private_terminal=required'; exit 2; }
        families='AF_UNIX AF_BLUETOOTH' ;;
    *) exit 2 ;;
esac
bash tools/m3-daemon-check.bash --check-only
exec systemd-run --user --quiet --wait --collect --pipe \
    -p "RestrictAddressFamilies=$families" -p LimitCORE=0 -p MemorySwapMax=0 \
    -p NoNewPrivileges=yes -p UMask=0077 -p RuntimeMaxSec=900 \
    --working-directory="$PWD" /usr/bin/python3 -I -B tools/m3_send_check.py "$1"
