# SPDX-License-Identifier: MPL-2.0
"""One private operator check. Never repeat a request, even after a timeout."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import errno
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import termios
import time
import uuid


BIN = Path("target/debug").resolve()


def require(condition):
    if not condition:
        raise RuntimeError


def hidden(label):
    # systemd-run passes through the terminal descriptors without a controlling tty.
    fd = sys.stdin.fileno()
    old = termios.tcgetattr(fd)
    secure = old.copy()
    secure[3] &= ~(termios.ECHO | termios.ECHONL)
    secure[3] |= termios.ICANON
    try:
        termios.tcsetattr(fd, termios.TCSAFLUSH, secure)
        print(label + " (hidden): ", end="", flush=True)
        line = os.read(fd, 1025)
        require(line.endswith(b"\n") and len(line) <= 1024)
        return line[:-1].decode()
    finally:
        termios.tcsetattr(fd, termios.TCSAFLUSH, old)
        print(flush=True)


def cli(*args, data=b""):
    result = subprocess.run([BIN / "tuxt", *args], input=data, capture_output=True,
                            timeout=190, check=True)
    return json.loads(result.stdout)


@contextmanager
def daemon():
    subprocess.run(["tools/m2-storage-check.bash"], check=True, capture_output=True, timeout=10)
    sock = Path(os.environ["XDG_RUNTIME_DIR"]) / "tuxt/tuxt.sock"
    child = subprocess.Popen([BIN / "tuxtd"], stdin=subprocess.DEVNULL,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(400):
            require(child.poll() is None)
            if sock.is_socket():
                break
            time.sleep(.05)
        require(sock.is_socket() and child.poll() is None)
        status = cli("status")
        require(status["configured"] and not status["locked"] and not status["map"])
        yield
    finally:
        if child.poll() is None:
            child.terminate()
        require(child.wait(timeout=200) == 0 and not sock.exists())


def ready():
    status = cli("status")
    return (status["configured"] and not status["locked"] and status["map"]
            and status["mns"] and not status["gap"])


def verify(request, receipt):
    def read():
        return cli("messages", "--address", data=request["recipient"].encode())

    with ThreadPoolExecutor(2) as pool:
        a, b = [job.result() for job in [pool.submit(read), pool.submit(read)]]
    require(a == b)
    row, = [r for r in a["rows"] if r["message_id"] == receipt["message_id"]]
    require(row["status"] == "accepted" and row["text"] == request["text"]
            and row["address"] == request["recipient"])
    return row


def run(live):
    outcome = "NOT ATTEMPTED"
    try:
        with daemon():
            print("Configured encrypted history: PASS", flush=True)
            if not live:
                return True
            print("Use one controlled individual destination and a unique non-sensitive line.")
            recipient = hidden("Full international number with + or individual email")
            require(recipient and recipient == recipient.strip() and recipient.isprintable()
                    and recipient == hidden("Repeat the destination"))
            text = hidden("One test message")
            require(text.strip() and text.isprintable() and len(text.encode()) <= 512)
            request_id = cli("request-id")["client_request_id"]
            require(uuid.UUID(request_id).int != 0)
            request = dict(client_request_id=request_id, recipient=recipient, text=text)
            payload = json.dumps(request).encode()
            print("Checking the configured phone and waiting for Inbox synchronization.", flush=True)
            require(cli("connect")["connected"])
            for _ in range(55):
                if ready():
                    break
                time.sleep(1)
            else:
                raise RuntimeError
            print("One real message. Only proceed with fresh authorization. Enter cancels.")
            require(hidden("Type SEND ONCE to authorize this single attempt") == "SEND ONCE")
            require(ready())
            outcome = "UNKNOWN"
            receipt = cli("send", "--stdin", data=payload)
            if receipt["status"] == "failed":
                outcome = "FAILED"
                return False
            require(receipt["status"] == "accepted")
            outcome = "ACCEPTED"
            print("Phone accepted submission. Delivery is unconfirmed.", flush=True)
            require(not cli("disconnect")["connected"])
            row = verify(request, receipt)
            print("Two client views: PASS")
        with daemon():
            require(verify(request, receipt) == row)
            print("Offline receipt after restart: PASS")
        return True
    finally:
        print("Submission:", outcome, flush=True)
        if outcome != "NOT ATTEMPTED":
            print("Do not rerun. Verify the recipient independently.", flush=True)


def main():
    os.umask(0o077)
    require(sys.argv[1:] in (["--check-only"], ["--one-send"]))
    require(os.getuid() == os.geteuid() != 0 and all(os.isatty(fd) for fd in range(3)))
    termios.tcgetattr(0)
    for family in (socket.AF_INET, socket.AF_INET6):
        try:
            socket.socket(family).close()
        except OSError as error:
            if error.errno == errno.EAFNOSUPPORT:
                continue
        raise RuntimeError
    return run(sys.argv[1] == "--one-send")


if __name__ == "__main__":
    try:
        ok = main()
    except BaseException:
        ok = False
    if not ok:
        print("Validation: CHECK REQUIRED. Stop here and do not retry.")
    sys.exit(0 if ok else 1)
