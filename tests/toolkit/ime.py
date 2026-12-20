# SPDX-License-Identifier: MPL-2.0
"""Check Hangul commitment in each preview's F8 editor on private Wayland.

Run with python3 -I -B and the two local synthetic preview paths. Exit 1 if
either editor fails the input test. Report only aggregate results.
"""
from pathlib import Path
import json
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from headless import contains, process


def run(root, name, binary, *arguments, commit="space"):
    bus = root / "bus"
    config = root / "bus.conf"
    config.write_text(f"""<busconfig>
        <listen>unix:path={bus}</listen>
        <policy context="default">
            <allow user="*"/>
            <allow own="*"/>
            <allow send_destination="*"/>
            <allow receive_sender="*"/>
        </policy>
    </busconfig>""")
    sway = root / "sway.conf"
    sway.write_text("output * mode 1280x800\nxwayland disable\n")
    profile = root / ".config/fcitx5/profile"
    profile.parent.mkdir(parents=True)
    profile.write_text("""[Groups/0]
Name=Default
Default Layout=us
DefaultIM=hangul

[Groups/0/Items/0]
Name=keyboard-us

[Groups/0/Items/1]
Name=hangul

[GroupOrder]
0=Default
""")
    env = dict(HOME=str(root), XDG_RUNTIME_DIR=str(root), PATH="/usr/bin:/bin",
               WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_LIBINPUT_NO_DEVICES="1",
               DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={root}/absent",
               DBUS_SESSION_BUS_ADDRESS=f"unix:path={bus}", GDK_BACKEND="wayland",
               GSK_RENDERER="cairo", ICED_BACKEND="tiny-skia", LANG="C.UTF-8")

    def command(*args):
        return subprocess.run(args, env=env, capture_output=True, timeout=4, check=True).stdout

    def copy_selection():
        command("wtype", "-s", "200", "-M", "ctrl", "-k", "a", "-s", "100",
                "-k", "c", "-m", "ctrl", "-s", "300")
        return command("wl-paste", "-n").strip()

    with process(env, "dbus-daemon", "--nofork", "--config-file", config), \
         process(env, "sway", "-c", sway) as compositor:
        for _ in range(100):
            sockets = list(root.glob(f"sway-ipc.*.{compositor.pid}.sock"))
            displays = [p for p in root.glob("wayland-*") if p.is_socket()]
            if sockets and displays and bus.is_socket():
                break
            time.sleep(0.05)
        else:
            raise RuntimeError("Isolated Sway or private bus unavailable")
        env.update(SWAYSOCK=str(sockets[0]), WAYLAND_DISPLAY=displays[0].name)
        with process(env, "fcitx5", "-D", "--disable", "all", "--enable",
                     "dbus,dbusfrontend,wayland,waylandim,keyboard,hangul,classicui"):
            for _ in range(50):
                if subprocess.run(["fcitx5-remote", "--check"], env=env, capture_output=True,
                                  timeout=3).returncode == 0:
                    break
                time.sleep(0.1)
            else:
                raise RuntimeError("Private Fcitx unavailable")
            with process(env, binary, *arguments) as app:
                for _ in range(100):
                    if contains(json.loads(command("swaymsg", "-t", "get_tree", "-r")), app.pid):
                        break
                    time.sleep(0.1)
                else:
                    raise RuntimeError(f"{name} failed to map")
                time.sleep(0.5)
                # Verify focus, plain input and the private clipboard first.
                command("wtype", "-s", "200", "-k", "F8", "-s", "300", "zz", "-s", "300")
                if copy_selection() != b"zz":
                    raise RuntimeError(f"{name} failed the plain input control")
                command("wtype", "-s", "150", "-k", "BackSpace", "-s", "150")

                # Two physical keysyms followed by an explicit commit. Never
                # paste a precomposed result into the editor.
                command("fcitx5-remote", "-s", "hangul")
                time.sleep(0.3)
                active = command("fcitx5-remote", "-n").strip() == b"hangul"
                command("wtype", "-s", "200", "-k", "r", "-s", "200", "-k", "k",
                        "-s", "200", "-k", commit, "-s", "300")
                value = copy_selection()
                passed = value == "가".encode()
                print(name, "plain", True, "hangul_active", active, "composed", passed,
                      "raw_keys", value == b"rk", flush=True)
                return active and passed


if __name__ == "__main__":
    if len(sys.argv) == 2:
        with tempfile.TemporaryDirectory(dir="/tmp") as directory:
            sys.exit(not run(Path(directory), "Classic", sys.argv[1], "--demo", commit="Return"))
    if len(sys.argv) != 3:
        raise SystemExit("Supply synthetic GTK4 and Iced preview binaries")
    results = []
    for name, app in zip(("gtk4", "iced"), sys.argv[1:], strict=True):
        with tempfile.TemporaryDirectory(dir="/tmp") as directory:
            results.append(run(Path(directory), name, app))
    sys.exit(not all(results))
