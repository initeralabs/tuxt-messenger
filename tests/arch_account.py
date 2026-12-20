# SPDX-License-Identifier: MPL-2.0
"""Exercise trusted local Arch builds in a disposable offline account."""
import argparse
import json
import os
from pathlib import Path
import re
import runpy
import secrets
import shutil
import subprocess
import sys
import tempfile

UID = 14001
HOME = Path("/home/preview")
TESTS = Path(__file__).resolve().parent
NAMES = ["tuxt-daemon", "tuxt-cli", "tuxt-gui"]


def account(step):
    assert os.getuid() == UID and Path.home() == HOME
    if step == "clean":
        assert not any(HOME.iterdir())
        runpy.run_path("/tests/gui_desktop.py")["run"](HOME, Path("/usr/bin"))
        return
    if step == "gui":
        runpy.run_path("/tests/gui.py")["run"](Path("/tmp"), "/usr/bin/tuxt-gui")
        return
    if step in ("upgrade", "reopen"):
        runpy.run_path("/tests/gui_desktop.py")["run"](
            Path(os.environ["XDG_RUNTIME_DIR"]), Path("/usr/bin"),
            migration=(HOME, *json.load(sys.stdin)))
        return
    assert step == "seed" and not any(HOME.iterdir())
    helpers = runpy.run_path("/tests/desktop.py")
    running, wait = helpers["running"], helpers["wait_for"]
    runtime = Path("/run/user") / str(UID)
    env = dict(os.environ, DBUS_SESSION_BUS_ADDRESS=f"unix:path={runtime}/bus",
               DBUS_SYSTEM_BUS_ADDRESS="unix:path=/run/absent",
               GNOME_KEYRING_CONTROL=str(runtime/"keyring"))
    (runtime/"keyring").mkdir(mode=0o700)
    password, address, marker = json.load(sys.stdin)

    def cli(*args, payload=b""):
        return json.loads(subprocess.run(["tuxt", *args], input=payload, env=env,
                                         capture_output=True, check=True, timeout=15).stdout)

    with running(env, "dbus-daemon", "--session", "--nofork", "--address="+env["DBUS_SESSION_BUS_ADDRESS"]) as bus:
        wait(bus, (runtime/"bus").exists)
        with running(env, "gnome-keyring-daemon", "--foreground", "--unlock", "--components=secrets",
                     f"--control-directory={runtime}/keyring", secret=password.encode()) as keyring:
            def ready():
                return b"boolean true" in subprocess.check_output([
                    "dbus-send", "--session", "--print-reply", "--dest=org.freedesktop.DBus",
                    "/org/freedesktop/DBus", "org.freedesktop.DBus.NameHasOwner",
                    "string:org.freedesktop.secrets"], env=env, timeout=3)
            wait(keyring, ready)
            with running(env, "tuxtd") as daemon:
                wait(daemon, (runtime/"tuxt/tuxt.sock").exists)
                assert not cli("setup")["locked"]
                device = cli("save-device", payload=secrets.token_bytes(6).hex(":").encode())
                rev = cli("select-device", "--revision", "0", payload=device["device_id"].encode())["revision"]
                edit = dict(recipient=address, text=marker, revision=rev, draft_revision=0)
                assert cli("update-draft", "--stdin", payload=json.dumps(edit).encode())["draft_revision"] == 1
                status = cli("status")
                assert status["paused"] and not status["locked"] and not status["map"]
                revision = str(status["revision"])
                assert cli("draft", "--revision", revision, payload=address.encode())["text"] == marker
                assert not cli("outbox", "--revision", revision)["rows"]
            assert daemon.returncode == 0


def namespace(root, packages):
    for directory in ("upper", "work", "etc", "var/log", "var/cache/pacman/pkg", "home", "pkg"):
        (root/directory).mkdir(mode=0o700, parents=True)
    shutil.copytree("/var/lib/pacman/local", root/"var/lib/pacman/local")
    (root/"upper").chmod(0o755)
    # Namespace root cannot copy up directories owned by the host administrator.
    for directory in ("bin", "lib/systemd/user", "share/applications", "share/dbus-1/services",
                      "share/doc", "share/licenses", "share/icons/hicolor/scalable/apps"):
        (root/"upper"/directory).mkdir(mode=0o755, parents=True)
    etc = root/"etc"
    (etc/"fonts").mkdir()
    (etc/"ld.so.cache").touch()
    (etc/"os-release").symlink_to("/usr/lib/os-release")
    (etc/"mtab").symlink_to("/proc/self/mounts")
    (etc/"passwd").write_text(f"root:x:0:0::/root:/bin/bash\npreview:x:{UID}:{UID}::{HOME}:/bin/bash\n")
    (etc/"group").write_text(f"root:x:0:\npreview:x:{UID}:\n")
    (etc/"pacman.conf").write_text("[options]\nArchitecture = auto\nLocalFileSigLevel = Optional\n")
    (etc/"machine-id").write_text(secrets.token_hex(16)+"\n")
    for package in packages:
        shutil.copyfile(package, root/"pkg"/package.name)

    def run(*cmd, user=False, payload=b"", expected_error=None):
        uid = str(UID if user else 0)
        opts = ["bwrap", "--unshare-all", "--die-with-parent", "--new-session",
                "--uid", uid, "--gid", uid, "--clearenv", "--setenv", "PATH", "/usr/bin",
                "--setenv", "LANG", "C.UTF-8", "--setenv", "HOME", str(HOME) if user else "/root",
                "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--tmpfs", "/run",
                "--overlay-src", "/usr", "--overlay", root/"upper", root/"work", "/usr",
                "--symlink", "usr/bin", "/bin", "--symlink", "usr/lib", "/lib",
                "--symlink", "usr/lib", "/lib64", "--ro-bind", etc, "/etc",
                "--ro-bind", "/etc/fonts", "/etc/fonts", "--ro-bind", "/etc/ld.so.cache", "/etc/ld.so.cache"]
        if user:
            opts += ["--remount-ro", "/usr", "--bind", root/"home", HOME,
                     "--perms", "0700", "--dir", f"/run/user/{UID}",
                     "--setenv", "XDG_RUNTIME_DIR", f"/run/user/{UID}",
                     "--ro-bind", TESTS, "/tests", "--chdir", HOME]
        else:
            opts += ["--cap-add", "CAP_SYS_CHROOT", "--bind", root/"var", "/var",
                     "--ro-bind", root/"pkg", "/pkg", "--dir", "/root"]
        result = subprocess.run([*opts, "--", *cmd], capture_output=True, input=payload, timeout=120)
        if expected_error is not None:
            if result.returncode <= 0 or expected_error not in result.stdout + result.stderr:
                raise RuntimeError("Missing expected pacman rejection")
            return
        if not user and any(word in result.stderr for word in (b"error:", b"when extracting")):
            raise RuntimeError("Package transaction reported an extraction or hook failure")
        if result.returncode != 0:
            locations = re.findall(rb'File "/tests/([A-Za-z0-9_]+\.py)", line ([0-9]+)', result.stderr)
            trace = " ".join(f"{name.decode()}:{line.decode()}" for name, line in locations)
            raise RuntimeError(f"Unexpected status {result.returncode} for {cmd[0]} {trace}")
        return result.stdout

    def pacman(*args, **kw):
        return run("pacman", "--noconfirm", *args, **kw)

    # Pacman operates only in the disposable overlay with a private package
    # database. An existing Tuxt installation must not supply test binaries.
    inherited = set(pacman("-Qq").decode().splitlines()) & {
        "tuxt-daemon", "tuxt-cli", "tuxt-gui", "tuxt-tui", "tuxt-messenger"}
    if inherited:
        for package in inherited:
            for subdir in ("share/licenses", "share/doc"):
                if (Path("/usr") / subdir / package).is_dir():
                    (root / "upper" / subdir / package).mkdir(mode=0o755)
        pacman("-R", *sorted(inherited))
    for name in ("tuxt", "tuxt-setup", "tuxt-gui", "tuxt-tui", "tuxtd"):
        run("test", "!", "-e", "/usr/bin/"+name, "-a", "!", "-L", "/usr/bin/"+name)
    return run, pacman


def lifecycle(root, previous, current):
    run, pacman = namespace(root, [*previous, *current])

    def install(files):
        paths = ["/pkg/"+p.name for p in files]
        expected = pacman("-Qp", *paths).decode().splitlines()
        assert sorted(row.split()[0] for row in expected) == sorted(NAMES[:len(files)])
        versions = {row.split()[1] for row in expected}
        assert len(versions) == 1
        pacman("-U", *paths)
        pacman("-Qk", *NAMES[:len(files)])
        assert sorted(pacman("-Q", *NAMES[:len(files)]).decode().splitlines()) == sorted(expected)
        return versions.pop()

    def test(step):
        print(f"Testing {step}", flush=True)
        run("python3", "-I", "-B", "/tests/arch_account.py", "--account", step,
            user=True, payload=json.dumps(fixture).encode())

    def snapshot():
        db, = (root/"home").rglob("history.db")
        data = db.read_bytes()
        assert data and not data.startswith(b"SQLite format 3") and fixture[2].encode() not in data
        return data

    fixture = [secrets.token_hex(32), secrets.token_hex(8)+"@example.invalid", secrets.token_hex(20)]
    # A fresh GUI installation must work without ever installing the CLI.
    if len(current) == 2:
        assert not previous
        pacman("-U", *("/pkg/"+p.name for p in current))
        pacman("-Qk", "tuxt-daemon", "tuxt-gui")
        pacman("-Q", "tuxt-cli", expected_error=b"package 'tuxt-cli' was not found")
        test("gui")
        pacman("-R", "tuxt-gui", "tuxt-daemon")
        for name in ("tuxt-gui", "tuxt-daemon"):
            pacman("-Q", name, expected_error=f"package '{name}' was not found".encode())
        print("Fresh GUI without CLI passed", flush=True)
        return

    if previous:
        older = install(previous)
        test("seed")
        saved = snapshot()
        current_version = install(current)
        assert int(run("vercmp", older, current_version)) < 0
        assert saved == snapshot()
        test("upgrade")
    else:
        install(current)
        test("clean")
    saved = snapshot()
    install(current)
    assert saved == snapshot()
    pacman("-R", "tuxt-daemon", expected_error=b"removing tuxt-daemon breaks dependency 'tuxt-daemon")
    pacman("-Q", *NAMES)
    pacman("-R", "tuxt-cli")
    test("gui")
    pacman("-R", "tuxt-gui", "tuxt-daemon")
    assert saved == snapshot()
    for name in NAMES:
        pacman("-Q", name, expected_error=f"package '{name}' was not found".encode())
    for file in ("bin/tuxt", "bin/tuxt-setup", "bin/tuxt-gui", "bin/tuxtd", "lib/systemd/user/tuxtd.service",
                 "share/applications/org.tuxt.Messenger.desktop", "share/dbus-1/services/org.tuxt.Messenger.service",
                 "share/icons/hicolor/scalable/apps/org.tuxt.Messenger.svg"):
        run("test", "!", "-e", "/usr/"+file, "-a", "!", "-L", "/usr/"+file)
    log = (root/"var/log/pacman.log").read_text()
    for hook in ("30-systemd-daemon-reload-user", "gtk-update-icon-cache", "update-desktop-database"):
        assert hook+".hook" in log
    assert "command failed to execute correctly" not in log
    if previous:
        install(current)
        assert saved == snapshot()
        test("reopen")
        saved = snapshot()
        pacman("-R", *NAMES)
        assert saved == snapshot()
    print("Arch account lifecycle passed", flush=True)


if __name__ == "__main__":
    if not __debug__ or os.getuid() == 0:
        raise SystemExit("Run as an ordinary user with Python assertions enabled")
    if sys.argv[1:2] == ["--account"]:
        account(sys.argv[2])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("current", type=Path, nargs=3)
        parser.add_argument("--previous", type=Path, nargs=2, required=True)
        args = parser.parse_args()
        archives = args.current + args.previous
        if len({p.name for p in archives}) != len(archives):
            parser.error("Each archive must have a distinct filename")
        with tempfile.TemporaryDirectory(dir="/tmp") as directory:
            lifecycle(Path(directory), [], [args.current[0], args.current[2]])
        for previous in ([], args.previous):
            with tempfile.TemporaryDirectory(dir="/tmp") as directory:
                lifecycle(Path(directory), previous, args.current)
