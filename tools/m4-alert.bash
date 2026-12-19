#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Synthetic transient desktop alert. Activation stays on a private test bus.
set -euo pipefail
ulimit -c 0
cd "$(dirname "$0")/.."
[[ $# == 1 && -z ${CI:-} ]] || exit 2
case $1 in
    --rehearse) mode=fixture ;;
    --click) mode=click ;;
    --locked) mode=locked ;;
    *) exit 2 ;;
esac
locked() {
    if command -v omarchy-hyprland-session-locked >/dev/null; then
        omarchy-hyprland-session-locked
        return
    fi
    [[ $(loginctl show-session auto -p LockedHint --value 2>/dev/null) == yes ]]
}
if [[ $mode == locked ]]; then
    if locked; then echo alert_lock=already_active; exit 2; fi
    echo alert_waiting_for_lock=yes
    for ((i=0;i<100;i++)); do
        if locked; then break; fi
        sleep 1
    done
    sleep 3
    locked || { echo alert_lock=unconfirmed; exit 1; }
fi
if TUXT_CHECK_ALERT="$mode" cargo test --locked -p tuxtd operator_desktop_alert -- --ignored 2>&1 | grep -E "^test result: ok[.] 1 passed" >/dev/null; then
    if [[ $mode == locked ]] && ! locked; then echo alert_lock=changed; exit 1; fi
    echo "alert_$mode=pass"
else
    echo "alert_$mode=incomplete"
    exit 1
fi
