# SPDX-License-Identifier: MPL-2.0
"""Private operator workflow. One fresh store and at most one immediate submission."""
import json
import os
from pathlib import Path
import re
import secrets
import signal
import stat
import subprocess
import sys
import tempfile
import termios
import time
from uuid import UUID

sys.path[:0] = [str(Path(__file__).resolve().parent), str(Path("tests").resolve())]
from desktop import running, wait_for
from m3_private import (cached_locator, check_scope, disposable_bus, environment,
                        require, restricted, swap_disabled, wait_scan)


def hidden(prompt):
    old = termios.tcgetattr(0)
    private = old.copy()
    private[3] &= ~(termios.ECHO | termios.ECHONL)
    private[3] |= termios.ICANON
    try:
        termios.tcsetattr(0, termios.TCSAFLUSH, private)
        print(prompt + " (hidden) ", end="", flush=True)
        line = os.read(0, 1025)
        require(line.endswith(b"\n") and len(line) <= 1024)
        return line[:-1].decode()
    finally:
        termios.tcsetattr(0, termios.TCSAFLUSH, old)
        print(flush=True)


def checked_route(cli, locator, device, revision):
    candidate, connected, _ = cached_locator(monitor=True)
    require(candidate == locator and connected)
    require(cli("devices") == dict(revision=revision, devices=[dict(device_id=device, selected=True)]))
    page = cli("outbox", "--revision", str(revision))
    require(page["revision"] == revision and page["rows"] == [] and page["truncated"] is False)
    state = cli("status")
    require(state["revision"] == revision and state["sequence"] == page["sequence"])
    require(all(state[k] is True for k in ("configured", "map", "mns", "paired")))
    require(all(state[k] is False for k in ("locked", "paused", "permission_required", "gap", "pbap", "ancs")))


def one_attempt(cli, locator, device, revision):
    outcome = "not_attempted"
    try:
        target = hidden("Controlled individual destination (+number or email)")
        require(len(target) <= 254)
        if not re.fullmatch(r"\+[1-9][0-9]{7,14}", target):
            local, domain = target.split("@")
            require(len(local) <= 64 and all(re.fullmatch(r"[a-zA-Z0-9_+-]+", part)
                                             for part in local.split(".")))
            require("." in domain and all(re.fullmatch(r"[a-zA-Z0-9-]{1,63}", part)
                                          and not part.startswith("-") and not part.endswith("-")
                                          for part in domain.split(".")))
        require(hidden("Repeat destination") == target)
        text = hidden("One unique non-sensitive test line")
        require(text.strip() and text.isprintable() and len(text.encode()) <= 512)
        request = cli("request-id")["client_request_id"]
        require(UUID(request).int != 0)
        data = json.dumps(dict(revision=revision, recipient=target, text=text,
                               client_request_id=request)).encode()
        print("Verify the sole paired MAP phone privately. This will read its Inbox into disposable storage.")
        require(hidden("Type CONNECT to approve this connection") == "CONNECT")
        require(cached_locator(True, allow_unresolved=True) == locator)
        try:
            require(cli("connect")["connected"] is True)
            wait_scan(cli, revision)
            checked_route(cli, locator, device, revision)
            print("Confirm the paired phone and controlled recipient privately. Enter cancels.")
            require(hidden("Type SEND ONCE to authorize exactly one real message") == "SEND ONCE")
            checked_route(cli, locator, device, revision)
            outcome = "unknown"
            immediate = None
            try:
                immediate = cli("send", "--stdin", payload=data)
            except (subprocess.SubprocessError, OSError, ValueError):
                # A lost acknowledgement permits only a read-only receipt lookup.
                pass
        finally:
            paused = False
            try:
                paused = cli("pause")["connected"] is False and cli("status")["paused"] is True
            except Exception:
                pass
            if not paused:
                print("pause=unconfirmed", flush=True)
        # A failed pause cannot justify losing the only chance to check the receipt.
        require(cli("devices") == dict(revision=revision, devices=[dict(device_id=device, selected=True)]))
        saved = cli("receipt", "--revision", str(revision), payload=request.encode())
        require(saved["revision"] == revision and saved["held"] is False)
        require(UUID(saved["message_id"]).int != 0)
        if immediate is not None:
            require(immediate == dict(message_id=saved["message_id"], status=saved["status"]))
        if saved["status"] in ("accepted", "failed"):
            outcome = saved["status"]
        require(outcome == "accepted" and paused)
    finally:
        print("submission=" + outcome, flush=True)
        if outcome != "not_attempted":
            print("Do not rerun. Verify delivery, service and copy count independently.", flush=True)


def run(live):
    require(os.getuid() == os.geteuid() != 0 and swap_disabled() and restricted())
    require(subprocess.run(["pgrep", "-u", str(os.getuid()), "-x", "tuxtd"],
                           capture_output=True, timeout=5).returncode == 1)
    if live:
        require(all(os.isatty(i) for i in range(3)))
        locator = cached_locator(True, allow_unresolved=True, admission=True)
    else:
        locator = secrets.token_bytes(6).hex(":").encode()
    binaries = Path("target/debug").resolve()
    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="tuxt-check-") as directory:
        root = Path(directory)
        require(stat.S_IMODE(root.stat().st_mode) == 0o700)
        env = environment(root)
        daemon = dict(env, TUXT_NOTIFICATIONS="off")
        if live:
            daemon["DBUS_SYSTEM_BUS_ADDRESS"] = "unix:path=/run/dbus/system_bus_socket"
        with disposable_bus(root, env):
            require(not (root / "tuxt").exists())
            with running(daemon, binaries / "tuxtd", drain=175) as service:
                sock = root / "tuxt/tuxt.sock"
                wait_for(service, sock.is_socket)
                require(stat.S_IMODE(sock.stat().st_mode) == 0o600)
                used = False

                def cli(command, *args, payload=b""):
                    nonlocal used
                    require(command in ("status", "setup", "devices", "save-device", "select-device", "outbox")
                            or (live and command in ("request-id", "connect", "pause", "send", "receipt")))
                    if command == "send":
                        require(not used and args == ("--stdin",))
                        used = True
                    reply = subprocess.run([binaries / "tuxt", command, *args], input=payload, env=env,
                                           capture_output=True, check=True, timeout=190)
                    return json.loads(reply.stdout)

                require(cli("status")["locked"] is True and cli("setup")["locked"] is False)
                db = root / "tuxt/history.db"
                require(stat.S_IMODE(db.lstat().st_mode) == 0o600)
                with db.open("rb") as store:
                    header = store.read(16)
                require(len(header) == 16 and not header.startswith(b"SQLite format 3"))
                require(cli("devices") == dict(revision=0, devices=[]))
                device = cli("save-device", payload=locator)["device_id"]
                require(UUID(device).int != 0)
                selected = cli("select-device", "--revision", "0", payload=device.encode())
                revision = selected["revision"]
                require(selected["device_id"] == device and type(revision) is int and revision > 0)
                baseline = check_scope(cli, device, revision)
                require(baseline["permission_required"] is False)
                if live:
                    one_attempt(cli, locator, device, revision)
                else:
                    require(not used and check_scope(cli, device, revision) == baseline)
                    print("synthetic_paused_route=pass")
            require(service.returncode == 0 and not sock.exists())
    if live:
        time.sleep(2)
        require(cached_locator(True, allow_unresolved=True) == locator)
    print("temporary_cleanup=pass")


def interrupt(*_):
    raise InterruptedError


if __name__ == "__main__":
    try:
        for sig in (signal.SIGHUP, signal.SIGTERM, signal.SIGTSTP):
            signal.signal(sig, interrupt)
        require(sys.argv[1:] in (["--rehearse"], ["--one-send"]))
        run(sys.argv[1] == "--one-send")
    except BaseException:
        print("check=incomplete. Stop and do not retry.")
        sys.exit(1)
