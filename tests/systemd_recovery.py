# SPDX-License-Identifier: MPL-2.0
"""Local only. Rehearse the user unit's restart policy without a phone or login changes."""
from configparser import ConfigParser
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / "tools"), str(ROOT / "tests")]
from m3_private import check_scope, disposable_bus, environment, require


def invoke(*args, env=None, payload=b"", check=True):
    return subprocess.run(args, input=payload, capture_output=True, check=check,
                          env=env, timeout=20)


def rehearse(root):
    env = environment(root)
    binaries = ROOT / "target/debug"
    unit = "tuxt-rehearsal-" + secrets.token_hex(16) + ".service"
    socket = root / "tuxt/tuxt.sock"
    config = ConfigParser(interpolation=None)
    config.optionxform = str
    config.read(ROOT / "packaging/systemd/tuxtd.service")
    service = dict(config["Service"])
    require(service.pop("ExecStart") == "/usr/bin/tuxtd")
    require(service.pop("RestrictAddressFamilies") == "AF_UNIX AF_BLUETOOTH AF_NETLINK")
    require(service == dict(Type="exec", UMask="0077", NoNewPrivileges="yes",
                            LimitCORE="0", Restart="on-failure", RestartSec="10s",
                            TimeoutStopSec="200s"))
    service.update(RestrictAddressFamilies="AF_UNIX", StandardOutput="null",
                   StandardError="null", RuntimeMaxSec="120s",
                   StartLimitIntervalSec="600s", StartLimitBurst="2")

    def cli(*args, payload=b""):
        return json.loads(invoke(binaries / "tuxt", *args, env=env, payload=payload).stdout)

    def control(*args, **kwargs):
        return invoke("systemctl", "--user", *args, unit, **kwargs)

    def wait_running(restarts):
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            fields = control("show", "-p", "ActiveState,NRestarts,MainPID").stdout.decode()
            state = dict(line.split("=", 1) for line in fields.splitlines())
            if (state.get("ActiveState") == "active" and int(state["NRestarts"]) == restarts
                    and int(state["MainPID"]) > 0 and socket.is_socket()):
                result = invoke(binaries / "tuxt", "status", env=env, check=False)
                if result.returncode == 0:
                    return state["MainPID"], json.loads(result.stdout)
            time.sleep(0.2)
        raise RuntimeError("Service readiness timed out")

    with disposable_bus(root, env):
        # The manager launches only env -i with a disposable home and bus.
        # A separate timer bounds the lifetime even if the test process dies.
        stop = unit.removesuffix(".service") + "-stop"
        invoke("systemd-run", "--user", "--quiet", "--collect", "--unit=" + stop,
               "--on-active=100s", "--timer-property=AccuracySec=1s",
               "/usr/bin/systemctl", "--user", "stop", unit)
        try:
            invoke("systemd-run", "--user", "--quiet", "--collect", "--unit=" + unit,
                   *("--property=" + k + "=" + v for k, v in service.items()),
                   "--working-directory=" + str(root), "/usr/bin/env", "-i",
                   *(k + "=" + v for k, v in env.items()), binaries / "tuxtd")
            pid, initial = wait_running(0)
            require(initial["locked"] is True and cli("setup")["locked"] is False)
            require(cli("devices") == dict(revision=0, devices=[]))
            device = cli("save-device", payload=secrets.token_bytes(6).hex(":").encode())["device_id"]
            selected = cli("select-device", "--revision", "0", payload=device.encode())
            revision = selected["revision"]
            before = check_scope(cli, device, revision)
            control("kill", "--kill-whom=main", "--signal=SIGKILL")
            new_pid, recovered = wait_running(1)
            require(new_pid != pid and recovered["locked"] is False)
            require(check_scope(cli, device, revision) == before)
            control("stop")
            require(not socket.exists())
            time.sleep(11)
            require(not socket.exists() and control("is-active", check=False).returncode in (3, 4))
        finally:
            if control("stop", check=False).returncode == 0 or control(
                    "show", "-p", "LoadState", "--value", check=False).stdout.strip() == b"not-found":
                invoke("systemctl", "--user", "stop", stop + ".timer", check=False)
            else:
                raise RuntimeError("Unconfirmed cleanup, safety timer retained")


if __name__ == "__main__":
    require(os.getuid() == os.geteuid() != 0)
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="tuxt-unit-") as path:
        rehearse(Path(path))
    print("Synthetic user service restart, pause retention, explicit stop and cleanup passed")
