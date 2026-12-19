# SPDX-License-Identifier: MPL-2.0
"""Synthetic operator checks. Never launch a daemon or CLI."""

from contextlib import nullcontext, redirect_stdout
from io import StringIO
import json
from pathlib import Path
import runpy
from unittest.mock import patch
import uuid


def exercise(case):
    run = runpy.run_path(str(Path(__file__).parents[1] / "tools/m2_send_check.py"))["run"]
    destination = uuid.uuid4().hex + "@example.invalid"
    body = uuid.uuid4().hex
    answers = iter([destination, "different" if case == "mismatch" else destination,
                    body, "" if case == "cancel" else "SEND ONCE"])
    attempts = []
    message_id = str(uuid.uuid4())

    def cli(*args, data=b""):
        if args == ("request-id",):
            return {"client_request_id": str(uuid.uuid4())}
        if args == ("connect",):
            return {"connected": True}
        if args == ("status",):
            return dict(configured=True, locked=False, map=True, mns=True, gap=False)
        if args == ("send", "--stdin"):
            attempts.append(json.loads(data))
            if case == "lost":
                raise TimeoutError
            return dict(message_id=message_id, status="accepted" if case == "verify" else case)
        if args == ("disconnect",):
            return {"connected": False}
        if args == ("messages", "--address") and data == destination.encode():
            if case == "verify":
                return {"rows": []}
            return {"rows": [dict(message_id=message_id, status="accepted",
                                  text=body, address=destination)]}
        raise AssertionError

    output = StringIO()
    with patch.dict(run.__globals__, daemon=nullcontext, cli=cli, hidden=lambda _: next(answers)):
        with redirect_stdout(output):
            try:
                ok = run(case != "preflight")
            except (RuntimeError, TimeoutError, ValueError):
                ok = False
    report = output.getvalue()
    assert ok == (case in ("preflight", "accepted"))
    assert len(attempts) == (0 if case in ("cancel", "mismatch", "preflight") else 1)
    if attempts:
        assert attempts[0]["recipient"] == destination and attempts[0]["text"] == body
        assert attempts[0]["client_request_id"] not in report
    assert body not in report and destination not in report and message_id not in report
    expected = {"lost": "UNKNOWN", "unknown": "UNKNOWN", "accepted": "ACCEPTED",
                "verify": "ACCEPTED", "failed": "FAILED"}.get(case, "NOT ATTEMPTED")
    assert "Submission: " + expected in report


if __name__ == "__main__":
    for scenario in ("preflight", "cancel", "mismatch", "failed", "lost", "unknown",
                     "accepted", "verify"):
        exercise(scenario)
    print("Synthetic private send checks passed")
