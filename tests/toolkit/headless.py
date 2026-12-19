# SPDX-License-Identifier: MPL-2.0
"""Measure first mapped window and idle PSS on a disposable headless compositor."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


@contextmanager
def process(env, *args):
    child = subprocess.Popen(args, env=env, stdin=subprocess.DEVNULL,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        yield child
    finally:
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=4)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()


def contains(node, pid):
    return node.get("pid") == pid or any(contains(n, pid) for n in node.get("nodes", []))


def exercise(env, name):
    def command(*args):
        return subprocess.run(args, env=env, capture_output=True, timeout=4, check=True).stdout

    def check(step, expected, pasted=True, matches=None, palette="", wide=False):
        for _ in range(60):
            tree = json.loads(command("swaymsg", "-t", "get_tree", "-r"))
            node = tree
            while node["nodes"]:
                node = next(n for n in node["nodes"] if n["id"] == node["focus"][0])
            title = node["name"]
            unread = int(step >= 3)
            if matches is None:
                matches = 1 if expected.startswith("false ") else int(expected.split()[1])
            if (palette in title and f"Unread {unread} · Matches {matches} " in title
                    and title.startswith(f"Fixture {step} {expected}")
                    and title.endswith(f"draft={str(pasted).lower()}")
                    and (node["rect"]["width"] >= 800 if wide else 0 < node["rect"]["width"] <= 400)):
                return
            time.sleep(0.1)
        raise RuntimeError(f"{name} step {step} state or width mismatch")

    # Clear the private clipboard, then ask the current widget to copy.
    # A stale paste source must never be mistaken for restored editor focus.
    def copy_matches(expected):
        command("wl-copy", "--clear")
        command("wtype", "-s", "150", "-M", "ctrl", "-k", "a", "-k", "c",
                "-m", "ctrl", "-s", "350")
        result = subprocess.run(["wl-paste", "--no-newline"], env=env,
                                capture_output=True, timeout=4)
        return result.returncode == 0 and result.stdout == expected.encode()

    command("swaymsg", "output * mode 500x800")
    check(0, "true 10000 0 0 false", pasted=False)
    time.sleep(0.6)
    with process(env, "wl-copy", "--foreground", "🐧\n🌙"):
        command("wtype", "-s", "300", "-k", "F8", "-s", "300",
                "-M", "ctrl", "-k", "v", "-m", "ctrl", "-s", "150")
        check(0, "true 10000 0 0 false")
    steps = [
        (3, "true 10001 1 0 false"),
        (7, "true 10001 1 0 false true"),
        (4, "true 10002 1 0 false true"),
        (6, "true 10002 1 0 true true"),
        (2, "false 10002 1 0 true"),
        (3, "false 10002 1 0 true"),
        (1, "true 10002 1 0 true"),
        (5, "true 10002 0 1 true"),
        (5, "true 10002 0 1 true"),
        (6, "true 10002 0 1 false"),
    ]
    for index, (key, expected) in enumerate(steps, 1):
        command("wtype", "-s", "150", "-k", f"F{key}", "-s", "100")
        time.sleep(0.4)
        check(index, expected)
        if index in (4, 7):
            phase = "before group" if index == 4 else "on return"
            copied = copy_matches("🐧\n🌙")
            print(name, "draft copy", phase, copied, flush=True)
            if index == 4 and not copied:
                raise RuntimeError(f"{name} editor copy control failed")
        if index == 3:
            parent = Path(env["TUXT_FIXTURE_PARENT"])
            active = parent / "theme"
            colors = active / "colors.toml"

            def swap(seq, data):
                staged = parent / "staged"
                staged.mkdir()
                (staged / "colors.toml").write_text(data)
                if active.exists():
                    active.rename(parent / f"prior-{seq}")
                staged.rename(active)

            light = 'background="#eff1f5"\nforeground="#4c4f69"\naccent="#1e66f5"\n'
            dark = 'background="#1e1e2e"\nforeground="#cdd6f4"\naccent="#89b4fa"\n'
            check(index, expected, palette="palette=000000 rejected=true")
            swap(0, light)
            check(index, expected, palette="palette=eff1f5 rejected=false")
            colors.write_text(dark + "[")
            check(index, expected, palette="palette=eff1f5 rejected=true")
            colors.write_text(dark)
            check(index, expected, palette="palette=1e1e2e rejected=false")
            swap(1, light.split("accent")[0])
            check(index, expected, palette="palette=1e1e2e rejected=true")
            swap(2, light)
            check(index, expected, palette="palette=eff1f5 rejected=false")
            colors.write_text(dark.replace("cdd6f4", "222222"))
            check(index, expected, palette="palette=eff1f5 rejected=true")
            for seq in range(3, 10):
                swap(seq, dark if seq % 2 else light)
            check(index, expected, palette="palette=1e1e2e rejected=false")
    print(name, "draft copy after group return and reconnect", copy_matches("🐧\n🌙"), flush=True)
    command("wtype", "-s", "150", "-k", "F8", "-s", "350")
    if not copy_matches("🐧\n🌙"):
        raise RuntimeError(f"{name} explicit editor focus or copy failed")
    check(10, steps[-1][1])
    command("wtype", "-s", "150", "-k", "F9", "-s", "300", "10001", "-s", "250")
    check(10, steps[-1][1], matches=1)
    command("swaymsg", "output * mode 1280x800")
    check(10, steps[-1][1], matches=1, wide=True)
    command("swaymsg", "output * mode 500x800")
    check(10, steps[-1][1], matches=1)
    time.sleep(0.6)
    retained = copy_matches("10001")
    print(name, "search copy after resize", retained, flush=True)
    if not retained:
        command("wtype", "-s", "150", "-k", "F9", "-s", "350")
        if not copy_matches("10001"):
            raise RuntimeError(f"{name} explicit search focus or copy failed")
    command("wtype", "-s", "150", "-k", "End", "-s", "200", "9", "-s", "400")
    check(10, steps[-1][1], matches=0)
    command("wtype", "-s", "150", "-M", "ctrl", "-k", "a", "-m", "ctrl",
            "-k", "BackSpace", "-s", "250")
    check(10, steps[-1][1])
    command("swaymsg", "output * mode 1280x800")
    print(name, "script passed", flush=True)


def dependencies(env, name, pid):
    # Count only shared libraries mapped by this private child on Arch.
    mappings = Path(f"/proc/{pid}/maps").read_text().splitlines()
    libraries = {line.split(maxsplit=5)[5] for line in mappings
                 if " /usr/lib/" in line and ".so" in line}
    owners = subprocess.check_output(["pacman", "-Qqo", *sorted(libraries)],
                                     env=env, text=True, timeout=10)
    print(name, "libraries", len(libraries), "owners", len(set(owners.splitlines())))


def run(root, builds):
    config = root / "sway.conf"
    config.write_text("output * mode 1280x800 scale 1.25\nxwayland disable\n")
    env = dict(HOME=str(root), XDG_RUNTIME_DIR=str(root), PATH="/usr/bin:/bin",
               WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_LIBINPUT_NO_DEVICES="1",
               DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={root}/absent",
               DBUS_SESSION_BUS_ADDRESS=f"unix:path={root}/absent", GDK_BACKEND="wayland",
               GSK_RENDERER="cairo", ICED_BACKEND="tiny-skia", LANG="C.UTF-8")
    with process(env, "sway", "-c", config) as compositor:
        for _ in range(100):
            sockets = list(root.glob(f"sway-ipc.*.{compositor.pid}.sock"))
            displays = [p for p in root.glob("wayland-*") if p.is_socket()]
            if sockets and displays:
                break
            time.sleep(0.05)
        else:
            raise RuntimeError("Headless compositor unavailable")
        env.update(SWAYSOCK=str(sockets[0]), WAYLAND_DISPLAY=displays[0].name)
        for name, binary in zip(("gtk4", "iced"), builds, strict=True):
            if os.getenv("TUXT_FIXTURE_SCRIPT"):
                parent = root / name
                parent.mkdir()
                env["TUXT_FIXTURE_PARENT"] = str(parent)
            start = time.monotonic()
            with process(env, binary) as child:
                while time.monotonic() - start < 30 and child.poll() is None:
                    result = subprocess.run(["swaymsg", "-t", "get_tree", "-r"], env=env,
                                            capture_output=True, timeout=3, check=True)
                    if contains(json.loads(result.stdout), child.pid):
                        break
                    time.sleep(0.02)
                else:
                    raise RuntimeError(f"{name} did not map a window")
                elapsed = time.monotonic() - start
                if os.getenv("TUXT_FIXTURE_SCRIPT"):
                    exercise(env, name)
                    if os.getenv("TUXT_FIXTURE_PACKAGES"):
                        dependencies(env, name, child.pid)
                    continue
                if os.getenv("TUXT_FIXTURE_QUICK"):
                    print(name, "mapped", flush=True)
                    continue
                time.sleep(60)
                data = Path(f"/proc/{child.pid}/smaps_rollup").read_text()
                pss = next(int(line.split()[1]) for line in data.splitlines() if line.startswith("Pss:"))
                print(name, "map_ms", round(1000 * elapsed), "idle_pss_kib", pss, flush=True)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("Supply both local synthetic fixture binaries, GTK4 followed by Iced")
    with tempfile.TemporaryDirectory() as directory:
        run(Path(directory), sys.argv[1:])
