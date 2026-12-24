# SPDX-License-Identifier: MPL-2.0
"""Resolve trusted local Tuxt archives in fresh offline Arch account namespaces."""
import argparse
from itertools import combinations
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile

TESTS = Path(__file__).resolve().parent
ARCH = runpy.run_path(str(TESTS / "arch_account.py"))
FRONTENDS = ("tuxt-cli", "tuxt-gui", "tuxt-tui")
DAEMON = "tuxt-daemon"
META = "tuxt-messenger"
BINARIES = {DAEMON: ["tuxtd"], "tuxt-cli": ["tuxt", "tuxt-setup"],
            "tuxt-gui": ["tuxt-gui"], "tuxt-tui": ["tuxt-tui"]}


def account(packages):
    home = ARCH["HOME"]
    assert Path.home() == home and os.getuid() == ARCH["UID"] and not any(home.iterdir())
    # Toggle login enablement only. No user manager, bus or phone is attached.
    link = home / ".config/systemd/user/default.target.wants/tuxtd.service"
    for action in ("enable", "disable"):
        subprocess.run(["systemctl", "--user", "--no-reload", action, "tuxtd.service"],
                       check=True, capture_output=True, timeout=10)
        assert link.is_symlink() == (action == "enable")
    for package, binaries in BINARIES.items():
        for binary in binaries:
            assert os.access("/usr/bin/" + binary, os.X_OK) == (package in packages)
    if "tuxt-cli" in packages:
        subprocess.run(["tuxt", "--help"], capture_output=True, check=True, timeout=10)
    if "tuxt-gui" in packages:
        runpy.run_path("/tests/gui.py")["run"](Path("/tmp"), "/usr/bin/tuxt-gui")
    if "tuxt-tui" in packages:
        subprocess.run(["python3", "-I", "-B", "/tests/tui.py", "/usr/bin/tuxt-tui"],
                       check=True, timeout=30)
    if set(FRONTENDS) <= set(packages):
        subprocess.run(["python3", "-I", "-B", "/tests/m5_clients.py", "--bin-dir", "/usr/bin"],
                       check=True, timeout=90)
    assert not (Path(os.environ["XDG_RUNTIME_DIR"]) / "tuxt/tuxt.sock").exists()
    assert not link.is_symlink()


def check(root, archives, requested):
    run, pacman = ARCH["namespace"](root, archives)
    # Only this copied set is available to dependency resolution. No host
    # repositories, package downloads, ignored dependencies, or skipped hooks.
    paths = [root / "pkg" / p.name for p in archives]
    subprocess.run(["repo-add", "-q", root / "pkg/tuxt.db.tar.gz", *paths],
                   check=True, capture_output=True, timeout=30,
                   env=dict(PATH="/usr/bin", HOME=str(root), LANG="C.UTF-8"))
    with (root / "etc/pacman.conf").open("a") as config:
        config.write("[tuxt]\nSigLevel = Never\nServer = file:///pkg\n")
    names = ["/pkg/" + p.name for p in archives]
    expected = dict(line.split() for line in pacman("-Qp", *names).decode().splitlines())
    assert set(expected) == {DAEMON, *FRONTENDS, META} and len(set(expected.values())) == 1
    wanted = {DAEMON, *requested}
    if META in requested:
        wanted.update(FRONTENDS)
    baseline = set(pacman("-Qq").decode().splitlines())
    assert not baseline.intersection(expected)
    pacman("-Sy", *requested)
    assert set(pacman("-Qq").decode().splitlines()) - baseline == wanted
    assert dict(line.split() for line in pacman("-Q", *sorted(wanted)).decode().splitlines()) == {
        name: expected[name] for name in wanted}
    pacman("-Qk", *sorted(wanted))
    for package, binaries in BINARIES.items():
        if package in wanted and package != "tuxt-gui":
            deps = run("ldd", "/usr/bin/" + binaries[0])
            assert b"not found" not in deps and b"libgtk" not in deps and b"libgdk" not in deps
    pacman("-R", DAEMON, expected_error=b"breaks dependency")
    run("python3", "-I", "-B", "/tests/m5_arch.py", "--account", *sorted(wanted), user=True)
    pacman("-S", *requested)
    assert not list((root / "home").rglob("tuxtd.service"))
    pacman("-R", *sorted(wanted))
    assert set(pacman("-Qq").decode().splitlines()) == baseline
    for binaries in BINARIES.values():
        for name in binaries:
            run("test", "!", "-e", "/usr/bin/" + name)
    assert "command failed to execute correctly" not in (root / "var/log/pacman.log").read_text()
    print("Disposable install passed", *requested, flush=True)


if __name__ == "__main__":
    if not __debug__ or os.getuid() == 0:
        raise SystemExit("Run as an ordinary user with Python assertions enabled")
    if sys.argv[1:2] == ["--account"]:
        account(sys.argv[2:])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("archives", type=Path, nargs=5)
        args = parser.parse_args()
        archives = [p.resolve(strict=True) for p in args.archives]
        if len({p.name for p in archives}) != len(archives):
            parser.error("Expected five distinct Tuxt package filenames")
        cases = [s for n in (1, 2, 3) for s in combinations(FRONTENDS, n)]
        for requested in [*cases, (META,)]:
            with tempfile.TemporaryDirectory(dir="/tmp") as directory:
                check(Path(directory), archives, requested)
