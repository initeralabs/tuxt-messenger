#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# One explicitly authorized removal. Never connects, scans or retries.
set +x
set -euo pipefail
umask 077
ulimit -c 0
[[ $# == 1 && -z ${CI:-} && $UID != 0 && $UID == "$EUID" ]] || exit 2
cd "$(dirname "$0")/.."
export PATH=/usr/bin:/bin LC_ALL=C.UTF-8
case "$1" in
    --rehearse) exec /usr/bin/python3 -I -B tools/m4_unpair.py "$1" ;;
    --check|--check-reset|--remove) ;;
    *) exit 2 ;;
esac
exec systemd-run --user --quiet --wait --collect --pipe --working-directory="$PWD" \
    -p RestrictAddressFamilies=AF_UNIX -p LimitCORE=0 -p MemorySwapMax=0 \
    -p NoNewPrivileges=yes -p UMask=0077 -p RuntimeMaxSec=300 \
    /usr/bin/python3 -I -B tools/m4_unpair.py "$1" 2>/dev/null
