# SPDX-License-Identifier: MPL-2.0
"""Identify two distinct bonds privately and remove only the designated one."""
import os
from pathlib import Path
import re
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from m3_private import require, restricted, swap_disabled

ADAPTER = "org.bluez.Adapter1"
DEVICE = "org.bluez.Device1"


def bonds(objects):
    adapter, = [p for p, interfaces in objects.items() if ADAPTER in interfaces]
    require(objects[adapter][ADAPTER]["Discovering"] is False)
    result = {}
    for path, interfaces in objects.items():
        device = interfaces.get(DEVICE)
        if not device or device.get("Bonded") is not True:
            continue
        address = device["Address"].upper()
        require(device["Adapter"] == adapter and address not in result)
        require(path == adapter + "/dev_" + address.replace(":", "_"))
        result[address] = path
    return adapter, result


def identify(objects, keep, target):
    require(keep != target)
    adapter, saved = bonds(objects)
    for address in (keep, target):
        require(re.fullmatch(r"(?:[A-F0-9]{2}:){5}[A-F0-9]{2}", address))
        require(address in saved and objects[saved[address]][DEVICE]["Paired"] is True)
    return adapter, saved


def verify_reset(objects, target):
    # The operator identifies only the test phone. Never claim a specific
    # other device is the spare based on its name, class or service cache.
    _, saved = bonds(objects)
    require(any(objects[path][DEVICE]["Paired"] is True for path in saved.values()))
    require(re.fullmatch(r"(?:[A-F0-9]{2}:){5}[A-F0-9]{2}", target))
    require(target not in saved)
    for interfaces in objects.values():
        if DEVICE in interfaces:
            device = interfaces[DEVICE]
            if device["Address"].upper() == target:
                require(device["Paired"] is False and device["Bonded"] is False)


def execute(snapshot, remove, keep, target):
    adapter, saved = identify(snapshot(), keep, target)
    require(identify(snapshot(), keep, target) == (adapter, saved))
    path = saved.pop(target)
    remove(adapter, path)
    after = snapshot()
    require(bonds(after) == (adapter, saved))
    require(after[saved[keep]][DEVICE]["Paired"] is True)
    require(not after.get(path, {}).get(DEVICE, {}).get("Paired", False))


def rehearse():
    radio = "/org/bluez/hci0"
    objects = {radio: {ADAPTER: {"Discovering": False}}}
    keep, target, other = [f"02:00:00:00:00:{i:02X}" for i in range(3)]
    for address in (keep, target, other):
        objects[radio + "/dev_" + address.replace(":", "_")] = {
            DEVICE: dict(Address=address, Adapter=radio, Paired=True, Bonded=True)}
    calls = []

    def remove(adapter, path):
        calls.append(path)
        del objects[path]

    for bad in (keep, "invalid", "02:00:00:00:00:FF"):
        try:
            execute(lambda: objects, remove, keep, bad)
        except RuntimeError:
            continue
        raise RuntimeError
    require(not calls)
    try:
        verify_reset(objects, target)
    except RuntimeError:
        pass
    else:
        raise RuntimeError
    expected = identify(objects, keep, target)[1][target]
    execute(lambda: objects, remove, keep, target)
    verify_reset(objects, target)
    require(calls == [expected] and set(bonds(objects)[1]) == {keep, other})

    objects[expected] = {DEVICE: dict(Address=target, Adapter=radio, Paired=False, Bonded=False)}
    verify_reset(objects, target)
    for sample, value in ((objects, "invalid"), (objects, keep),
                          ({radio: objects[radio]}, target)):
        try:
            verify_reset(sample, value)
        except RuntimeError:
            continue
        raise RuntimeError
    objects[expected][DEVICE]["Paired"] = True
    try:
        verify_reset(objects, target)
    except RuntimeError:
        return
    raise RuntimeError


def prompt(removing, target_only=False, *, observe=False):
    import gi
    gi.require_version("Gtk", "4.0")
    from gi.repository import Gtk, GLib
    loop = GLib.MainLoop()
    window = Gtk.Window(title="Tuxt · Verify test iPhone" if target_only else "Tuxt · Verify two iPhones")
    panel = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
    for side in ("top", "bottom", "start", "end"):
        getattr(panel, "set_margin_" + side)(22)
    window.set_child(panel)
    panel.append(Gtk.Label(label="Settings → General → About → Bluetooth\nUse colons between pairs of digits."))
    entries = []
    labels = ["TARGET · Test iPhone"]
    if not target_only:
        labels.insert(0, "KEEP · Original spare")
    for label in labels:
        panel.append(Gtk.Label(label=label))
        entry = Gtk.PasswordEntry()
        entries.append(entry)
        panel.append(entry)
    action = Gtk.Button(label="Remove only the TARGET Linux bond" if removing else "Check only")
    if observe:
        action.set_label("Start passive SDP observation")
    cancel = Gtk.Button(label="Cancel")
    panel.append(action)
    panel.append(cancel)
    answer = []

    def accept(*_):
        answer.extend(entry.get_text().strip().upper() for entry in entries)
        loop.quit()

    action.connect("clicked", accept)
    cancel.connect("clicked", lambda *_: loop.quit())
    window.connect("close-request", lambda *_: loop.quit() or True)
    GLib.timeout_add_seconds(240, lambda: loop.quit() or False)
    window.present()
    entries[0].grab_focus()
    loop.run()
    for entry in entries:
        entry.set_text("")
    window.destroy()
    require(len(answer) == len(labels))
    return answer


def live(mode):
    removing = mode == "--remove"
    global stage
    from gi.repository import Gio, GLib
    require(restricted() and swap_disabled())
    os.environ.update(GTK_A11Y="none", GDK_BACKEND="wayland", GSETTINGS_BACKEND="memory",
                      DBUS_SESSION_BUS_ADDRESS="unix:path=/nonexistent",
                      DBUS_SYSTEM_BUS_ADDRESS="unix:path=/run/dbus/system_bus_socket")
    stage = "prompt"
    if mode == "--check-reset":
        target, = prompt(False, target_only=True)
    else:
        keep, target = prompt(removing)
    stage = "verification"
    require(subprocess.run(["pgrep", "-x", "tuxtd"], capture_output=True).returncode == 1)
    bus = Gio.bus_get_sync(Gio.BusType.SYSTEM, None)

    def call(path, interface, method, args=None):
        return bus.call_sync("org.bluez", path, interface, method, args, None,
                             Gio.DBusCallFlags.NO_AUTO_START, 6000, None).unpack()

    def snapshot():
        return call("/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects")[0]

    def remove(adapter, path):
        global stage
        stage = "removal_uncertain"
        call(adapter, ADAPTER, "RemoveDevice", GLib.Variant("(o)", (path,)))
        stage = "postcheck"

    if removing:
        execute(snapshot, remove, keep, target)
    elif mode == "--check-reset":
        verify_reset(snapshot(), target)
    else:
        identify(snapshot(), keep, target)


if __name__ == "__main__":
    stage = "initial"
    try:
        mode, = sys.argv[1:]
        require("CI" not in os.environ and os.getuid() != 0)
        if mode == "--rehearse":
            rehearse()
            print("synthetic_bond_removal=pass synthetic_target_reset=pass")
        else:
            require(mode in ("--check", "--check-reset", "--remove"))
            live(mode)
            if mode == "--check-reset":
                print("target=unpaired other_paired_bond=present")
                sys.exit(0)
            print("target=removed other_bonds=unchanged" if mode == "--remove" else "bonds=verified")
    except Exception:
        print("bond_check=" + stage + "_incomplete")
        sys.exit(2)
