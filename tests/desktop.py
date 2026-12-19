# SPDX-License-Identifier: MPL-2.0
"""Isolated Linux smoke test for the built CLI, daemon and Secret Service."""

import json
import os
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path
import secrets
import subprocess
import tempfile
import time


@contextmanager
def running(env, *args, secret=None):
    child = subprocess.Popen(args, env=env, stdin=subprocess.PIPE,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        if secret:
            child.stdin.write(secret)
        child.stdin.close()
        yield child
    finally:
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=10)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
                raise


def wait_for(child, ready):
    for _ in range(200):
        if child.poll() is not None:
            raise RuntimeError("Private test process exited early")
        if ready():
            return
        time.sleep(0.05)
    raise RuntimeError("Private test process did not become ready")


def test_desktop(root):
    # No inherited D-Bus, keyring, display, home or Bluetooth configuration.
    bus = root / "session"
    socket = root / "tuxt/tuxt.sock"
    db = root / "tuxt/history.db"
    control = root / "keyring"
    control.mkdir(mode=0o700)
    env = {
        "HOME": str(root), "PATH": "/usr/bin:/bin",
        "XDG_RUNTIME_DIR": str(root), "XDG_DATA_HOME": str(root),
        "XDG_CONFIG_HOME": str(root), "XDG_CACHE_HOME": str(root),
        "DBUS_SESSION_BUS_ADDRESS": f"unix:path={bus}",
        "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={root}/absent",
        "GNOME_KEYRING_CONTROL": str(control),
    }
    # No service auto-activation or system session configuration.
    config = root / "private.conf"
    config.write_text(f"""<busconfig>
      <type>session</type><listen>unix:path={bus}</listen><auth>EXTERNAL</auth>
      <policy context="default">
        <allow user="{os.getuid()}"/><allow own="*"/>
        <allow send_destination="*"/><allow receive_sender="*"/>
      </policy></busconfig>""")
    binaries = Path("target/debug").resolve()

    def cli(command, *args, success=True, payload=b""):
        result = subprocess.run([binaries / "tuxt", command, *args], env=env, timeout=15,
                                input=payload, capture_output=True)
        if (result.returncode == 0) != success:
            raise RuntimeError(f"Unexpected result for {command}")
        if not success and result.stdout:
            raise RuntimeError("Unexpected output on failure")
        return json.loads(result.stdout if success else result.stderr)

    def check_locked():
        assert cli("status")["locked"]
        assert cli("messages", success=False)["error"] == "locked"
        # Synthetic only. There is no system bus, bound phone or unlocked store.
        marker = secrets.token_hex(24)
        request = dict(cli("request-id"), recipient="test@example.invalid", text=marker)
        failure = cli("send", "--stdin", success=False, payload=json.dumps(request).encode())
        assert failure == {"error": "locked"}
        for path in db.parent.glob("history.db*"):
            assert marker.encode() not in path.read_bytes()

    def check_clients():
        with ThreadPoolExecutor(max_workers=2) as clients:
            first, second = clients.map(cli, ["status", "status"])
        assert first == second and not first["locked"] and not first["configured"]
        assert first["sequence"] == 0
        assert not any(first[key] for key in ("map", "mns", "pbap", "ancs"))
        return first

    with running(env, "dbus-daemon", "--nofork", f"--config-file={config}") as daemon:
        wait_for(daemon, bus.exists)
        with running(env, binaries / "tuxtd") as service:
            wait_for(service, socket.exists)
            check_locked()
            cli("setup", success=False)
            assert not db.exists()
        with running(env, "gnome-keyring-daemon", "--foreground", "--unlock",
                     "--components=secrets", f"--control-directory={control}",
                     secret=secrets.token_hex(32).encode()) as ring:
            def ready():
                check = subprocess.run([
                    "dbus-send", "--session", "--print-reply",
                    "--dest=org.freedesktop.DBus", "/org/freedesktop/DBus",
                    "org.freedesktop.DBus.NameHasOwner", "string:org.freedesktop.secrets"
                ], env=env, capture_output=True, timeout=2)
                return b"boolean true" in check.stdout
            wait_for(ring, ready)
            with running(env, binaries / "tuxtd") as service:
                wait_for(service, socket.exists)
                assert not cli("setup")["locked"]
                initial = check_clients()
                assert db.stat().st_mode & 0o777 == 0o600
                assert not db.read_bytes().startswith(b"SQLite format 3")
                assert cli("setup", success=False)["error"] == "conflict"
            with running(env, binaries / "tuxtd") as service:
                wait_for(service, socket.exists)
                assert check_clients() == initial
                assert not cli("unlock")["locked"]
                ring.terminate()
                ring.wait(timeout=5)
                check_locked()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as directory:
        test_desktop(Path(directory))
    print("Isolated desktop smoke test passed")
