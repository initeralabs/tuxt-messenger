# SPDX-License-Identifier: MPL-2.0
"""Run the Classic test GUI with CSS reload and automatic demo rebuilds."""
import argparse
import os
from pathlib import Path
import subprocess
import time


ROOT = Path(__file__).resolve().parents[1]
GUI = ROOT / "target/gui-test/tuxt-gui"


def sources(root):
    # GTK reloads classic.css in place. Only compiled inputs need a restart.
    paths = [root / "Cargo.toml", root / "Cargo.lock"]
    for package in ("apps/gui", "crates/client", "crates/core", "crates/theme"):
        paths.append(root / package / "Cargo.toml")
        paths.extend((root / package / "src").rglob("*.rs"))
    snapshot = {}
    for path in paths:
        try:
            info = path.stat()
            snapshot[path] = (info.st_ino, info.st_mtime_ns, info.st_size)
        except FileNotFoundError:
            pass  # Editor rename or deletion.
    return snapshot


def build(live=False):
    if live:
        live_build = subprocess.run([
            "cargo", "build", "--locked", "-p", "tuxtd", "-p", "tuxt-cli",
            "--target-dir", "target", "--profile", "gui-test",
        ], cwd=ROOT)
        if live_build.returncode:
            return live_build.returncode
    return subprocess.run([
        "cargo", "rustc", "--locked", "-p", "tuxt-gui", "--bin", "tuxt-gui",
        "--target-dir", "target", "--profile", "gui-test", "--", "--cfg", "tuxt_test_reload",
    ], cwd=ROOT).returncode


def launch(live):
    return subprocess.Popen([GUI] if live else [GUI, "--demo"], cwd=ROOT,
                            env=dict(os.environ, TUXT_TEST_RELOAD="1"))


def stop(gui):
    if gui.poll() is None:
        gui.terminate()
        gui.wait()


def run(live):
    previous = sources(ROOT)
    result = build(live)
    if result:
        return result
    gui = launch(live)
    try:
        if live:
            return gui.wait()
        while gui.poll() is None:
            time.sleep(0.4)
            current = sources(ROOT)
            if current == previous or gui.poll() is not None:
                continue
            previous = current
            if build() == 0 and gui.poll() is None:
                stop(gui)
                gui = launch(False)
        return gui.returncode
    finally:
        stop(gui)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--demo", action="store_true", help="synthetic demo (default)")
    modes.add_argument("--live", action="store_true", help="build the matching testing daemon and launch the live GUI")
    try:
        raise SystemExit(run(parser.parse_args().live))
    except KeyboardInterrupt:
        raise SystemExit(130)
