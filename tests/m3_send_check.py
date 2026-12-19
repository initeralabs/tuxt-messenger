# SPDX-License-Identifier: MPL-2.0
"""In-memory one-attempt tests. No hardware, terminal input or child processes."""
from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import secrets
import subprocess
import sys
import unittest
from unittest.mock import patch
from uuid import uuid4

sys.path.insert(0, str(Path("tools").resolve()))
import m3_send_check as check


class Operator(unittest.TestCase):
    def exercise(self, fault):
        locator = secrets.token_bytes(6).hex(":").encode()
        device, request, message = [str(uuid4()) for _ in range(3)]
        target, marker = secrets.token_hex(8) + "@example.invalid", secrets.token_hex(12)
        entries = [target, target if fault != "mismatch" else "", marker, "" if fault == "no_connect" else "CONNECT",
                   "" if fault == "cancel" else "SEND ONCE"]
        calls = []

        def cached(*args, **kwargs):
            if kwargs.get("monitor"):
                return (b"" if fault == "bond" else locator, True, False)
            return locator

        def cli(command, *args, payload=b""):
            calls.append(command)
            if command == "request-id":
                return dict(client_request_id=request)
            if command == "pause" and fault == "pause":
                raise subprocess.TimeoutExpired("pause", 175)
            if command in ("connect", "pause"):
                return dict(connected=command == "connect")
            if command == "devices":
                return dict(revision=2 if fault == "stale" and calls.count("devices") == 2 else 1,
                            devices=[dict(device_id=device, selected=True)])
            if command == "status":
                return dict(configured=True, map=True, paired=True, mns=True, gap=False,
                            locked=False, paused="pause" in calls, pbap=False, ancs=False,
                            permission_required=fault == "denial", revision=1, sequence=7)
            if command == "outbox":
                return dict(rows=[{}] if fault == "queue" else [], truncated=fault == "partial",
                            revision=1, sequence=7)
            if command == "send":
                self.assertEqual(args, ("--stdin",))
                self.assertTrue(json.loads(payload) == dict(client_request_id=request,
                    recipient=target, text=marker, revision=1))
                if fault in ("lost", "missing"):
                    raise subprocess.TimeoutExpired("send", 190)
                return dict(message_id=message, status=fault if fault in ("unknown", "failed") else "accepted")
            if command == "receipt":
                self.assertEqual(args, ("--revision", "1"))
                self.assertTrue(payload == request.encode() and "pause" in calls)
                if fault == "missing":
                    raise RuntimeError
                return dict(message_id=str(uuid4()) if fault == "different" else message,
                            revision=1, held=False, status=fault if fault in ("unknown", "failed") else "accepted")
            self.fail("unexpected command")

        out = io.StringIO()
        with (patch.object(check, "hidden", side_effect=entries), patch.object(check, "cached_locator", cached),
              patch.object(check.time, "sleep"), patch.object(subprocess, "run", side_effect=AssertionError),
              redirect_stdout(out)):
            if fault in (None, "lost"):
                check.one_attempt(cli, locator, device, 1)
            else:
                with self.assertRaises(RuntimeError):
                    check.one_attempt(cli, locator, device, 1)
        attempted = fault in (None, "lost", "pause", "unknown", "failed", "different", "missing")
        self.assertEqual(calls.count("send"), int(attempted))
        self.assertEqual(calls.count("receipt"), int(attempted))
        self.assertEqual(calls.count("pause"), int("connect" in calls))
        expected = "not_attempted" if not attempted else "accepted" if fault in (None, "lost", "pause") else (
            "failed" if fault == "failed" else "unknown")
        self.assertIn("submission=" + expected, out.getvalue().splitlines())
        self.assertFalse(any(v in out.getvalue() for v in (target, marker, locator.decode(), device, request, message)))

    def test_input_error_restores_echo(self):
        attrs = [0, 0, 0, check.termios.ECHO, 0, 0, []]
        with (patch.object(check.termios, "tcgetattr", return_value=attrs),
              patch.object(check.termios, "tcsetattr") as change,
              patch.object(check.os, "read", side_effect=InterruptedError),
              redirect_stdout(io.StringIO()), self.assertRaises(InterruptedError)):
            check.hidden("synthetic")
        self.assertEqual(change.call_count, 2)
        self.assertFalse(change.call_args_list[0].args[2][3] & check.termios.ECHO)
        self.assertEqual(change.call_args_list[1].args[2], attrs)

    def test_private_workflow(self):
        for case in (None, "no_connect", "pause", "mismatch", "cancel", "bond", "stale", "partial", "queue",
                     "denial", "lost", "unknown", "failed", "different", "missing"):
            with self.subTest(case=case):
                self.exercise(case)


if __name__ == "__main__":
    unittest.main()
