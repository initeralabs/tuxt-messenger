# SPDX-License-Identifier: MPL-2.0
"""Common checks for isolated M3 operator workflows. No submission code."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import errno
import json
import os
from pathlib import Path
import re
import secrets
import socket as net
import subprocess
import time


def require(ok):
    if not ok:
        raise RuntimeError


def access_denial(status):
    """Return only fixed receive-side categories, including for older daemons."""
    flag = status.get("permission_required")
    require(type(flag) is bool)
    if not flag:
        return None
    stage = status.get("denial_stage")
    for label in ("blocked", "handshake", "navigation", "notifications", "listing"):
        if stage == label:
            return label
    return "unknown"


def swap_disabled():
    # Check the effective unit setting before reading any device properties.
    cgroup, = (line[3:] for line in Path("/proc/self/cgroup").read_text().splitlines()
               if line.startswith("0::"))
    require(cgroup.startswith("/") and ".." not in Path(cgroup).parts)
    limit = Path("/sys/fs/cgroup") / cgroup.lstrip("/") / "memory.swap.max"
    return limit.read_text().strip() == "0"


def restricted():
    for family in (net.AF_INET, net.AF_INET6):
        try:
            with net.socket(family, net.SOCK_STREAM):
                return False
        except OSError as exc:
            require(exc.errno in (errno.EPERM, errno.EACCES, errno.EAFNOSUPPORT))
    return True


def cached_locator(live=False, *, monitor=False, allow_unresolved=False, power_check=False, admission=False, expected=None):
    require(expected is None or live)
    if not live:
        return _snapshot(monitor=monitor, power_check=power_check)
    try:
        identity, resolved = _snapshot(live=True, expected=expected)
        if admission or not allow_unresolved:
            wait_services(identity, resolved, lambda: _snapshot(live=True, expected=expected))
        return identity[-1]
    except Exception:
        print("link_readiness=unavailable", flush=True)
        raise


def wait_services(identity, resolved, sample):
    """Only read cached properties. A fallback still needs live profile proof."""
    require(type(resolved) is bool)
    if not resolved:
        deadline = time.monotonic() + 30
        print("baseline_services=unresolved", flush=True)
        while not resolved:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                break
            time.sleep(min(1, remaining))
            current, resolved = sample()
            require(current == identity and type(resolved) is bool)
        print("discovery_grace=" + ("resolved" if resolved else "expired"), flush=True)
    print("link_readiness=" + ("resolved" if resolved else "direct_verification_required"), flush=True)


def cached_objects():
    # Never discover devices, activate BlueZ or reveal raw properties.
    reply = subprocess.run([
        "busctl", "--system", "--auto-start=no", "--allow-interactive-authorization=no",
        "--timeout=5", "--json=short", "call", "org.bluez", "/",
        "org.freedesktop.DBus.ObjectManager", "GetManagedObjects",
    ], capture_output=True, check=True, timeout=7, env={"PATH": "/usr/bin:/bin"})
    data = json.loads(reply.stdout)
    require(data["type"] == "a{oa{sa{sv}}}")
    objects, = data["data"]
    return objects


def _snapshot(live=False, *, monitor=False, power_check=False, expected=None):
    # Same default adapter and unique paired MAP candidate as the earlier probes.
    objects = cached_objects()
    adapters = sorted(k for k, obj in objects.items() if "org.bluez.Adapter1" in obj)
    require(len(adapters) == 1)
    adapter, = adapters
    candidates = []
    for path, obj in objects.items():
        dev = obj.get("org.bluez.Device1")
        if dev and dev["Adapter"]["data"] == adapter and dev["Paired"]["data"] is True:
            if any(u.lower() == "00001132-0000-1000-8000-00805f9b34fb"
                   for u in dev.get("UUIDs", {}).get("data", [])):
                candidates.append((path, dev))
    if expected is not None:
        require(live and re.fullmatch(rb"(?:[0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2}", expected))
        candidates = [(path, dev) for path, dev in candidates
                      if dev["Address"]["data"].upper().encode() == expected.upper()]
    (path, phone), = candidates
    require(phone["Bonded"]["data"] is True and phone["Blocked"]["data"] is False)
    if live:
        radio = objects[adapter]["org.bluez.Adapter1"]
        require(radio["Powered"]["data"] is True and radio["Discovering"]["data"] is False)
        require(phone["Connected"]["data"] is True)
        resolved = phone["ServicesResolved"]["data"]
        require(type(resolved) is bool)
        advertised = radio["UUIDs"]["data"]
        require(isinstance(advertised, list))
        require(all(u.lower() != "00001133-0000-1000-8000-00805f9b34fb" for u in advertised))
    address = phone["Address"]["data"]
    require(re.fullmatch(r"(?:[0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2}", address))
    if live:
        return (adapter, path, address.encode()), resolved
    if power_check:
        radio = objects[adapter]["org.bluez.Adapter1"]
        require(re.fullmatch(r"/org/bluez/hci[0-9]+", adapter))
        require(radio["Discovering"]["data"] is False)
        for obj in objects.values():
            other = obj.get("org.bluez.Device1")
            if other is not None and other is not phone:
                require(other["Connected"]["data"] is False)
        require(type(radio["Powered"]["data"]) is bool)
        require(type(phone["Connected"]["data"]) is bool)
        return address.encode(), adapter, radio["Powered"]["data"], phone["Connected"]["data"]
    if monitor:
        require(objects[adapter]["org.bluez.Adapter1"]["Powered"]["data"] is True)
        connected = phone["Connected"]["data"]
        resolved = phone["ServicesResolved"]["data"]
        require(type(connected) is bool and type(resolved) is bool)
        return address.encode(), connected, resolved
    return address.encode()


def environment(root):
    return {
        "HOME": str(root), "PATH": "/usr/bin:/bin", "TMPDIR": str(root),
        "XDG_RUNTIME_DIR": str(root), "XDG_DATA_HOME": str(root),
        "XDG_CONFIG_HOME": str(root), "XDG_CACHE_HOME": str(root),
        "GNOME_KEYRING_CONTROL": str(root / "keyring"),
        "DBUS_SESSION_BUS_ADDRESS": f"unix:path={root}/session",
        "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={root}/absent",
    }


def check_scope(cli, device, revision, paused=True, other=None):
    with ThreadPoolExecutor(max_workers=2) as clients:
        first, second = clients.map(cli, ("status", "status"))
    require(first == second and first["revision"] == revision)
    require(first["paused"] is paused and first["configured"] is True)
    require(all(first[k] is False for k in ("locked", "map", "mns", "pbap", "ancs")))
    registry = cli("devices")
    require(registry["revision"] == revision)
    expected = {device: True}
    if other is not None:
        expected[other] = False
    require(len(registry["devices"]) == len(expected))
    require(all(row["selected"] is expected[row["device_id"]] for row in registry["devices"]))
    require(len({row["device_id"] for row in registry["devices"]}) == len(expected))
    page = cli("outbox", "--revision", str(revision))
    # A fresh scope must have zero items. Never advance past a partial page.
    require(page["rows"] == [] and page["truncated"] is False)
    require(page["revision"] == revision and page["sequence"] == first["sequence"])
    return first


def wait_scan(cli, revision, *, scheduled=False, automatic=False):
    deadline = time.monotonic() + (150 if automatic else 110 if scheduled else 50)
    while True:
        state = cli("status")
        require(state["revision"] == revision and state["configured"] is True)
        require(all(state[k] is False for k in
                    ("locked", "paused", "permission_required", "pbap", "ancs")))
        require(time.monotonic() < deadline)
        if not automatic:
            require(state["map"] is True and state["paired"] is True)
        if (state["map"] is True and state["paired"] is True
                and state["gap"] is False and state["mns"] is True
                and (not scheduled or state["polled"] is True)):
            # Allow the storage consumer to finish pending observations.
            time.sleep(1)
            return
        time.sleep(2 if scheduled else 1)


@contextmanager
def disposable_bus(root, env):
    from desktop import running, wait_for

    bus, control = root / "session", root / "keyring"
    control.mkdir(mode=0o700)
    config = root / "private.conf"
    # No service activation directories, desktop bus or inherited credentials.
    config.write_text(f"""<busconfig>
      <type>session</type><listen>unix:path={bus}</listen><auth>EXTERNAL</auth>
      <policy context="default">
        <allow user="{os.getuid()}"/><allow own="*"/>
        <allow send_destination="*"/><allow receive_sender="*"/>
      </policy></busconfig>""")
    def ready():
        reply = subprocess.run([
            "dbus-send", "--session", "--print-reply", "--dest=org.freedesktop.DBus",
            "/org/freedesktop/DBus", "org.freedesktop.DBus.NameHasOwner",
            "string:org.freedesktop.secrets"], env=env, capture_output=True, timeout=2)
        return reply.returncode == 0 and b"boolean true" in reply.stdout

    with running(env, "dbus-daemon", "--nofork", f"--config-file={config}") as bus_process:
        wait_for(bus_process, bus.is_socket)
        with running(env, "gnome-keyring-daemon", "--foreground", "--unlock",
                     "--components=secrets", f"--control-directory={control}",
                     secret=secrets.token_hex(32).encode()) as ring:
            wait_for(ring, ready)
            yield ring
