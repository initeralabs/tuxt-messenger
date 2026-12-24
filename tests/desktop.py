# SPDX-License-Identifier: MPL-2.0
"""Isolated Linux smoke test for the built CLI, daemon and Secret Service."""

import json
import os
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path
import secrets
import select
import shutil
import subprocess
import tempfile
import time


@contextmanager
def running(env, *args, secret=None, capture=False, drain=10):
    output = subprocess.PIPE if capture else subprocess.DEVNULL
    child = subprocess.Popen(args, env=env, stdin=subprocess.PIPE,
                             stdout=output, stderr=output)
    try:
        if secret:
            child.stdin.write(secret)
        child.stdin.close()
        yield child
    finally:
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=drain)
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


def test_desktop(root, binaries=Path("target/debug"), *, upgrade=None, from_m2=False, rollback=None):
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
    binaries = binaries.resolve()

    reader = root / "reader"
    grant = db.parent / "integration"

    def cli(command, *args, success=True, payload=b"", binary=binaries / "tuxt"):
        result = subprocess.run([binary, command, *args], env=env, timeout=15,
                                input=payload, capture_output=True)
        if (result.returncode == 0) != success:
            raise RuntimeError(f"Unexpected result for {command}")
        if not success and result.stdout:
            raise RuntimeError("Unexpected output on failure")
        return json.loads(result.stdout if success else result.stderr)

    def check_read():
        assert cli("status", binary=reader) == cli("status")
        for command in ("watch", "unlock"):
            assert cli(command, binary=reader, success=False)["error"] == "forbidden"
        # Deliberately test send admission before any route exists.
        assert not cli("status")["configured"]
        request = dict(cli("request-id"), recipient="test@example.invalid", text=secrets.token_hex(24))
        denied = cli("send", "--stdin", binary=reader, success=False, payload=json.dumps(request).encode())
        assert denied["error"] == "forbidden" and not denied["retry"]
        check_switch()
        assert cli("messages", binary=reader) == cli("messages")
        # Editing the existing file invalidates the grant until restart.
        grant.write_text(f"watch {reader}\n")
        cli("status", binary=reader, success=False)

    def check_watch():
        page = cli("messages", binary=reader)
        # Start at the current selection's replay floor or later. Stay paused.
        assert cli("status")["paused"]
        intent = dict(cli("request-id"), recipient="test@example.invalid",
                      text=secrets.token_hex(24), revision=page["revision"], consent=True)
        saved = cli("queue", "--stdin", payload=json.dumps(intent).encode())
        assert saved["status"] == "queued"
        message = saved["message_id"]
        with running(env, reader, "watch", "--after", str(page["sequence"]),
                     "--revision", str(page["revision"]), capture=True) as watcher:
            assert select.select([watcher.stdout], [], [], 15)[0]
            event = json.loads(os.read(watcher.stdout.fileno(), 4096))
            assert event["sequence"] == page["sequence"] + 1 and event["message_id"] == message
            grant.unlink()
            cli("status", binary=reader, success=False)
            # Wake the existing watch with a local change to the queued item.
            cli("cancel", payload=message.encode())
            watcher.wait(timeout=15)
            out, err = watcher.stdout.read(), watcher.stderr.read()
            assert watcher.returncode == 1 and not out and json.loads(err)["error"] == "forbidden"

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

    def save():
        return cli("save-device", payload=secrets.token_bytes(6).hex(":").encode())["device_id"]

    def select_device(device, rev):
        return cli("select-device", "--revision", str(rev), payload=device.encode())["revision"]

    def check_m2_upgrade():
        # M2 cannot bind without live Bluetooth. Upgrade a genuine unpaired
        # store and create the first route and draft only after migration.
        with running(env, binaries / "tuxtd") as service:
            wait_for(service, socket.exists)
            assert not cli("setup")["locked"]
            assert "revision" not in check_clients()
        assert service.returncode == 0 and not socket.exists()
        encrypted = db.read_bytes()
        assert encrypted and not encrypted.startswith(b"SQLite format 3")
        upgrade()
        assert db.read_bytes() == encrypted

        address = secrets.token_hex(8) + "@example.invalid"
        marker = secrets.token_hex(24)
        with running(env, binaries / "tuxtd") as service:
            wait_for(service, socket.exists)
            check_clients()
            assert cli("devices") == dict(revision=0, devices=[])
            assert cli("setup", success=False)["error"] == "conflict"
            device = save()
            revision = select_device(device, 0)
            assert revision > 0 and cli("status")["paused"]
            edit = dict(recipient=address, text=marker, revision=revision, draft_revision=0)
            assert cli("update-draft", "--stdin", payload=json.dumps(edit).encode())["draft_revision"] == 1
        assert service.returncode == 0 and not socket.exists()
        migrated = db.read_bytes()
        assert migrated and migrated != encrypted and marker.encode() not in migrated
        with running(env, binaries / "tuxtd") as service:
            wait_for(service, socket.exists)
            status = cli("status")
            assert not status["locked"] and status["paused"] and not status["map"]
            assert cli("devices") == dict(revision=revision, devices=[dict(device_id=device, selected=True)])
            draft = cli("draft", "--revision", str(revision), payload=address.encode())
            assert draft["draft_revision"] == 1 and draft["text"] == marker
            page = cli("outbox", "--revision", str(revision))
            assert page["rows"] == [] and not page["truncated"]
        assert service.returncode == 0

    def check_upgrade():
        # Only the disposable session bus and keyring span both installations.
        address = secrets.token_hex(8) + "@example.invalid"
        draft, body = secrets.token_hex(24), secrets.token_hex(24)
        with running(env, binaries / "tuxtd") as service:
            wait_for(service, socket.exists)
            assert not cli("setup")["locked"]
            device = save()
            revision = select_device(device, 0)
            assert cli("status")["paused"]
            edit = dict(recipient=address, text=draft, revision=revision, draft_revision=0)
            assert cli("update-draft", "--stdin", payload=json.dumps(edit).encode())["draft_revision"] == 1
            intent = dict(cli("request-id"), recipient=address, text=body, revision=revision, consent=True)
            saved = cli("queue", "--stdin", payload=json.dumps(intent).encode())
            assert saved["status"] == "queued"
            snapshot = cli("messages")
            assert len(snapshot["rows"]) == 1 and snapshot["rows"][0]["text"] == body
        assert service.returncode == 0 and not socket.exists()
        encrypted = db.read_bytes()
        assert encrypted and not encrypted.startswith(b"SQLite format 3")
        assert draft.encode() not in encrypted and body.encode() not in encrypted

        def check_saved(mutate=False):
            with running(env, binaries / "tuxtd") as service:
                wait_for(service, socket.exists)
                status = cli("status")
                assert not status["locked"] and status["paused"] and not status["map"]
                assert cli("devices") == dict(revision=revision, devices=[dict(device_id=device, selected=True)])
                loaded = cli("draft", "--revision", str(revision), payload=address.encode())
                assert loaded["draft_revision"] == 1 and loaded["text"] == draft
                receipt = cli("receipt", "--revision", str(revision), payload=intent["client_request_id"].encode())
                assert receipt == dict(saved, held=False, revision=revision)
                page = cli("messages")
                assert page["sequence"] == snapshot["sequence"] and len(page["rows"]) == 1
                row = page["rows"][0]
                assert row["message_id"] == saved["message_id"] and row["status"] == "queued"
                assert row["text"] == body and row["address"] == address
                if mutate:
                    changed = dict(edit, text=secrets.token_hex(24), draft_revision=1)
                    assert cli("update-draft", "--stdin", payload=json.dumps(changed).encode())["draft_revision"] == 2
            assert service.returncode == 0 and not socket.exists()

        def closed_copy(destination):
            assert not socket.exists() and set(db.parent.glob("history.db*")) == {db}
            assert db.stat().st_mode & 0o777 == 0o600 and not destination.exists()
            shutil.copy2(db, destination)
            assert destination.read_bytes() == db.read_bytes()
            assert destination.stat().st_mode & 0o777 == 0o600

        backup = root / "before-upgrade.db"
        if rollback:
            closed_copy(backup)
        upgrade()
        assert db.read_bytes() == encrypted
        check_saved(mutate=bool(rollback))
        if rollback:
            # Retain both versions. Never open the new DB with an old binary.
            closed_copy(root / "after-upgrade.db")
            assert db.read_bytes() != encrypted
            rollback()
            restored = db.with_suffix(".restored")
            shutil.copy2(backup, restored)
            assert restored.read_bytes() == encrypted
            restored.replace(db)
            check_saved()
            upgrade()
            check_saved()

    def check_switch():
        # No system bus. Both routes remain paused throughout this check.
        first, second = save(), save()
        assert first != second and not cli("status")["configured"]
        one = select_device(first, 0)
        assert cli("status")["paused"]
        address = secrets.token_hex(8) + "@example.invalid"
        marker = secrets.token_hex(24)
        edit = dict(recipient=address, text=marker, revision=one, draft_revision=0)
        assert cli("update-draft", "--stdin", payload=json.dumps(edit).encode())["draft_revision"] == 1
        intent = dict(cli("request-id"), recipient=address, text=marker, revision=one, consent=True)
        saved = cli("queue", "--stdin", payload=json.dumps(intent).encode())
        assert saved["status"] == "queued"
        def receipt(revision, success=True, binary=binaries / "tuxt"):
            return cli("receipt", "--revision", str(revision), success=success,
                       payload=intent["client_request_id"].encode(), binary=binary)

        assert receipt(one) == dict(saved, held=False, revision=one)
        page = cli("outbox", "--revision", str(one))
        assert page["rows"] == cli("messages")["rows"] and not page["truncated"]
        assert not cli("outbox", "--revision", str(one), "--offset", "1",
                       "--sequence", str(page["sequence"]))["rows"]
        assert cli("outbox", "--revision", str(one), success=False, binary=reader)["error"] == "forbidden"
        assert receipt(one, False, reader)["error"] == "forbidden"
        two = select_device(second, one)
        assert receipt(one, False)["error"] == "expired"
        assert receipt(two, False)["error"] == "not_found"
        assert not cli("outbox", "--revision", str(two))["rows"]
        assert cli("outbox", "--revision", str(one), success=False)["error"] == "expired"
        assert not cli("messages")["rows"]
        assert cli("draft", "--revision", str(two), payload=address.encode())["text"] is None
        assert cli("update-draft", "--stdin", success=False, payload=json.dumps(edit).encode())["error"] == "expired"
        three = select_device(first, two)
        assert receipt(three) == dict(saved, held=True, revision=three)
        assert cli("outbox", "--revision", str(three))["rows"][0]["held"]
        assert cli("draft", "--revision", str(three), payload=address.encode())["text"] == marker
        rows = cli("messages")["rows"]
        assert len(rows) == 1 and rows[0]["held"] and rows[0]["message_id"] == saved["message_id"]
        for path in db.parent.glob("history.db*"):
            assert marker.encode() not in path.read_bytes()

    with running(env, "dbus-daemon", "--nofork", f"--config-file={config}") as daemon:
        wait_for(daemon, bus.exists)
        if upgrade is None:
            shutil.copyfile(binaries / "tuxt", reader)
            reader.chmod(0o700)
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
            if upgrade is not None:
                if from_m2:
                    check_m2_upgrade()
                else:
                    check_upgrade()
                return db
            with running(env, binaries / "tuxtd") as service:
                wait_for(service, socket.exists)
                assert not cli("setup")["locked"]
                initial = check_clients()
                cli("status", binary=reader, success=False)
                grant.touch(mode=0o600)
                grant.write_text(f"read {reader}\n")
                cli("status", binary=reader, success=False)
                assert db.stat().st_mode & 0o777 == 0o600
                assert not db.read_bytes().startswith(b"SQLite format 3")
                assert cli("setup", success=False)["error"] == "conflict"
            with running(env, binaries / "tuxtd") as service:
                wait_for(service, socket.exists)
                assert check_clients() == initial
                assert not cli("unlock")["locked"]
                check_read()
            with running(env, binaries / "tuxtd") as service:
                wait_for(service, socket.exists)
                check_watch()
                ring.terminate()
                ring.wait(timeout=5)
                check_locked()
    return db


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as directory:
        test_desktop(Path(directory))
    print("Isolated desktop smoke test passed")
