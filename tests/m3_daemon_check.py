# SPDX-License-Identifier: MPL-2.0
"""Only in-memory doubles. Never invoke the disposable or live daemon."""
from contextlib import contextmanager, redirect_stdout
import errno
import io
import json
from pathlib import Path
import runpy
import signal
import stat
import subprocess
import sys
from types import SimpleNamespace
import unittest
import time
from unittest.mock import Mock, patch
from uuid import uuid4


SCRIPT = Path("tools/m3-daemon-check.bash")
SOURCE = SCRIPT.read_text().split("<<'PY'\n", 1)[1].rsplit("\nPY", 1)[0]


class Diagnostics(unittest.TestCase):
    def test_explicit_existing_bond(self):
        snapshot = runpy.run_path("tools/m3_private.py")["_snapshot"]
        def props(**values):
            return {key: {"data": value} for key, value in values.items()}
        target, other, missing = [uuid4().bytes[:6].hex(":").encode() for _ in range(3)]
        def phone(address):
            return {"org.bluez.Device1": props(Adapter="/adapter", Paired=True, Bonded=True,
                    Blocked=False, Connected=True, ServicesResolved=True,
                    UUIDs=["00001132-0000-1000-8000-00805f9b34fb"], Address=address.decode())}
        objects = {"/adapter": {"org.bluez.Adapter1": props(Powered=True, Discovering=False, UUIDs=[])},
                   "/spare": phone(target), "/other": phone(other)}
        def sample(expected):
            reply = json.dumps({"type": "a{oa{sa{sv}}}", "data": [objects]})
            with patch.object(subprocess, "run", return_value=SimpleNamespace(stdout=reply)):
                return snapshot(live=True, expected=expected)
        self.assertTrue(sample(target.upper())[0][-1] == target)
        for invalid in (None, missing, b"", target[:5]):
            with self.assertRaises((ValueError, RuntimeError)):
                sample(invalid)
        objects["/duplicate"] = phone(target)
        with self.assertRaises(ValueError):
            sample(target)
        del objects["/duplicate"]
        for key, bad in (("Connected", False), ("Blocked", True), ("Bonded", False),
                         ("Paired", False), ("UUIDs", [])):
            objects["/spare"] = phone(target)
            objects["/spare"]["org.bluez.Device1"][key]["data"] = bad
            with self.assertRaises((ValueError, RuntimeError)):
                sample(target)

    def test_receive_denial(self):
        denial = runpy.run_path("tools/m3_private.py")["access_denial"]
        for stage in ("blocked", "handshake", "navigation", "notifications", "listing"):
            self.assertEqual(denial(dict(permission_required=True, denial_stage=stage)), stage)
            self.assertIsNone(denial(dict(permission_required=False, denial_stage=stage)))
        for stage in ("unexpected", "submission", {}, None):
            self.assertEqual(denial(dict(permission_required=True, denial_stage=stage)), "unknown")
        self.assertEqual(denial(dict(permission_required=True)), "unknown")
        for status in ({}, dict(permission_required=1), dict(permission_required="false")):
            with self.assertRaises(RuntimeError):
                denial(status)


class Workflow(unittest.TestCase):
    def exercise(self, fault, cached=False, live=False, rehearse=False, restart=False, recovery=False, switch=False, lock=False, physical=False, sharing=None, stalled=False, denial=None):
        root = Path("/synthetic")
        device, other = str(uuid4()), str(uuid4())
        locator = uuid4().bytes[:6].hex(":")
        starts = snapshots = 0
        commands = []
        power = []
        restarts = []
        locked = False

        def check_env(env, daemon=False):
            expected = "/run/dbus/system_bus_socket" if live and daemon else "/synthetic/absent"
            self.assertEqual(env["DBUS_SYSTEM_BUS_ADDRESS"], "unix:path=" + expected)
            self.assertEqual(env["DBUS_SESSION_BUS_ADDRESS"], "unix:path=/synthetic/session")
            for name in ("HOME", "TMPDIR", "XDG_RUNTIME_DIR", "XDG_DATA_HOME",
                         "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "GNOME_KEYRING_CONTROL"):
                self.assertTrue(Path(env[name]).is_relative_to(root))
            self.assertNotIn("DISPLAY", env)

        @contextmanager
        def running(env, binary, *args, **kwargs):
            nonlocal starts, locked
            daemon = Path(binary).name == "tuxtd"
            check_env(env, daemon)
            if daemon:
                flag = "--validation-reopen" if restart and starts else "--validation-receive-only"
                if physical:
                    flag = "--validation-physical"
                if recovery and starts and live:
                    flag = "--validation-recover-once"
                    self.assertTrue(kwargs["secret"] == locator.encode())
                self.assertEqual(args, (flag,) if live or rehearse else ())
                starts += 1
            child = Mock(returncode=0)
            child.poll.return_value = None
            child.kill.side_effect = lambda: setattr(child, "returncode", -signal.SIGKILL)
            child.wait.side_effect = lambda **kwargs: child.returncode
            if binary == "gnome-keyring-daemon":
                def stop():
                    nonlocal locked
                    locked = True
                child.terminate.side_effect = stop
            yield child

        def reply(args, **kwargs):
            nonlocal snapshots
            if args[0] == "pgrep":
                return SimpleNamespace(returncode=0 if fault == "busy" else 1)
            if args[:2] == ["systemctl", "--user"]:
                self.assertEqual(physical, "adapter")
                self.assertEqual(args[2], "stop")
                self.assertRegex(args[3], r"^tuxt-restore-[a-f0-9]{24}[.]timer$")
                power.append("disarmed")
                return SimpleNamespace(returncode=0)
            if args[:2] == ["systemctl", "--system"]:
                self.assertEqual(physical, "bluez")
                self.assertEqual(args[2:], ["--no-ask-password", "try-restart", "bluetooth.service"])
                restarts.append(True)
                return SimpleNamespace(returncode=int(fault == "no_permission"), stderr=b"access denied")
            if args[0] == "busctl" and args[-1] == "org.bluez":
                self.assertEqual(physical, "bluez")
                self.assertEqual(args[-3], "GetNameOwner")
                new = restarts and fault not in ("no_permission", "same_owner")
                return SimpleNamespace(returncode=0, stdout=json.dumps(dict(type="s", data=[":1.2" if new else ":1.1"])))
            if args[0] in ("systemd-run", "/usr/bin/busctl"):
                self.assertEqual(physical, "adapter")
                self.assertTrue(kwargs["check"] and kwargs["capture_output"])
                self.assertEqual(args[-4:-1], ["org.bluez.Adapter1", "Powered", "b"])
                self.assertFalse(locator in str(args))
                if args[0] == "systemd-run":
                    self.assertEqual(args[-1], "true")
                    self.assertIn("--on-active=20s", args)
                    if fault == "timer_failed":
                        raise RuntimeError
                    power.append("armed")
                else:
                    power.append(args[-1])
                    if fault == "off_failed" and args[-1] == "false":
                        raise RuntimeError
                return SimpleNamespace(returncode=0)
            if args[0] == "busctl":
                # Extra admission reads must not trigger the simulated power cycle.
                if starts or not snapshots or physical != "adapter":
                    snapshots += 1
                self.assertTrue(cached and kwargs["capture_output"])
                self.assertEqual(args[-1], "GetManagedObjects")
                self.assertIn("--auto-start=no", args)
                radio_path = "/org/bluez/hci0" if physical in ("adapter", "bluez") else "radio"
                props = dict(Adapter=radio_path, Paired=True, Bonded=fault != "unbonded",
                             Address=locator, Blocked=fault == "blocked",
                             UUIDs=["00001132-0000-1000-8000-00805f9b34fb"])
                props.update(Connected=True, ServicesResolved=not (stalled and not physical))
                if stalled and not physical and snapshots == 2:
                    if fault == "drop":
                        props["Connected"] = False
                    if fault == "invalid_services":
                        props["ServicesResolved"] = None
                    if fault == "changed_path":
                        radio_path = "replacement"
                        props["Adapter"] = radio_path
                if physical and snapshots in (3, 4):
                    props["Connected"] = physical in ("suspend", "bluez") or (fault == "bounce" and snapshots == 4)
                    if fault == "wrong_phone":
                        props["Address"] = uuid4().bytes[:6].hex(":")
                if physical == "reboot" and snapshots >= 5:
                    props["Connected"] = snapshots >= 29
                    props["ServicesResolved"] = snapshots >= 31 and not stalled
                    if fault == "invalid_services":
                        props["ServicesResolved"] = None
                if snapshots == 2 and fault == "switched":
                    props["Address"] = uuid4().bytes[:6].hex(":")
                powered = True
                if physical == "adapter":
                    powered = not (snapshots in (5, 6) and fault != "never_off")
                    props.update(Connected=powered, ServicesResolved=not stalled and powered)
                    if snapshots == 4 and fault == "late_change":
                        props["Blocked"] = True
                phone = {"org.bluez.Device1": {k: {"data": v} for k, v in props.items()}}
                uuids = ["00001133-0000-1000-8000-00805f9b34fb"] if (
                    fault == "occupied" or (fault == "lingering" and snapshots == 3)) else []
                radio = dict(Powered=dict(data=powered), Discovering=dict(data=False), UUIDs=dict(data=uuids))
                objects = {radio_path: {"org.bluez.Adapter1": radio}, "phone": phone}
                if fault == "peripheral":
                    objects["other"] = {"org.bluez.Device1": {"Adapter": dict(data=radio_path),
                                       "Paired": dict(data=False), "Connected": dict(data=True)}}
                if fault == "multiple":
                    objects["other"] = phone
                if fault == "missing":
                    del objects["phone"]
                return SimpleNamespace(stdout=json.dumps(dict(type="a{oa{sa{sv}}}", data=[objects])))
            check_env(kwargs["env"])
            self.assertTrue(kwargs["capture_output"])
            command = args[1]
            if command == "save-device" and cached and "save-device" not in commands:
                self.assertTrue(kwargs["input"] == locator.encode() and len(args) == 2)
            commands.append(command)
            if locked:
                if command == "status":
                    return SimpleNamespace(stdout=json.dumps(dict(locked=fault != "leak")))
                return SimpleNamespace(returncode=1, stdout=b"", stderr=b'{"error":"locked"}'
                                       if fault != "wrong_error" else b'{}')
            connected = commands.count("connect") > commands.count("pause")
            populated = (restart or lock or physical or sharing is not None) and "connect" in commands and fault != "empty"
            seen = populated and commands.count("connect") == starts
            unpaused = connected
            if recovery and live and starts == 2:
                seen = commands.count("outbox") >= 3 and (command != "outbox" or "pause" in commands)
                connected = connected and seen and fault != "no_recovery"
            polled = recovery and "connect" in commands and commands[commands.index("connect"):].count("status") >= 3
            sequence = 1 + int(populated) + int(fault == "duplicate" and starts == 2 and seen)
            proof = dict(empty=not populated, observed=seen, matched=seen,
                         identity=("b" if populated else "a") * 64)
            if fault == "changed_ids" and starts == 2:
                proof["identity"] = "c" * 64
            if fault == "unseen" and starts == 2:
                proof.update(observed=False, matched=False)
            if command == "connect" and denial in ("offline", "handshake"):
                raise subprocess.CalledProcessError(1, args, output=b"", stderr=b'{"error":"offline"}')
            if command == "connect" and fault == "lost":
                raise subprocess.TimeoutExpired("connect", 100)
            rev = 2 if fault == "changed" and starts == 2 else 1
            if command == "status" and "setup" not in commands:
                value = dict(locked=True)
            elif command == "devices" and "save-device" not in commands:
                value = dict(revision=0, devices=[])
            elif command == "devices" and "select-device" not in commands:
                value = dict(revision=0, devices=[dict(device_id=device, selected=False)])
            else:
                value = {
                    "connect": dict(connected=True),
                    "pause": dict(connected=fault == "pause_failed"),
                    "setup": dict(locked=False),
                    "save-device": dict(device_id=device),
                    "select-device": dict(revision=1, device_id=device),
                    "devices": dict(revision=rev, devices=[dict(device_id=device, selected=True)]),
                    "status": dict(revision=rev, sequence=sequence, validation=proof, configured=True,
                                   polled=polled and fault != "no_poll", paused=not unpaused and not (fault == "resume" and starts == 2),
                                   gap=fault == "gap", permission_required=fault == "denied",
                                   paired=connected,
                                   locked=False, map=connected or fault == "online", mns=connected and fault != "no_mns",
                                   pbap=False, ancs=False),
                    "outbox": dict(revision=rev, sequence=sequence, truncated=fault == "partial",
                                   rows=[device] if fault == "pending" else []),
                }[command]
            if not physical and fault == "no_map" and command == "status":
                value["map"] = False
            if denial and command == "status" and "connect" in commands and "pause" not in commands:
                value.update(map=denial == "access", permission_required=denial in ("handshake", "listing"),
                             denial_stage=denial, gap=denial != "access")
            if sharing and command == "status" and connected and commands[commands.index("connect"):].count("status") >= 3:
                value.update(polled=sharing == "poll_completed", mns=sharing == "poll_completed",
                             permission_required=sharing == "permission_denied",
                             map=sharing not in ("transport_closed", "permission_denied"),
                             gap=sharing != "poll_completed")
            if physical and command == "status" and "connect" in commands:
                if physical == "adapter" and snapshots >= 7:
                    value["waiting_on_stream"] = True
                if physical == "reboot" and snapshots >= 5:
                    value["unresolved_probe"] = stalled and snapshots >= 31
                    if snapshots < 31 or fault == "no_callback":
                        value["mns"] = False
                    if fault == "no_map":
                        value["map"] = False
                    if fault == "no_match":
                        proof["matched"] = False
                if snapshots == 5 and fault in ("early_denial", "unknown_stage"):
                    value["denial_stage"] = "navigation" if fault == "early_denial" else locator
                    value["permission_required"] = True
                if snapshots == 5 and fault == "missing_flag":
                    del value["permission_required"]
                if snapshots == 5 and fault == "invalid_flag":
                    value["permission_required"] = 1
                if snapshots == 5 and fault == "scope_change":
                    value["revision"] += 1
                value.update(gap=snapshots in ((5, 6) if physical in ("adapter", "bluez") else (3, 4)) and fault != "no_gap",
                             generation=2 if snapshots >= 5 and fault != "stale_generation" else 1)
            if switch and commands.count("select-device") >= 1:
                revision = commands.count("select-device")
                if command == "save-device":
                    self.assertTrue(kwargs["input"] != locator.encode())
                    value = dict(device_id=other, revision=revision)
                if revision >= 2:
                    selected = other if revision == 2 else device
                    if command == "select-device":
                        self.assertTrue(kwargs["input"] == selected.encode())
                        value = dict(device_id=selected, revision=revision)
                    if command == "devices":
                        value = dict(revision=revision, devices=[
                            dict(device_id=d, selected=d == selected) for d in (device, other)])
                    if command == "outbox" and int(args[-1]) != revision:
                        return SimpleNamespace(returncode=1, stdout=b"", stderr=b'{"error":"expired"}'
                                               if fault != "stale" else b'{}')
                if command == "outbox":
                    value.update(revision=revision, sequence=1 + ("connect" in commands))
                if command == "status" and "connect" in commands:
                    empty = revision == 2 and fault != "leak"
                    value.update(revision=revision, sequence=2, paused=revision != 1,
                                 map=revision == 1 or fault == "retained", mns=revision == 1,
                                 validation=dict(empty=empty, observed=revision == 1, matched=revision == 1,
                                                 identity=("a" if empty else "b") * 64))
            return SimpleNamespace(stdout=json.dumps(value))

        output = io.StringIO()
        desktop = SimpleNamespace(running=running, wait_for=Mock())
        mode = "--cached-bond" if cached else "--disposable-offline"
        if rehearse:
            mode = "--rehearse"
        if live:
            mode = "--live-inbox"
        if restart:
            mode = "--live-restart" if live else "--rehearse-restart"
        if recovery:
            mode = "--live-recovery" if live else "--rehearse-recovery"
        if switch:
            mode = "--live-switch"
        if lock:
            mode = "--live-lock" if live else "--rehearse-lock"
        if denial:
            mode = "--live-denial"
        if sharing:
            mode = "--live-sharing"
        if physical:
            mode = "--live-physical" if live else "--rehearse-physical"
        if physical == "reboot":
            mode = "--live-reboot"
        if physical == "bluez":
            mode = "--live-bluez"
        if physical == "adapter":
            mode = "--live-adapter"
        if physical == "suspend":
            mode = "--live-suspend"

        def sample_clock(clock):
            if clock == time.CLOCK_BOOTTIME and snapshots >= 3:
                return 0 if fault == "no_sleep" else 4_999_999_999 if fault == "short_sleep" else 30_000_000_000
            return 0

        with (patch("time.clock_gettime_ns", side_effect=sample_clock),
              patch("socket.socket") as sock, patch("time.monotonic", side_effect=range(0,10000,3 if physical == "adapter" else 10)),
              patch.object(sys, "argv", ["-", mode]), patch.dict(sys.modules, desktop=desktop), patch.object(sys, "path", sys.path.copy()),
              patch.object(Path, "read_text", side_effect=["0::/unit", "max" if fault == "swap" else "0"]),
              patch("tempfile.TemporaryDirectory") as temp, patch.object(signal, "signal"),
              patch("time.sleep"), patch.object(subprocess, "run", reply),
              patch.object(Path, "mkdir"), patch.object(Path, "write_text"),
              patch.object(Path, "exists", return_value=fault == "existing"),
              patch.object(Path, "lstat", return_value=SimpleNamespace(st_mode=stat.S_IFREG | 0o600)),
              patch.object(Path, "stat", return_value=SimpleNamespace(st_mode=0o600, st_ctime_ns=0)),
              patch.object(Path, "is_socket", return_value=True),
              patch.object(Path, "open") as db, redirect_stdout(output)):
            if fault != "unrestricted":
                sock.side_effect = OSError(errno.EPERM, "synthetic")
            temp.return_value.__enter__.return_value = str(root)
            db.return_value.__enter__.return_value.read.return_value = (
                b"SQLite format 3\0" if fault == "plaintext" else bytes(16))
            try:
                exec(compile(SOURCE, str(SCRIPT), "exec"), {})
            except SystemExit as exc:
                self.assertEqual(exc.code, 1)
                self.assertIsNotNone(fault)
            else:
                self.assertIsNone(fault)
                self.assertEqual(starts, 1 if (live or rehearse) and not restart else 2)
                expected = 4 if recovery and live else (3 if live else 2) * (1 + restart) - int(restart and rehearse)
                self.assertEqual(commands.count("outbox"), 4 if lock else 6 if switch else expected)
            if fault in ("existing", "multiple", "blocked", "missing", "unbonded"):
                self.assertEqual(starts, 0)
            if stalled and not physical:
                if fault in ("drop", "switched", "invalid_services", "changed_path"):
                    self.assertEqual(starts, 0)
                    self.assertIn("link_readiness=unavailable", output.getvalue())
                else:
                    self.assertEqual(output.getvalue().count("discovery_grace=expired"), 1)
                    self.assertIn("link_readiness=direct_verification_required", output.getvalue())
                self.assertEqual("map_mns=pass" in output.getvalue(), fault is None)
            if physical == "bluez":
                self.assertEqual(len(restarts), int(fault not in ("peripheral", "wrong_phone")))
                if fault:
                    self.assertNotIn("automatic_profiles=restored", output.getvalue())
                else:
                    self.assertIn("bluez_owner=changed", output.getvalue())
                    self.assertIn("physical_rescan=stable", output.getvalue())
            if physical == "adapter":
                expected = ["armed", "false"]
                if fault in ("off_failed", "never_off"):
                    expected.append("true")
                if fault == "late_change":
                    expected = ["armed", "disarmed"]
                if fault in ("timer_failed", "peripheral", "wrong_phone", "denied"):
                    expected = []
                self.assertEqual(power, expected)
                if stalled:
                    self.assertIn("baseline_services=unresolved", output.getvalue())
                if not fault:
                    for label in ("adapter_off=confirmed", "adapter_on=confirmed", "secure_stream_grace=observed",
                                  "sync_gap=observed", "physical_rescan=stable"):
                        self.assertIn(label, output.getvalue())
            if physical == "suspend":
                self.assertNotIn("physical_disconnect=confirmed", output.getvalue())
                if fault:
                    self.assertNotIn("automatic_profiles=restored", output.getvalue())
                    if fault in ("no_sleep", "short_sleep"):
                        self.assertNotIn("host_resume=confirmed", output.getvalue())
                else:
                    for label in ("host_resume=confirmed", "sync_gap=observed", "resume_link=connected",
                                  "automatic_profiles=restored", "physical_rescan=stable"):
                        self.assertIn(label, output.getvalue())
            if physical == "reboot" and fault:
                reason = {"invalid_services": "bond_or_cache", "wrong_phone": "bond_or_cache", "early_denial": "permission_required",
                          "unknown_stage": "permission_required",
                          "missing_flag": "status_or_scope", "invalid_flag": "status_or_scope",
                          "scope_change": "status_or_scope"}.get(fault, "timeout")
                self.assertIn("monitor_stop=" + reason, output.getvalue().splitlines())
                self.assertNotIn("automatic_profiles=restored", output.getvalue())
                if fault in ("missing_flag", "invalid_flag"):
                    self.assertNotIn("monitor_stop=permission_required", output.getvalue())
                if fault in ("early_denial", "unknown_stage"):
                    self.assertIn("services_at_stop=unresolved", output.getvalue())
                    self.assertEqual("denial_stage=navigation" in output.getvalue(), fault == "early_denial")
            if physical == "reboot" and fault is None:
                self.assertIn("bluez_services=unresolved", output.getvalue())
                self.assertEqual(output.getvalue().count("direct_map_lookup=attempted"), int(stalled))
                self.assertIn("services_at_rescan=" + ("unresolved" if stalled else "resolved"), output.getvalue())
                self.assertIn("physical_rescan=stable", output.getvalue())
            if denial:
                self.assertNotIn("map_mns=pass", output.getvalue())
                expected_label = {"access":"sharing_off=access_observed",
                                  "offline":"sharing_off=offline_without_explicit_denial"}
                self.assertIn(expected_label.get(denial, "denial_stage=" + denial), output.getvalue())
            if sharing:
                self.assertIn("existing_session=" + sharing, output.getvalue())
            self.assertFalse(locator in output.getvalue())
            self.assertNotIn(device, output.getvalue())
            allowed = {"setup", "status", "save-device", "select-device", "devices", "outbox"}
            if live:
                allowed.update(("connect", "pause"))
                attempted = fault in (None, "lost", "denied", "gap", "no_mns", "no_map", "pause_failed", "lingering")
                if restart:
                    attempted = 1 if fault in ("changed_ids", "changed", "resume", "empty") else 2
                if lock or switch or physical or sharing:
                    attempted = 1
                if recovery:
                    attempted = int(fault != "pending")
                self.assertEqual(commands.count("connect"), int(attempted))
                if recovery and fault in ("changed_ids", "lingering"):
                    attempted = 0
                self.assertEqual(commands.count("pause"), 0 if lock else int(attempted))
            self.assertTrue(set(commands) <= allowed)
            if rehearse:
                self.assertEqual(snapshots, 0)
            if fault:
                self.assertEqual(output.getvalue().splitlines(keepends=True)[-1], ("live_check" if live else "offline_daemon") + "=incomplete\n")
            elif lock:
                self.assertIn("locked_access=denied", output.getvalue())
            elif rehearse:
                self.assertIn("offline_rehearsal=pass", output.getvalue())
            else:
                self.assertIn("paused_teardown=pass" if live else "offline_daemon=pass", output.getvalue())

    def test_fresh_session_with_sharing_disabled(self):
        for case in ("offline", "access", "handshake", "listing"):
            with self.subTest(case=case):
                self.exercise(None, live=True, cached=True, denial=case)

    def test_sharing(self):
        for case in ("permission_denied", "transport_closed", "poll_completed", "poll_inconclusive"):
            with self.subTest(case=case):
                self.exercise(None, live=True, cached=True, sharing=case)

    def test_phone_reboot(self):
        for case in (None, "wrong_phone", "early_denial", "unknown_stage", "scope_change",
                     "missing_flag", "invalid_flag", "no_gap", "stale_generation"):
            with self.subTest(case=case):
                self.exercise(case, live=True, cached=True, physical="reboot")

    def test_stalled_discovery_after_restart(self):
        for case in (None, "no_map", "no_callback", "no_match", "invalid_services",
                     "no_gap", "stale_generation", "early_denial", "wrong_phone"):
            with self.subTest(case=case):
                self.exercise(case, live=True, cached=True, physical="reboot", stalled=True)

    def test_bluez_restart(self):
        for case in (None, "wrong_phone", "peripheral", "no_permission", "same_owner",
                     "stale_generation", "no_gap", "scope_change", "early_denial"):
            with self.subTest(case=case):
                self.exercise(case, live=True, cached=True, physical="bluez")

    def test_adapter_power(self):
        self.exercise(None, live=True, cached=True, physical="adapter")
        for case in (None, "denied", "timer_failed", "off_failed", "never_off",
                     "wrong_phone", "late_change", "peripheral", "no_gap", "stale_generation"):
            with self.subTest(case=case):
                self.exercise(case, live=True, cached=True, physical="adapter", stalled=True)

    def test_host_suspend(self):
        for case in (None, "no_sleep", "short_sleep", "no_gap", "stale_generation",
                     "wrong_phone", "early_denial", "scope_change"):
            with self.subTest(case=case):
                self.exercise(case, live=True, cached=True, physical="suspend")

    def test_physical(self):
        self.exercise(None, rehearse=True, physical=True)
        for case in (None, "bounce", "wrong_phone", "no_gap", "stale_generation"):
            with self.subTest(case=case):
                self.exercise(case, live=True, cached=True, physical=True)

    def test_lock(self):
        self.exercise(None, rehearse=True, lock=True)
        for case in (None, "leak", "wrong_error", "lingering"):
            with self.subTest(case=case):
                self.exercise(case, live=True, cached=True, lock=True)

    def test_switch(self):
        for case in (None, "stale", "leak", "retained"):
            with self.subTest(case=case):
                self.exercise(case, live=True, cached=True, switch=True)

    def test_recovery(self):
        self.exercise(None, rehearse=True, restart=True, recovery=True)
        for case in (None, "lost", "no_poll", "no_recovery", "lingering", "pending",
                     "changed_ids", "duplicate", "unseen"):
            with self.subTest(case=case):
                self.exercise(case, live=True, cached=True, restart=True, recovery=True)

    def test_restart(self):
        self.exercise(None, rehearse=True, restart=True)
        for case in (None, "changed_ids", "changed", "resume", "empty", "duplicate", "unseen"):
            with self.subTest(case=case):
                self.exercise(case, live=True, cached=True, restart=True)

    def test_rehearsal(self):
        for case in (None, "swap", "unrestricted", "busy", "pending"):
            with self.subTest(case=case):
                self.exercise(case, rehearse=True)

    def test_unresolved_admission(self):
        self.exercise(None, live=True, cached=True, stalled=True, restart=True)
        self.exercise(None, live=True, cached=True, stalled=True, restart=True, recovery=True)
        for case in (None, "drop", "switched", "changed_path", "invalid_services",
                     "no_map", "no_mns", "denied", "gap"):
            with self.subTest(case=case):
                self.exercise(case, live=True, cached=True, stalled=True)

    def test_receive_only(self):
        for case in (None, "swap", "unrestricted", "busy", "occupied", "multiple",
                     "pending", "partial", "switched", "lost", "denied", "gap", "no_mns",
                     "pause_failed", "lingering"):
            with self.subTest(case=case):
                self.exercise(case, cached=True, live=True)

    def test_cached_bond(self):
        for case in (None, "multiple", "missing", "blocked", "unbonded", "resume", "pending"):
            with self.subTest(case=case):
                self.exercise(case, cached=True)

    def test_workflow(self):
        for case in (None, "existing", "pending", "partial", "changed", "resume", "online", "plaintext"):
            with self.subTest(case=case):
                self.exercise(case)


class LinkAndMap(unittest.TestCase):
    def run_check(self, mode, *, resolve_at=None, helper=0):
        script = "map" if mode == "--folders-only" else "link"
        path = Path(f"tools/m3-{script}-check.bash")
        source = path.read_text().split("<<'PY'\n", 1)[1].rsplit("\nPY", 1)[0]
        locator = uuid4().bytes[:6].hex(":")
        clock = reads = attempts = 0

        def sleep(seconds):
            nonlocal clock
            clock += seconds
            if clock > 60:
                raise RuntimeError

        def reply(args, **kwargs):
            nonlocal reads, attempts
            if args[0] == "busctl":
                reads += 1
                self.assertIn("--auto-start=no", args)
                self.assertEqual(args[-1], "GetManagedObjects")
                radio = dict(Powered=True, Discovering=False, UUIDs=[])
                phone = dict(Adapter="radio", Address=locator, Blocked=False, Paired=True, Bonded=True,
                             UUIDs=["00001132-0000-1000-8000-00805f9b34fb"],
                             Connected=mode != "--cycle" or reads not in (2, 3),
                             ServicesResolved=(mode == "--cycle" and reads == 1)
                             or (resolve_at is not None and clock >= resolve_at))
                objects = {name: {interface: {k: dict(data=v) for k, v in props.items()}}
                           for name, interface, props in (("radio", "org.bluez.Adapter1", radio),
                                                          ("phone", "org.bluez.Device1", phone))}
                return SimpleNamespace(stdout=json.dumps(dict(type="a{oa{sa{sv}}}", data=[objects])))
            self.assertEqual(script, "map")
            if args[0] == "pgrep":
                return SimpleNamespace(returncode=1)
            attempts += 1
            self.assertEqual(args, ["target/debug/examples/m2-inbox-check", mode])
            self.assertTrue(kwargs["input"] == locator.encode())
            return SimpleNamespace(returncode=helper)

        output = io.StringIO()
        info = SimpleNamespace(st_mode=stat.S_IFREG | 0o700, st_uid=123)
        with (patch.object(sys, "argv", ["-", mode] if mode else ["-"]),
              patch.object(sys, "path", sys.path.copy()), patch.object(Path, "lstat", return_value=info),
              patch("os.getuid", return_value=123), patch("os.access", return_value=True),
              patch("time.monotonic", lambda: clock), patch("time.sleep", sleep),
              patch.object(subprocess, "run", reply), redirect_stdout(output)):
            try:
                exec(compile(source, str(path), "exec"), {})
                code = 0
            except SystemExit as exc:
                code = exc.code
        self.assertFalse(locator in output.getvalue())
        self.assertEqual(code, int(bool(helper)))
        self.assertEqual(attempts, int(script == "map"))
        return clock, output.getvalue()

    def test_passive(self):
        for mode, duration in ((None, 40), ("--cycle", 34)):
            clock, output = self.run_check(mode)
            self.assertEqual(clock, duration)
            self.assertIn("link_readiness=direct_verification_required", output)
            self.assertNotIn("services_resolved=yes", output)

    def test_delayed_resolution(self):
        clock, output = self.run_check("--folders-only", resolve_at=4)
        self.assertEqual(clock, 4)
        self.assertIn("discovery_grace=resolved", output)
        self.assertIn("map_inbox_outbox_inbox=pass", output)

    def test_unresolved_profile_proof(self):
        for error in (0, 14, 15):
            clock, output = self.run_check("--folders-only", helper=error)
            self.assertEqual(clock, 30)
            self.assertIn("discovery_grace=expired", output)
            self.assertEqual("map_inbox_outbox_inbox=pass" in output, not error)


if __name__ == "__main__":
    unittest.main()
