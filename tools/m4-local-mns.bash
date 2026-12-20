#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# One local BlueZ profile lifetime. No phone operations.
set +x
set -euo pipefail
umask 077
ulimit -c 0
cd "$(dirname "$0")/.."
[[ $# == 1 && -z ${CI:-} && $UID != 0 && $UID == "$EUID" ]] || exit 2
case "$1" in
    --rehearse) exec cargo test --locked -p tuxt-bluetooth local_mns_visibility_and_cleanup ;;
    --live) ;;
    *) exit 2 ;;
esac
binary="$PWD/target/debug/examples/m4-local-mns"
[[ -f $binary && -x $binary && -O $binary && ! -L $binary ]] || exit 2
(( (8#$(stat -c %a "$binary") & 06022) == 0 )) || exit 2
exec /usr/bin/systemd-run --user --quiet --wait --collect --pipe \
    -p RestrictAddressFamilies=AF_UNIX -p LimitCORE=0 -p MemorySwapMax=0 \
    -p NoNewPrivileges=yes -p UMask=0077 -p RuntimeMaxSec=60 \
    "$binary" --live 2>/dev/null
