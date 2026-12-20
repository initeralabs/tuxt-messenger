# SPDX-License-Identifier: MPL-2.0
"""Synthetic Wayland login checks. Never run against the operator's home."""
import getpass
import json
import os
from pathlib import Path
import pwd
import re
import secrets
import subprocess
import sys
import tempfile
import time
import warnings

sys.path.insert(0, str(Path(__file__).resolve().parent))
from desktop import running, wait_for
from m4_login import isolation

home = Path("/home/tuxt-m4-check")
config = home / ".config/systemd/user"
guard = config / "tuxtd.service.d/90-offline.conf"
fixture = home / ".synthetic-draft"
stage = "identity"


def require(ok):
    if not ok:
        raise RuntimeError


def command(*args, data=b"", env=None):
    return subprocess.run(args, input=data, env=env, capture_output=True,
                          timeout=12, check=True).stdout.strip()


def cli(verb, *args, data=b""):
    require(verb in {"status", "setup", "save-device", "select-device", "update-draft", "draft", "outbox"})
    return json.loads(command("/usr/bin/tuxt", verb, *args, data=data))


def unlocked():
    # Query the bus first. A Properties.Get to an unclaimed name could
    # auto-start a competing keyring before the seeded one has registered.
    owner = command("dbus-send", "--session", "--print-reply", "--dest=org.freedesktop.DBus",
                    "/org/freedesktop/DBus", "org.freedesktop.DBus.NameHasOwner",
                    "string:org.freedesktop.secrets")
    if b"boolean true" not in owner:
        return False
    result = subprocess.run(["dbus-send", "--session", "--print-reply", "--dest=org.freedesktop.secrets",
                             "/org/freedesktop/secrets/collection/login", "org.freedesktop.DBus.Properties.Get",
                             "string:org.freedesktop.Secret.Collection", "string:Locked"],
                            capture_output=True, timeout=3)
    return result.returncode == 0 and b"boolean false" in result.stdout


def seed(root):
    global stage
    stage = "prepare"
    require(not fixture.exists() and not (home/".local/share/tuxt").exists()
            and not guard.exists() and not (home/".bash_profile").exists())
    require(sys.stdin.isatty())
    os.environ.update(XDG_RUNTIME_DIR=str(root), GNOME_KEYRING_CONTROL=str(root/"keyring"))
    (root/"keyring").mkdir(mode=0o700)
    stage = "password"
    warnings.simplefilter("error", getpass.GetPassWarning)
    password = getpass.getpass("New disposable login keyring password: ")
    require(password and password == getpass.getpass("Repeat disposable keyring password: "))
    stage = "keyring_owner"
    with running(dict(os.environ), "gnome-keyring-daemon", "--foreground", "--unlock",
                 "--components=secrets", f"--control-directory={root}/keyring",
                 secret=password.encode()) as ring:
        del password
        wait_for(ring, unlocked)
        stage = "keyring_file"
        require((home/".local/share/keyrings/login.keyring").is_file())
        stage = "seed"
        with running(dict(os.environ), "/usr/bin/tuxtd") as app:
            wait_for(app, (root/"tuxt/tuxt.sock").is_socket)
            require(not cli("setup")["locked"])
            device = cli("save-device", data=secrets.token_bytes(6).hex(":").encode())
            rev = cli("select-device", "--revision", "0", data=device["device_id"].encode())["revision"]
            edit = dict(recipient=secrets.token_hex(8)+"@example.invalid", text=secrets.token_hex(16),
                        revision=rev, draft_revision=0)
            require(cli("update-draft", "--stdin", data=json.dumps(edit).encode())["draft_revision"] == 1)
            require(cli("status")["paused"] and not cli("outbox", "--revision", str(rev))["rows"])
            fixture.write_text(json.dumps(edit))
    require(app.returncode == 0)
    guard.parent.mkdir(mode=0o700, parents=True)
    guard.write_text(isolation)
    link = config/"default.target.wants/tuxtd.service"
    link.parent.mkdir()
    link.symlink_to("/usr/lib/systemd/user/tuxtd.service")
    (home/".bash_profile").write_text("exec /usr/bin/python3 -I -B /home/tuxt-m4-check/m4_graphical.py check\n")
    print("synthetic_login_ready", flush=True)


def check(root):
    global stage
    stage = "session"
    runtime = Path("/run/user")/str(os.getuid())
    require(os.environ.get("XDG_SESSION_TYPE") == "wayland" and Path(os.environ["XDG_RUNTIME_DIR"]) == runtime)
    require(guard.read_text() == isolation)
    os.environ["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path={runtime}/bus"
    stage = "autostart"
    for _ in range(200):
        if (runtime/"tuxt/tuxt.sock").is_socket():
            break
        time.sleep(.1)
    require(command("systemctl", "--user", "is-active", "tuxtd.service") == b"active")
    require(command("systemctl", "--user", "show", "-p", "RestrictAddressFamilies", "--value",
                    "tuxtd.service") == b"AF_UNIX")
    stage = "automatic_keyring"
    for _ in range(100):
        if unlocked():
            break
        time.sleep(.1)
    else:
        raise TimeoutError
    print("automatic_keyring=pass", flush=True)
    stage = "automatic_history"
    status = cli("status")
    require(not status["locked"] and status["paused"] and not status["map"])
    edit = json.loads(fixture.read_text())
    revision = str(edit["revision"])
    require(cli("draft", "--revision", revision, data=edit["recipient"].encode())["text"] == edit["text"])
    require(not cli("outbox", "--revision", revision)["rows"])
    print("automatic_history=pass paused_outbox=empty", flush=True)
    stage = "wayland"
    env = dict(os.environ, WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_LIBINPUT_NO_DEVICES="1",
               GDK_BACKEND="wayland", GSK_RENDERER="cairo", GSETTINGS_BACKEND="memory",
               GTK_A11Y="atspi", AT_SPI_BUS_ADDRESS=f"unix:path={root}/access")
    sway = root/"sway.conf"
    sway.write_text("output * mode 1200x800\nxwayland disable\n")
    with running(env, "sway", "-c", sway) as compositor:
        wait_for(compositor, lambda: any(p.is_socket() for p in runtime.glob("wayland-*")))
        env["WAYLAND_DISPLAY"] = next(p.name for p in runtime.glob("wayland-*") if p.is_socket())
        stage = "accessibility"
        with running(env, "dbus-daemon", "--session", "--nofork", "--address="+env["AT_SPI_BUS_ADDRESS"]) as bus:
            wait_for(bus, (root/"access").is_socket)
            with running(env, "/usr/lib/at-spi2-registryd") as reg, running(env, "/usr/bin/tuxt-gui") as app:
                for step in ("open", "draft"):
                    stage = "gtk_"+step
                    for _ in range(45):
                        require(app.poll() is None and reg.poll() is None)
                        result = subprocess.run(["/usr/bin/python3", "-I", "-B", "-c",
                            "import runpy,sys;runpy.run_path('gui_desktop.py')['probe'](int(sys.argv[1]),sys.argv[2])",
                            str(app.pid), step], env=env, cwd=home, capture_output=True,
                            input=json.dumps([edit["recipient"], edit["text"]]).encode(), timeout=5)
                        if result.returncode == 0 and result.stdout.strip() == b"ok":
                            break
                        time.sleep(.2)
                    else:
                        raise TimeoutError


def main():
    user = pwd.getpwuid(os.getuid())
    require(user.pw_name == home.name and user.pw_gecos == "Tuxt graphical M4 check"
            and user.pw_shell == "/usr/bin/bash" and Path.home() == home)
    os.umask(0o077)
    os.environ["DBUS_SYSTEM_BUS_ADDRESS"] = "unix:path=/run/tuxt-m4-no-system-bus"
    with tempfile.TemporaryDirectory(dir="/tmp") as d:
        {"seed": seed, "check": check}[sys.argv[1]](Path(d))
    if sys.argv[1] == "check":
        nonce, = re.findall(r"^# tuxt-run ([0-9a-f]{48})$", Path("/etc/pam.d/login").read_text(), re.M)
        (home / f".m4-complete-{nonce}").touch(exist_ok=False)
        print("headless_wayland_draft=pass", flush=True)


if __name__ == "__main__":
    try:
        main()
    except Exception:
        print(f"graphical_login={stage}_incomplete", flush=True)
        sys.exit(1)
