# SPDX-License-Identifier: MPL-2.0
"""Run only the socket-pair demo. Never print the terminal capture."""
import os
import pty
import select
import signal
from pathlib import Path
import subprocess
import sys
import tempfile
import termios
import time


def check(binary, home, key):
    master, slave = pty.openpty()
    try:
        termios.tcsetwinsize(slave, (20, 90))
        before = termios.tcgetattr(slave)
        palette = Path(home) / "theme.toml"
        palette.write_text("background='#000000'\nforeground='#ffffff'\naccent='#efeeee'")
        env = dict(HOME=home, XDG_RUNTIME_DIR=home, TERM="xterm-256color",
                   COLORTERM="truecolor", TUXT_THEME=str(palette))
        with subprocess.Popen([binary, "--demo"], env=env, stdin=slave, stdout=slave,
                              stderr=subprocess.PIPE) as app:
            try:
                capture = bytearray()
                deadline = time.monotonic() + 10

                def wait_for(marker):
                    while marker not in capture:
                        if time.monotonic() >= deadline or app.poll() is not None:
                            raise RuntimeError("Missing terminal state")
                        if select.select([master], [], [], 0.1)[0]:
                            capture.extend(os.read(master, 8192))

                wait_for(b"Synthetic")
                os.write(master, b"\r")
                wait_for(b"Earlier")
                os.write(master, b"\x1b[6~")
                wait_for(b"Oldest")
                assert b"\x1b[?1049h" in capture and b"38;2;" in capture
                assert termios.tcgetattr(slave) != before
                if key == b"q":
                    assert b"\x1b[?2004h" in capture
                    os.write(master, b"\x1b[19~")  # F8
                    wait_for(b"Draft")
                    capture.clear()
                    os.write(master, b"qr/\x1b[200~\x1b[15~\x1b[21~Marker\x1b[201~")
                    wait_for(b"Marker")
                    assert b"Submit" not in capture
                    capture.clear()
                    replacement = palette.with_suffix(".new")
                    replacement.write_text("background='#ffffff'\nforeground='#112233'\naccent='#000000'")
                    replacement.replace(palette)
                    wait_for(b"38;2;17;34;51")
                    wait_for(b"Marker")
                    capture.clear()
                    os.write(master, b"\x13")  # Ctrl+S
                    wait_for(b"Draft")
                    capture.clear()
                    os.write(master, b"\x1b")
                    wait_for(b"Earlier")
                    os.write(master, b"\x1b[19~")
                    wait_for(b"Marker")
                    capture.clear()
                    os.write(master, b"\x1b")
                    wait_for(b"Earlier")
                if isinstance(key, bytes):
                    os.write(master, key)
                else:
                    app.send_signal(key)
                assert app.wait(timeout=3) == 0
                while select.select([master], [], [], 0)[0]:
                    capture.extend(os.read(master, 8192))
                assert b"\x1b[?2004l" in capture
                assert b"\x1b[?1049l" in capture and b"\x1b[?25h" in capture
                assert termios.tcgetattr(slave) == before and not app.stderr.read()
            finally:
                if app.poll() is None:
                    app.kill()
    finally:
        os.close(master)
        os.close(slave)


with tempfile.TemporaryDirectory() as root:
    for action in (b"q", b"\x03", signal.SIGTERM, signal.SIGHUP, signal.SIGINT, signal.SIGQUIT):
        check(sys.argv[1], root, action)
print("Terminal restoration checks passed")
