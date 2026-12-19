#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Step 5. Read only the BlueZ object cache. Never print raw bus output.
set -uo pipefail
exec 2>/dev/null
ulimit -c 0 || exit 1
ulimit -c 0
if ! command -v python3 >/dev/null || ! command -v busctl >/dev/null; then
    echo "Python 3 and busctl: CHECK REQUIRED"
    exit 1
fi

python3 -I - <<'PY'
import json
import subprocess
import sys


def check():
    result = subprocess.run([
        "busctl", "--system", "--auto-start=no",
        "--allow-interactive-authorization=no", "--timeout=8",
        "--json=short", "call", "org.bluez", "/",
        "org.freedesktop.DBus.ObjectManager", "GetManagedObjects",
    ], capture_output=True, timeout=10, check=True)
    reply = json.loads(result.stdout)
    if reply["type"] != "a{oa{sa{sv}}}":
        raise ValueError
    objects, = reply["data"]
    adapters = sorted(path for path, interfaces in objects.items()
                      if "org.bluez.Adapter1" in interfaces)
    print("BlueZ cache: PASS")
    if not adapters:
        print("Bluetooth adapter: NOT DETECTED")
        return 1

    # Match bluer's default_adapter selection.
    adapter = "/org/bluez/hci0" if "/org/bluez/hci0" in adapters else adapters[0]
    powered = objects[adapter]["org.bluez.Adapter1"]["Powered"]["data"]
    print("Default adapter powered:", "YES" if powered else "NO")
    paired = []
    for interfaces in objects.values():
        device = interfaces.get("org.bluez.Device1")
        if device and device["Adapter"]["data"] == adapter and device["Paired"]["data"] is True:
            paired.append(device)
    print("Paired devices:", "PRESENT" if paired else "NONE")

    # Message Access Server service class. Cached UUIDs can be missing or stale.
    mas = "00001132-0000-1000-8000-00805f9b34fb"
    candidates = [device for device in paired
                  if any(uuid.lower() == mas for uuid in device.get("UUIDs", {}).get("data", []))]
    if not candidates:
        print("Cached MAP server: NOT DETECTED")
    elif len(candidates) > 1:
        print("Cached MAP server: MULTIPLE CANDIDATES")
    else:
        print("Cached MAP server: ONE CANDIDATE")
        device = candidates[0]
        for label, prop in [("Candidate blocked", "Blocked"), ("Candidate connected", "Connected")]:
            state = device.get(prop, {}).get("data")
            print(label + ":", {True: "YES", False: "NO"}.get(state, "UNKNOWN"))
    return 0


try:
    sys.exit(check())
except Exception:
    print("BlueZ cache query or format: CHECK REQUIRED")
    sys.exit(1)
PY
