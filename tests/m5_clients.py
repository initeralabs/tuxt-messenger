# SPDX-License-Identifier: MPL-2.0
"""Compare the real three clients on a private, synthetic v2 Unix socket."""
from contextlib import contextmanager
import argparse
import json
import os
from pathlib import Path
import pty
import re
import runpy
import secrets
import select
import socketserver
import subprocess
import tempfile
import termios
import threading
import time
import uuid


class Fixture(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True

    def __init__(self, root):
        directory = root / "tuxt"
        directory.mkdir(mode=0o700)
        path = directory / "tuxt.sock"
        super().__init__(str(path), Peer)
        path.chmod(0o600)
        self.changed = threading.Condition()
        self.sequence, self.revision = 0, 1
        self.locked = self.offline = self.unexpected = False
        self.address = secrets.token_hex(5) + "@example.invalid"
        self.draft, self.version = None, 0
        self.submissions, self.receipts = [], []
        self.advance("A")

    def advance(self, letter, switch=False):
        with self.changed:
            self.sequence += 1
            if switch:
                self.revision += 1
            self.offline = False
            self.row = dict(address=self.address, text=letter*10, status="received",
                            message_id=str(uuid.uuid4()), observed_ms=self.sequence,
                            ambiguous=False, suspected_group=False, held=False, read_only=False)
            self.changed.notify_all()

    def interrupt(self, lock=False):
        with self.changed:
            self.locked, self.offline = lock, not lock
            self.changed.notify_all()

    def handle_error(self, request, client_address):
        self.unexpected = True  # Don't emit tracebacks containing terminal data.

    def reply(self, method, params):
        if method == "events.next_scoped":
            self.changed.wait_for(lambda: self.offline or self.locked or
                                  params["after"] != self.sequence, timeout=3)
        if self.offline:
            return None
        cursor = dict(revision=self.revision, sequence=self.sequence)
        if method == "system.hello":
            result = dict(version=2, revision=self.revision)
        elif method == "system.status":
            result = dict(**cursor, configured=True, locked=self.locked, paused=True, map=False)
        elif self.locked:
            return dict(error=dict(code=-32004, message="locked"))
        elif params.get("revision", self.revision) != self.revision:
            return dict(error=dict(code=-32008, message="expired"))
        elif method == "devices.list":
            result = dict(**cursor, devices=[dict(device_id=str(uuid.UUID(int=self.revision)),
                                                  selected=True)])
        elif method == "contacts.list":
            result = dict(contacts=[], truncated=False)
        elif method == "drafts.list":
            result = dict(recipients=[], truncated=False)
        elif method == "desktop.sync":
            result = dict(revision=self.revision, mode="private", activation=None)
        elif method in ("messages.history", "conversations.list"):
            if params.get("sequence") not in (None, self.sequence):
                return dict(error=dict(code=-32008, message="expired"))
            result = dict(**cursor, rows=[self.row], truncated=False)
        elif method in ("drafts.get", "drafts.update"):
            assert params["recipient"] == self.address
            if method == "drafts.update":
                if params["draft_revision"] != self.version:
                    return dict(error=dict(code=-32007, message="conflict"))
                self.version += 1
                self.draft = params["text"]
            result = dict(revision=self.revision, text=self.draft, draft_revision=self.version)
        elif method == "messages.send_scoped":
            assert params["recipient"] == self.address and params["text"] == self.draft
            self.submissions.append(params["client_request_id"])
            return None  # Simulate a lost acknowledgement. No real daemon exists.
        elif method == "messages.receipt":
            self.receipts.append(params["client_request_id"])
            self.changed.notify_all()
            if len(self.receipts) == 2:
                return dict(error=dict(code=-32003, message="forbidden"))
            result = dict(revision=self.revision, held=False, status="unknown",
                          message_id=self.row["message_id"])
        elif method == "events.next_scoped":
            result = (dict(**cursor, message_id=self.row["message_id"])
                      if params["after"] != self.sequence else None)
        else:
            self.unexpected = True
            return None
        return dict(result=result)


class Peer(socketserver.StreamRequestHandler):
    def handle(self):
        try:
            while header := self.rfile.read(4):
                length = int.from_bytes(header, "big")
                if not 0 < length <= 1024*1024:
                    raise ValueError("Invalid frame length")
                frame = json.loads(self.rfile.read(length))
                with self.server.changed:
                    reply = self.server.reply(frame["method"], frame.get("params") or {})
                if reply is None:
                    return
                data = json.dumps(dict(id=frame["id"], jsonrpc="2.0", **reply)).encode()
                self.wfile.write(len(data).to_bytes(4, "big") + data)
        except ConnectionError:
            pass  # Navigation cancels a watch by closing its connection.


class Screen:
    """Apply the absolute cursor moves and cell diffs from Ratatui.

    Fixture markers and headings use single-column characters. Retain cells
    across redraws so unchanged letters count during both presence and
    privacy checks. Neither renderer output nor its parsed cells are logged.
    """
    csi = re.compile(rb"\x1b\[([?;0-9]*)([A-Za-z])")

    def __init__(self):
        self.cells = [[b" "] * 110 for _ in range(22)]
        self.x = self.y = 0
        self.pending = b""

    def update(self, chunk):
        data = self.pending + chunk
        pos = 0
        while pos < len(data):
            if data[pos] == 27:
                match = self.csi.match(data, pos)
                if not match:
                    break
                params, op = match.groups()
                if op == b"H":
                    y, x = (params or b"1;1").split(b";")
                    self.x, self.y = int(x) - 1, int(y) - 1
                elif (op, params) in ((b"J", b"2"), (b"h", b"?1049")):
                    self.cells = [[b" "] * 110 for _ in range(22)]
                pos = match.end()
            else:
                # Count a UTF-8 character once even if split across reads.
                if data[pos] & 0xC0 != 0x80:
                    if self.x < 110 and self.y < 22:
                        self.cells[self.y][self.x] = data[pos:pos+1]
                    self.x += 1
                pos += 1
        self.pending = data[pos:]
        assert len(self.pending) < 128

    def contains(self, marker):
        return any(marker in b"".join(row) for row in self.cells)


@contextmanager
def terminal(env, binary):
    master, slave = pty.openpty()
    try:
        termios.tcsetwinsize(slave, (22, 110))
        with subprocess.Popen([binary], env=env, stdin=slave, stdout=slave,
                              stderr=subprocess.PIPE) as app:
            screen = Screen()

            def expect(marker, keys=b"", timeout=10, absent=()):
                if keys:
                    os.write(master, keys)
                deadline = time.monotonic() + timeout
                while marker and (not screen.contains(marker) or
                                  any(screen.contains(v.encode()) for v in absent)):
                    if time.monotonic() > deadline or app.poll() is not None:
                        raise RuntimeError("Missing terminal transition")
                    if select.select([master], [], [], 0.1)[0]:
                        screen.update(os.read(master, 8192))
            try:
                yield expect
                os.write(master, b"q")
                assert app.wait(timeout=3) == 0 and not app.stderr.read()
            finally:
                if app.poll() is None:
                    app.kill()
    finally:
        os.close(master)
        os.close(slave)


def sibling(root, binaries):
    """Verify real sibling grants in a blank account with no system bus."""
    desktop = runpy.run_path(str(Path(__file__).with_name("gui_desktop.py")))["desktop"]
    with desktop(root, secrets.token_hex(16)) as (env, running, wait_for, _, command, _):
        assert env["DBUS_SYSTEM_BUS_ADDRESS"] == f"unix:path={root}/absent"
        assert not (root / "absent").exists() and not (root / "tuxt").exists()

        def cli(*args, payload=b""):
            return json.loads(command(binaries / "tuxt", *args, payload=payload))

        with running(env, binaries / "tuxtd") as daemon:
            wait_for(daemon, (root / "tuxt/tuxt.sock").exists)
            assert cli("setup")["locked"] is False
            device = cli("save-device", payload=secrets.token_bytes(6).hex(":").encode())
            revision = cli("select-device", "--revision", "0",
                           payload=device["device_id"].encode())["revision"]
            status = cli("status")
            assert status["paused"] and not status["map"] and status["revision"] == revision
            # As in desktop.py, a synthetic route stays paused throughout.
            # There is no phone provider connection or possible dispatch.
            intent = dict(cli("request-id"), revision=revision, consent=True,
                          recipient=secrets.token_hex(6) + "@example.invalid",
                          text=secrets.token_hex(12))
            with terminal(env, binaries / "tuxt-tui") as expect:
                expect(b"cached")
                queued = cli("queue", "--stdin", payload=json.dumps(intent).encode())
                assert queued["status"] == "queued"
                expect(intent["text"].encode(), timeout=6)
                saved = cli("cancel", payload=queued["message_id"].encode())
                assert saved["status"] == "cancelled"
                expect(b"cancelled", timeout=6)
                assert cli("status")["paused"]
                assert not cli("outbox", "--revision", str(revision))["rows"]
    print("Isolated sibling watch passed", flush=True)


def compare(root, binaries):
    desktop = runpy.run_path(str(Path(__file__).with_name("gui_desktop.py")))["desktop"]
    with desktop(root, secrets.token_hex(16)) as (env, running, _, _, command, inspect):
        env.update(TERM="xterm-256color", COLORTERM="truecolor")
        with Fixture(root) as sdk:
            server = threading.Thread(target=sdk.serve_forever, daemon=True)
            server.start()
            try:
                with (running(env, binaries / "tuxt-gui") as gui,
                      terminal(env, binaries / "tuxt-tui") as expect):
                    def consistent():
                        listing = json.loads(command(binaries / "tuxt", "conversations"))
                        assert listing["rows"] == [sdk.row]
                        assert listing["revision"] == sdk.revision
                        expect(sdk.row["text"].encode())
                        inspect(gui, "preview", sdk.address, sdk.row["text"])

                    consistent()
                    sdk.advance("B")
                    consistent()
                    sdk.interrupt()
                    expect(b"Reconnecting")
                    inspect(gui, "outage", sdk.address, sdk.row["text"])
                    sdk.advance("C")
                    consistent()
                    sdk.advance("D", switch=True)
                    consistent()
                    # Edit the same revision from another frontend, check the
                    # conflict, then drop one simulated acknowledgement.
                    expect(b"Draft saved locally", b"\r\x1b[19~")
                    edit = dict(revision=sdk.revision, recipient=sdk.address,
                                draft_revision=0, text="X" * 16)
                    result = command(binaries / "tuxt", "update-draft", "--stdin",
                                     payload=json.dumps(edit).encode())
                    assert json.loads(result)["draft_revision"] == 1
                    expect(b"Unsaved", b"z")
                    expect(b"Draft changed", b"\x13")
                    assert sdk.draft == edit["text"] and not sdk.submissions
                    expect(b"Replace", b"\x1bOQ")
                    expect(edit["text"].encode(), b"\x1b[21~")
                    expect(b"Submit", b"\x1b[15~")
                    assert not sdk.submissions
                    expect(b"Outcome unknown", b"\x1b[21~")
                    expect(None, b"\x1b[15~\x1b[21~\x1bOS")
                    with sdk.changed:
                        assert sdk.changed.wait_for(lambda: bool(sdk.receipts), timeout=3)
                    assert len(sdk.submissions) == 1 and sdk.receipts == sdk.submissions
                    expect(b"Unresolved")
                    expect(None, b"\x1bOS")
                    with sdk.changed:
                        assert sdk.changed.wait_for(lambda: len(sdk.receipts) == 2, timeout=2)
                    assert sdk.receipts == sdk.submissions * 2
                    expect(b"Access denied", timeout=2, absent=(sdk.address, sdk.row["text"], edit["text"]))
                    sdk.interrupt(lock=True)
                    assert json.loads(command(binaries / "tuxt", "status"))["locked"]
                    expect(b"History locked", b"r", absent=(sdk.address, sdk.row["text"], edit["text"]))
                    inspect(gui, "locked", sdk.address, sdk.row["text"])
                    assert not sdk.unexpected
            finally:
                sdk.shutdown()
                server.join()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    args = parser.parse_args()
    if not __debug__:
        raise SystemExit("Python assertions must be enabled")
    binaries = args.bin_dir.resolve(strict=True)
    for check in (compare, sibling):
        with tempfile.TemporaryDirectory(dir="/tmp") as directory:
            check(Path(directory), binaries)
    print("Three-client synthetic consistency passed")
