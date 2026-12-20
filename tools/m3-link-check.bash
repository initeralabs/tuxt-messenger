#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# M3 steps 3 and 13. Only query the existing BlueZ cache. No service activation,
# device discovery, profile registration, phone I/O or persistent identifiers.
set +x
set -euo pipefail
exec 2>/dev/null
ulimit -c 0
if (( UID == 0 || UID != EUID || $# > 1 )) || [[ $# == 1 && $1 != --cycle ]]; then
    echo 'link_check=invalid_invocation'
    exit 2
fi
cd "$(dirname "$0")/.." || { echo 'repository=unavailable'; exit 2; }
python3 -I -B - "$@" <<'PY'
import json
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path("tools").resolve()))
from m3_private import wait_services

MAS = "00001132-0000-1000-8000-00805f9b34fb"
MNS = "00001133-0000-1000-8000-00805f9b34fb"


def value(props, key):
    return props.get(key, {}).get("data")


def advertised(props, uuid):
    items = value(props, "UUIDs")
    if items is None:
        return None
    if not isinstance(items, list):
        raise ValueError
    return any(item.lower() == uuid for item in items)


def snapshot():
    # Compare object paths in memory only. Never print identifiers or raw errors.
    response = subprocess.run([
        "busctl", "--system", "--auto-start=no", "--allow-interactive-authorization=no",
        "--timeout=5", "--json=short", "call", "org.bluez", "/",
        "org.freedesktop.DBus.ObjectManager", "GetManagedObjects",
    ], capture_output=True, check=True, timeout=7)
    reply = json.loads(response.stdout)
    if reply["type"] != "a{oa{sa{sv}}}":
        raise ValueError
    objects, = reply["data"]
    adapters = sorted(path for path, obj in objects.items() if "org.bluez.Adapter1" in obj)
    if not adapters:
        print("adapter=absent")
        sys.exit(1)
    adapter = "/org/bluez/hci0" if "/org/bluez/hci0" in adapters else adapters[0]
    radio = objects[adapter]["org.bluez.Adapter1"]
    candidates = []
    for path, obj in objects.items():
        device = obj.get("org.bluez.Device1", {})
        if (value(device, "Adapter") == adapter and value(device, "Paired") is True
                and advertised(device, MAS)):
            candidates.append((path, device))
    if len(candidates) != 1:
        print("cached_map_candidates=multiple" if candidates else "cached_map_candidates=none")
        sys.exit(1)
    path, device = candidates[0]
    address = value(device, "Address")
    if not re.fullmatch(r"(?:[0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2}", address):
        raise ValueError
    return (adapter, path, address), {
        "single_adapter": len(adapters) == 1,
        "other_connected": any(value(obj["org.bluez.Device1"], "Connected") is not False
                               for key, obj in objects.items()
                               if key != path and "org.bluez.Device1" in obj),
        "powered": value(radio, "Powered"),
        "discovering": value(radio, "Discovering"),
        "bonded": value(device, "Bonded"),
        "blocked": value(device, "Blocked"),
        "connected": value(device, "Connected"),
        "services_resolved": value(device, "ServicesResolved"),
        "local_mns_advertised": advertised(radio, MNS),
    }


REQUIRED = dict(single_adapter=True, powered=True, discovering=False, bonded=True,
                blocked=False, local_mns_advertised=False)


def eligible(state):
    return (all(state[k] is v for k, v in REQUIRED.items())
            and state["connected"] is True and type(state["services_resolved"]) is bool)


def readiness(identity, state):
    def sample():
        current, latest = snapshot()
        if not eligible(latest):
            raise ValueError
        return current, latest["services_resolved"]

    wait_services(identity, state["services_resolved"], sample)


def check():
    states = []
    for index in range(3):
        if index:
            time.sleep(5)
        identity, state = snapshot()
        if not index:
            initial = identity
        elif identity != initial:
            print("cached_object=changed")
            return 1
        states.append(state)
    print("same_cached_candidate=three_samples")
    for field in states[0]:
        values = [sample[field] for sample in states]
        if not all(type(v) is bool for v in values):
            label = "unknown"
        elif all(values):
            label = "yes"
        elif not any(values):
            label = "no"
        else:
            label = "changed"
        print(field + "=" + label)
    if not all(eligible(s) for s in states):
        print("link_readiness=unavailable")
        return 1
    readiness(initial, states[-1])
    return 0


def cycle():
    initial, state = snapshot()
    if not eligible(state):
        print("baseline=unavailable")
        return 1
    readiness(initial, state)
    print("baseline=ready", flush=True)
    for phase, expected in (("disconnect", {"connected": False}), ("reconnect", {"connected": True})):
        deadline = time.monotonic() + 180
        consecutive = 0
        while time.monotonic() < deadline:
            time.sleep(1)
            identity, state = snapshot()
            if initial != identity or any(state[k] is not v for k, v in REQUIRED.items()):
                print("cycle=identity_or_safety_check_failed")
                return 1
            if phase == "reconnect" and state["connected"] is True and not eligible(state):
                print("link_readiness=unavailable")
                return 1
            if all(state[k] is v for k, v in expected.items()):
                consecutive += 1
                if consecutive == 2:
                    print(phase + "=confirmed", flush=True)
                    break
            else:
                consecutive = 0
        else:
            print(phase + "=timeout")
            return 1
    readiness(initial, state)
    print("same_cached_candidate=yes\nbond_preserved=yes")
    return 0


try:
    sys.exit(cycle() if sys.argv[1:] == ["--cycle"] else check())
except Exception:
    print("link_check=incomplete")
    sys.exit(2)
PY
