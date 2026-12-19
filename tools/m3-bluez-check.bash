#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Read-only Step 29 preflight. No activation, privileged prompts or service changes.
set +x
set -euo pipefail
exec 2>/dev/null
ulimit -c 0
export PATH=/usr/bin:/bin LC_ALL=C
if (( UID == 0 || UID != EUID || $# != 0 )); then
    echo 'bluez_preflight=invalid_invocation'
    exit 2
fi
if ! timeout 5 systemctl --system --no-ask-password is-active --quiet bluetooth.service; then
    echo 'bluez_preflight=unavailable'
    exit 2
fi
read -r -a proc < "/proc/$$/stat"
if timeout 5 pkcheck --action-id org.freedesktop.systemd1.manage-units \
        --process "$$,${proc[21]},$UID" --detail unit bluetooth.service --detail verb restart >/dev/null; then
    echo 'bluez_restart=noninteractive_allowed'
elif [[ $? == [12] ]]; then
    echo 'bluez_restart=operator_required'
    exit 1
else
    echo 'bluez_restart=authorization_unknown'
    exit 2
fi
