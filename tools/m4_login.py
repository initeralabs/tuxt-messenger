# SPDX-License-Identifier: MPL-2.0
"""Synthetic startup, restart and cold login probe for tools/m4-login.bash."""
import json
import os
from pathlib import Path
import pwd
import secrets
import subprocess
import sys
import time
from contextlib import ExitStack

unit = "tuxtd.service"
home = Path("/home/tuxt-m4-check")
runtime = Path("/run/user") / str(os.getuid())
source = Path("/usr/lib/systemd/user") / unit
config = home / ".config/systemd/user"
link = config / "default.target.wants" / unit
guard = config / "tuxtd.service.d/90-offline.conf"
secret = home / ".fixture"
isolation = """[Service]
RestrictAddressFamilies=
RestrictAddressFamilies=AF_UNIX
Environment=DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/tuxt-m4-no-system-bus
Environment=TUXT_NOTIFICATIONS=off
"""
stage = "account"


def require(ok):
    if not ok:
        raise RuntimeError


def preflight():
    # default.target starts before the session probe can inspect the unit.
    require(not runtime.exists() and not guard.is_symlink() and guard.read_text() == isolation)
    require(not link.is_symlink() or link.readlink() == source)


def run(*cmd, data=b""):
    return subprocess.run(cmd, input=data, capture_output=True, timeout=45, check=True).stdout.strip()


def ctl(*args):
    return run("systemctl", "--user", *args)


def prop(key):
    return ctl("show", unit, "--value", "-p", key)


def cli(verb, *args, data=b""):
    require(verb in {"status", "setup", "save-device", "select-device", "update-draft",
                     "draft", "outbox", "unlock"})
    return json.loads(run("/usr/bin/tuxt", verb, *args, data=data))


def ready():
    for _ in range(200):
        if (runtime/"tuxt/tuxt.sock").is_socket() and prop("ActiveState") == b"active":
            pid = int(prop("MainPID"))
            require(pid > 1 and Path(f"/proc/{pid}/exe").samefile("/usr/bin/tuxtd"))
            return pid
        time.sleep(.1)
    raise TimeoutError


def main(mode, stack):
    global stage
    user = pwd.getpwuid(os.getuid())
    require(user.pw_name == home.name and Path.home() == home)
    if mode == "--graphical-preflight":
        require(user.pw_shell == "/usr/bin/bash" and user.pw_gecos == "Tuxt graphical M4 check")
        require(link.is_symlink())
        return preflight()
    require(user.pw_shell == "/usr/bin/nologin" and user.pw_gecos == "Tuxt temporary M4 check")
    os.umask(0o077)
    if mode == "--preflight":
        return preflight()
    if mode == "--prepare":
        require(not any(home.iterdir()) and not runtime.exists())
        guard.parent.mkdir(parents=True)
        guard.write_text(isolation)
        secret.write_text(secrets.token_hex(32))
        link.parent.mkdir()
        require("WantedBy=default.target" in source.read_text().splitlines())
        link.symlink_to(source)
        print("offline_login_prepared")
        return
    require(mode in ("--first", "--second", "--disabled") and guard.read_text() == isolation)
    stage = "login"
    require(os.environ.get("XDG_SESSION_ID") and Path(os.environ["XDG_RUNTIME_DIR"]) == runtime)
    ctl("is-active", "default.target")
    require(prop("FragmentPath").decode() == str(source))
    require(prop("DropInPaths").decode().split() == [str(guard)])
    require(prop("RestrictAddressFamilies") == b"AF_UNIX")
    if mode == "--disabled":
        require(not link.is_symlink() and prop("ActiveState") == b"inactive"
                and prop("MainPID") == b"0" and not (runtime/"tuxt/tuxt.sock").exists())
        print("disabled_login=inactive")
        return
    stage = "autostart"
    require(ctl("is-enabled", unit) == b"enabled")
    first = ready()
    require(prop("NRestarts") == b"0")
    print("automatic_start=pass", flush=True)
    stage = "keyring"
    # A noninteractive login has no PAM password. Run a single foreground
    # keyring in this test account instead of racing socket activation.
    ctl("stop", "gnome-keyring-daemon.socket", "gnome-keyring-daemon.service")
    control = runtime / "fixture-keyring"
    control.mkdir(mode=0o700)
    helper = stack.enter_context(subprocess.Popen(
        ["gnome-keyring-daemon", "--foreground", "--unlock", "--components=secrets",
         f"--control-directory={control}"], stdin=subprocess.PIPE,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    stack.callback(helper.terminate)
    helper.stdin.write(secret.read_bytes())
    helper.stdin.close()
    stage = "keyring_owner"
    for _ in range(100):
        require(helper.poll() is None)
        owner = run("dbus-send", "--session", "--print-reply", "--dest=org.freedesktop.DBus",
                    "/org/freedesktop/DBus", "org.freedesktop.DBus.NameHasOwner",
                    "string:org.freedesktop.secrets")
        if b"boolean true" not in owner:
            time.sleep(.1)
            continue
        stage = "keyring_collection"
        result = subprocess.run(
            ["dbus-send", "--session", "--print-reply", "--dest=org.freedesktop.secrets",
            "/org/freedesktop/secrets/collection/login", "org.freedesktop.DBus.Properties.Get",
            "string:org.freedesktop.Secret.Collection", "string:Locked"],
            capture_output=True, timeout=3)
        if result.returncode == 0 and b"boolean false" in result.stdout:
            break
        time.sleep(.1)
    else:
        raise TimeoutError
    address = "login@example.invalid"
    text = "Synthetic offline draft"
    stage = "history"
    if mode == "--first":
        require(cli("status")["locked"] and not cli("setup")["locked"])
        device = cli("save-device", data=secrets.token_bytes(6).hex(":").encode())
        revision = cli("select-device", "--revision", "0", data=device["device_id"].encode())["revision"]
        edit = dict(recipient=address, text=text, revision=revision, draft_revision=0)
        require(cli("update-draft", "--stdin", data=json.dumps(edit).encode())["draft_revision"] == 1)
    elif cli("status")["locked"]:
        require(not cli("unlock")["locked"])

    def verify():
        status = cli("status")
        require(not status["locked"] and status["paused"] and not status["map"])
        rev = str(status["revision"])
        draft = cli("draft", "--revision", rev, data=address.encode())
        require(draft["text"] == text and draft["draft_revision"] == 1)
        require(not cli("outbox", "--revision", rev)["rows"])
        return rev

    revision = verify()
    if mode == "--first":
        stage = "restart"
        ctl("restart", unit)
        require(ready() != first and verify() == revision)
        print("restart=pass")
    else:
        stage = "disable"
        ctl("disable", "--now", unit)
        require(not link.is_symlink() and prop("ActiveState") == b"inactive")
        print("cold_reopen_and_disable=pass")
    print("draft=preserved paused_outbox=empty")


if __name__ == "__main__":
    try:
        with ExitStack() as stack:
            main(sys.argv[1], stack)
    except Exception:
        print(f"login_check={stage}_incomplete")
        sys.exit(1)
