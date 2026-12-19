#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Separate explicit authorizations required for each operator mode.
# --offline never exposes Bluetooth. --once connects once before opening GTK.
set +x
set -euo pipefail
[[ -z ${CI:-} ]] || exit 2
exec 2>/dev/null
ulimit -c 0
umask 077
export PATH=/usr/bin:/bin LC_ALL=C.UTF-8
fail() { echo "m4_compose=$1"; exit 2; }
((UID != 0 && UID == EUID && $# == 1)) || fail invalid_invocation
case $1 in
    --rehearse|--offline|--rehearse-delayed) families=AF_UNIX ;;
    --once|--delayed) families="AF_UNIX AF_BLUETOOTH" ;;
    *) fail invalid_invocation ;;
esac
if [[ $1 == *delayed && ! -t 0 ]]; then fail private_terminal_required; fi
cd "$(dirname "$0")/.." || fail checkout
for binary in target/debug/tuxt{,d,-gui}; do
    [[ -f $binary && -x $binary && -O $binary && ! -L $binary ]] || fail binary
    flags=$(stat -c %a "$binary")
    (( (8#$flags & 06022) == 0 )) || fail permissions
done
[[ $(stat -f -c %T /dev/shm) == tmpfs ]] || fail tmpfs
exec systemd-run --user --quiet --wait --collect --pipe --working-directory="$PWD" \
    -p "RestrictAddressFamilies=$families" -p LimitCORE=0 -p MemorySwapMax=0 \
    -p NoNewPrivileges=yes -p UMask=0077 -p RuntimeMaxSec=780 \
    /usr/bin/python3 -I -B tools/m4_compose.py "$1"
