# SPDX-License-Identifier: MPL-2.0
"""Cargo runner for the synthetic GUI test and a standalone window smoke check."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def run(root, binary, *args):
    config = root / "sway.conf"
    config.write_text('output * mode 1440x900\nxwayland disable\n'
                      'for_window [title="Interaction"] floating enable\n')
    env = dict(HOME=str(root), XDG_RUNTIME_DIR=str(root), PATH="/usr/bin:/bin",
               LANG="C.UTF-8", WLR_BACKENDS="headless", WLR_RENDERER="pixman",
               WLR_LIBINPUT_NO_DEVICES="1", GTK_A11Y="none", GDK_BACKEND="wayland",
               GSK_RENDERER="cairo", DBUS_SESSION_BUS_ADDRESS=f"unix:path={root}/absent",
               DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={root}/absent")
    with subprocess.Popen(["sway", "-c", config], env=env, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL) as compositor:
        try:
            for _ in range(100):
                sockets = list(root.glob(f"sway-ipc.*.{compositor.pid}.sock"))
                displays = [p for p in root.glob("wayland-*") if p.is_socket()]
                if sockets and displays:
                    break
                time.sleep(0.05)
            else:
                raise RuntimeError("Headless Sway unavailable")
            env.update(SWAYSOCK=str(sockets[0]), WAYLAND_DISPLAY=displays[0].name)
            if args:
                subprocess.run([binary, *args], env=env, check=True, timeout=30)
                return
            with subprocess.Popen([binary], env=env) as app:
                try:
                    for _ in range(100):
                        tree = subprocess.run(["swaymsg", "-t", "get_tree", "-r"], env=env,
                                              capture_output=True, timeout=3, check=True)
                        if mapped(json.loads(tree.stdout), app.pid):
                            print("Synthetic GUI mapped")
                            return
                        if app.poll() is not None:
                            break
                        time.sleep(0.05)
                    raise RuntimeError("GUI failed to map")
                finally:
                    app.terminate()
        finally:
            compositor.terminate()


def mapped(node, pid):
    return node.get("pid") == pid or any(mapped(child, pid) for child in node["nodes"])


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        run(Path(directory), *sys.argv[1:])
