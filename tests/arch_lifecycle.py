# SPDX-License-Identifier: MPL-2.0
"""Exercise locally built split archives in an empty temporary pacman root."""
import argparse
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile


NAMES = {"tuxt-daemon", "tuxt-cli"}


def pair_version(output):
    rows = [line.split() for line in output.splitlines()]
    if (len(rows) != 2 or any(len(row) != 2 for row in rows)
            or {name for name, _ in rows} != NAMES or rows[0][1] != rows[1][1]):
        raise ValueError("Expected one daemon and one CLI with identical package versions")
    return rows[0][1]


def require_upgrade(previous, current):
    result = subprocess.check_output(["vercmp", previous, current], text=True, timeout=5)
    if int(result) >= 0:
        raise ValueError("The previous pair must be strictly older than the current pair")


def verify_unit(directory, unit, daemon):
    # Verify the installed command in the disposable root without starting a manager.
    directory.mkdir(mode=0o700)
    staged = directory / unit.name
    contents = unit.read_text()
    command = "ExecStart=/usr/bin/tuxtd"
    assert contents.splitlines().count(command) == 1
    staged.write_text(contents.replace(command, f"ExecStart={daemon}"))
    env = dict(HOME=str(directory), XDG_RUNTIME_DIR=str(directory), PATH="/usr/bin:/bin",
               SYSTEMD_UNIT_PATH=f"{directory}:/usr/lib/systemd/user")
    subprocess.run(["systemd-analyze", "--user", "--generators=no", "--man=no", "verify", staged],
                   check=True, env=env, cwd=directory, timeout=15)


def check(packages, previous=None, *, from_m2=False, gui=None, rollback=False):
    if rollback and (from_m2 or not previous):
        raise ValueError("Rollback requires --previous and the same schema")
    if os.getuid() == 0 or not __debug__:
        raise SystemExit("Run unprivileged with Python assertions enabled")
    with tempfile.TemporaryDirectory(dir="/tmp") as directory:
        root = Path(directory)
        for subdir in ("var/lib/pacman", "var/log", "etc", "hooks", "cache", "home"):
            (root / subdir).mkdir(parents=True)
        config = root / "pacman.conf"
        config.write_text("[options]\nArchitecture = auto\nLocalFileSigLevel = Optional\n")
        base = ["fakeroot", "pacman", "--root", directory, "--config", str(config),
                "--dbpath", str(root / "var/lib/pacman"), "--logfile", str(root / "var/log/pacman.log"),
                "--cachedir", str(root / "cache"), "--hookdir", str(root / "hooks")]
        args = [*base, "--noconfirm", "--noscriptlet", "--nodeps", "--nodeps"]
        link = root / "etc/systemd/user/default.target.wants/tuxtd.service"
        unit = root / "usr/lib/systemd/user/tuxtd.service"
        binaries = [root / "usr/bin" / name for name in ("tuxtd", "tuxt", "tuxt-setup")]

        # Check the payload actually installed by pacman. Staging tests alone
        # cannot catch a stale archive or a dropped notice after packaging.
        repo = Path(__file__).resolve().parents[1]
        notices = root / "expected"
        subprocess.run([sys.executable, "-I", "-B", repo / "tests/attribution.py",
                        "--strict", "--output", notices], cwd=repo, check=True, timeout=120)
        licenses = root / "usr/share/licenses"
        expected = {
            unit: repo / "packaging/systemd/tuxtd.service",
            root / "usr/bin/tuxt-setup": repo / "packaging/arch/tuxt-setup",
            root / "usr/share/doc/tuxt-daemon/arch.md": repo / "docs/development/arch.md",
            licenses / "tuxt-daemon/SQLCipher.LICENSE": repo / "packaging/arch/SQLCipher.LICENSE",
        }
        for package, binary in (("tuxt-cli", "tuxt"), ("tuxt-daemon", "tuxtd")):
            expected[licenses / package / "LICENSE"] = repo / "LICENSE"
            expected[licenses / package / "THIRD-PARTY.txt"] = notices / f"{binary}.txt"

        def query(*options):
            return subprocess.check_output([*base, *options], cwd=root, text=True, timeout=30)

        def install(files, version, enabled):
            subprocess.run([*args, "-U", *files], check=True, cwd=root, timeout=60)
            assert pair_version(query("-Q")) == version
            assert all(path.is_file() and os.access(path, os.X_OK) for path in binaries)
            assert unit.is_file() and link.is_symlink() == enabled
            if version == current:
                for installed, source in expected.items():
                    assert installed.read_bytes() == source.read_bytes(), installed.relative_to(root)

        def service(action):
            subprocess.run(["systemctl", "--root", directory, "--global", action, "tuxtd.service"],
                           cwd=root, check=True, timeout=10)
            assert link.is_symlink() == (action == "enable")

        desktop = runpy.run_path(str(Path(__file__).with_name("desktop.py")))
        histories = {}

        def exercise(name, upgrade=None, downgrade=None):
            private = root / "home" / name
            private.mkdir(mode=0o700)
            db = desktop["test_desktop"](private, root / "usr/bin", upgrade=upgrade, from_m2=from_m2,
                                        rollback=downgrade)
            data = db.read_bytes()
            assert data and not data.startswith(b"SQLite format 3")
            histories[db] = data

        current = pair_version(query("-Qp", *packages))
        if previous:
            older = pair_version(query("-Qp", *previous))
            require_upgrade(older, current)
            install(previous, older, False)
            service("enable")
            downgrade = (lambda: install(previous, older, True)) if rollback else None
            exercise("upgrade", lambda: install(packages, current, True), downgrade)
            if rollback:
                print("Closed encrypted restore and package rollback passed", flush=True)
            print(f"Verified split package upgrade {older} -> {current}", flush=True)
        else:
            install(packages, current, False)
            service("enable")
        verify_unit(root / "verify", unit, root / "usr/bin/tuxtd")
        exercise("current")
        install(packages, current, True)
        for db, data in histories.items():
            assert db.read_bytes() == data
        if gui:
            assert query("-Qp", gui).split() == ["tuxt-gui", current]
            gui_binary = root / "usr/bin/tuxt-gui"
            artifacts = {
                licenses / "tuxt-gui/LICENSE": repo / "LICENSE",
                licenses / "tuxt-gui/THIRD-PARTY.txt": notices / "tuxt-gui.txt",
            }
            for folder, suffix in (("applications", "desktop"), ("dbus-1/services", "service"),
                                   ("icons/hicolor/scalable/apps", "svg")):
                name = f"org.tuxt.Messenger.{suffix}"
                artifacts[root / "usr/share" / folder / name] = repo / "packaging/desktop" / name
            for _ in range(2):
                subprocess.run([*args, "-U", gui], check=True, cwd=root, timeout=60)
                assert os.access(gui_binary, os.X_OK)
                for installed, source in artifacts.items():
                    assert installed.read_bytes() == source.read_bytes()
            # Exercise a GUI-only installation on the isolated display.
            subprocess.run([*args, "-R", "tuxt-cli"], check=True, cwd=root, timeout=60)
            assert not (root / "usr/bin/tuxt").exists()
            subprocess.run([sys.executable, "-I", "-B", repo / "tests/gui.py", gui_binary],
                           cwd=root, check=True, timeout=45)
            subprocess.run([*args, "-R", "tuxt-gui"], check=True, cwd=root, timeout=60)
            assert all(not path.exists() for path in [gui_binary, *artifacts])
            install(packages, current, True)
        service("disable")
        subprocess.run([*args, "-R", *sorted(NAMES)], check=True, cwd=root, timeout=60)
        for db, data in histories.items():
            assert db.read_bytes() == data
        assert all(not path.exists() for path in [*binaries, *expected])
        assert not link.is_symlink()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("packages", nargs=2, type=Path, metavar="CURRENT")
    parser.add_argument("--gui", type=Path, help="Matching GUI archive for isolated launch and removal")
    previous = parser.add_mutually_exclusive_group()
    previous.add_argument("--previous-m2", nargs=2, type=Path, metavar="M2")
    previous.add_argument("--previous", nargs=2, type=Path, metavar="OLDER")
    parser.add_argument("--rollback", action="store_true",
                        help="Restore a closed encrypted backup with the previous same-schema pair")
    options = parser.parse_args()
    check([p.resolve(strict=True) for p in options.packages],
          [p.resolve(strict=True) for p in options.previous or options.previous_m2 or []],
          from_m2=bool(options.previous_m2), rollback=options.rollback,
          gui=options.gui.resolve(strict=True) if options.gui else None)
    print("Disposable Arch package lifecycle passed")
