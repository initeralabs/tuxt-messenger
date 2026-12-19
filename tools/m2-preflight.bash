#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# M2 step 1. Read-only local checks. Print aggregate results only.

cd /home/exobo/Work/tuxt-messenger 2>/dev/null || {
  echo "Repository: FAIL"
  exit 1
}

preflight_check() {
  local label="$1"
  shift
  if "$@" >/dev/null 2>&1; then
    printf '%s: PASS\n' "$label"
  else
    printf '%s: FAIL\n' "$label"
  fi
}

preflight_check "Repository" git rev-parse --is-inside-work-tree
preflight_check "Daemon binary" test -x target/debug/tuxtd
preflight_check "CLI binary" test -x target/debug/tuxt
preflight_check "Runtime directory" test -d "${XDG_RUNTIME_DIR:-}"
preflight_check "Bluetooth service" systemctl is-active --quiet bluetooth.service
preflight_check "Bluetooth utility" command -v bluetoothctl
preflight_check "Session bus" busctl --user list

if bluetoothctl show 2>/dev/null | grep -q 'Powered: yes'; then
  echo "Bluetooth powered: PASS"
else
  echo "Bluetooth powered: FAIL"
fi

if busctl --user list 2>/dev/null | grep -q '^org.freedesktop.secrets '; then
  echo "Secret Service: AVAILABLE"
else
  echo "Secret Service: NOT DETECTED"
fi

if pgrep -x tuxtd >/dev/null 2>&1; then
  echo "Tuxt daemon: RUNNING"
else
  echo "Tuxt daemon: STOPPED"
fi
