#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Separate opt-in observer. Never invoked by pairing, the daemon or CI.
set +x
set -euo pipefail
umask 077
ulimit -c 0
cd "$(dirname "$0")/.."
export PATH=/usr/bin:/bin
[[ $# == 1 ]] || exit 2
case "$1" in
    --rehearse) exec /usr/bin/python3 -I -B tests/m4_sdp.py ;;
    --live|--live-gtk) ;;
    *) exit 2 ;;
esac
[[ ! -v CI && $UID != 0 && $UID == "$EUID" ]] || exit 2
if [[ $1 == --live-gtk ]]; then
    target=$(GTK_A11Y=none GDK_BACKEND=wayland GSETTINGS_BACKEND=memory \
        DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent \
        /usr/bin/python3 -I -B - 2>/dev/null <<'PYTHON'
import sys
sys.path.insert(0, "tools")
from m4_unpair import prompt
target, = prompt(False, target_only=True, observe=True)
print(target)
PYTHON
    ) || exit 2
else
    [[ -t 0 && -t 1 ]] || exit 2
    read -r -s -p "Test iPhone Bluetooth address (private): " target
    printf '\n'
fi
[[ $target =~ ^([[:xdigit:]]{2}:){5}[[:xdigit:]]{2}$ ]] || exit 2
# System manager authorization is separate from the normal user runner.
# The observer runs as the operator, with no filesystem output or IP sockets.
printf '%s\n' "$target" | systemd-run --quiet --wait --collect --pipe \
    -p "User=$UID" -p CapabilityBoundingSet=CAP_NET_RAW -p AmbientCapabilities=CAP_NET_RAW \
    -p RestrictAddressFamilies=AF_BLUETOOTH -p NoNewPrivileges=yes -p LimitCORE=0 \
    -p ProtectSystem=strict -p ProtectHome=read-only -p PrivateTmp=yes \
    -p MemorySwapMax=0 -p MemoryMax=96M -p RuntimeMaxSec=195 -p UMask=0077 \
    /usr/bin/python3 -I -B "$PWD/tools/m4_sdp.py" --live 2>/dev/null
