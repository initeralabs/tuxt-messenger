# SPDX-License-Identifier: MPL-2.0
"""Private operator workflow launched by tools/m4-compose.bash only."""
import select
import termios
from pathlib import Path
import json
import os
import secrets
import subprocess
import sys
import tempfile
import time

sys.path[:0] = [str(Path(d).resolve()) for d in ("tests","tools")]
from desktop import running, wait_for
from m3_private import (cached_locator, check_scope, disposable_bus, environment,
                        require, restricted, swap_disabled, wait_scan)


def release():
    # Discard any earlier keystrokes. No default, no retries, no private input.
    require(sys.stdin.isatty())
    termios.tcflush(0, termios.TCIFLUSH)
    print("m4_release=waiting_for_explicit_consent", flush=True)
    require(select.select([sys.stdin], [], [], 240)[0])
    require(sys.stdin.readline(32) == "DISPATCH ONCE\n")


def queued(cli,device):
    require(cli("devices")==dict(revision=1,devices=[dict(device_id=device,selected=True)]))
    status=cli("status")
    require(status["paused"] and not any(status[k] for k in ("locked","map","mns","permission_required")))
    page=cli("outbox","--revision","1")
    require(page["revision"]==1 and not page["truncated"] and page["sequence"]==status["sequence"])
    row,=page["rows"]
    require(row["status"]=="queued" and row["held"] is False)
    return row


def run(root, mode):
    delayed = mode in ("--delayed","--rehearse-delayed")
    live = mode in ("--once","--delayed")
    binaries = Path("target/debug").resolve()
    env = environment(root)
    daemon = dict(env, TUXT_NOTIFICATIONS="off")
    if live:
        require(subprocess.run(["pgrep","-u",str(os.getuid()),"-x","tuxtd"],
                               capture_output=True,timeout=5).returncode==1)
        locator = cached_locator(True)
        daemon["DBUS_SYSTEM_BUS_ADDRESS"] = "unix:path=/run/dbus/system_bus_socket"
    else:
        locator = secrets.token_bytes(6).hex(":").encode()

    def cli(command, *args, payload=b""):
        require(command in ("status","setup","devices","select-device","save-device","outbox",
                            "pause","messages","update-draft","connect"))
        require(command != "connect" or live)
        require(command != "update-draft" or not live)
        reply = subprocess.run([binaries/"tuxt", command, *args], input=payload, env=env,
                               capture_output=True, timeout=185 if command=="connect" else 65, check=True)
        return json.loads(reply.stdout)

    def review():
        # Never print identifiers, recipients or message bodies.
        page = cli("messages")
        outcomes = [row["status"] for row in page["rows"]
                    if row["status"] not in ("received","ambiguous")]
        require(len(outcomes) <= 1)
        result = outcomes[0] if outcomes else "none"
        require(result in ("none","queued","cancelled","accepted","failed","pending","submitting","unknown"))
        return result

    flag = "--validation-gui-once" if live else "--validation-gui-offline"
    if delayed:
        flag="--validation-gui-delayed"
    with disposable_bus(root,env), running(daemon,binaries/"tuxtd",flag,drain=170) as service:
        wait_for(service,(root/"tuxt/tuxt.sock").is_socket)
        require(cli("status")["locked"] and not cli("setup")["locked"])
        device = cli("save-device",payload=locator)["device_id"]
        revision = cli("select-device","--revision","0",payload=device.encode())["revision"]
        require(revision == 1)
        check_scope(cli,device,revision)
        if not live:
            edit = dict(recipient=secrets.token_hex(6)+"@example.invalid", text=secrets.token_hex(8),
                        revision=revision,draft_revision=0)
            cli("update-draft","--stdin",payload=json.dumps(edit).encode())
            check_scope(cli,device,revision)
            if mode == "--rehearse-delayed":
                require(review()=="none")
                release()
                print("m4_release=fixture_only")
                return
            if mode == "--rehearse":
                require(review()=="none")
                print("m4_compose=fixture_ready")
                return
        display = Path(os.environ["XDG_RUNTIME_DIR"])/os.environ["WAYLAND_DISPLAY"]
        require(display.is_absolute() and display.is_socket() and display.stat().st_uid==os.getuid())
        gui = dict(env,GDK_BACKEND="wayland",GTK_A11Y="none",GSK_RENDERER="cairo",
                   LANG="C.UTF-8",GSETTINGS_BACKEND="memory",WAYLAND_DISPLAY=str(display))
        try:
            if live and not delayed:
                require(cached_locator(True, allow_unresolved=True) == locator)
                require(cli("connect")["connected"] is True)
                wait_scan(cli,revision)
                require(cli("outbox","--revision","1")["rows"]==[])
                require(review()=="none")
            with running(gui,binaries/"tuxt-gui") as app:
                time.sleep(1)
                require(app.poll() is None)
                print("m4_compose=window_ready",flush=True)
                deadline = time.monotonic()+(270 if delayed else 420)
                last = "none"
                while app.poll() is None and time.monotonic()<deadline:
                    current = review()
                    if current != last:
                        print("m4_record="+current,flush=True)
                        last=current
                    time.sleep(2)
                require(app.poll()==0)
            if delayed:
                item=queued(cli,device)
                print("m4_queue=one_paused",flush=True)
                release()
                require(cached_locator(True, allow_unresolved=True) == locator)
                require(subprocess.run(["pgrep","-u",str(os.getuid()),"-x","tuxtd"],
                                       capture_output=True,timeout=5).stdout.split()==[str(service.pid).encode()])
                require(queued(cli,device)==item)
                with (root/"tuxt/dispatch-once").open("x", encoding="ascii") as approval:
                    approval.write(item["message_id"])
                print("m4_release=one_attempt",flush=True)
                require(cli("connect")["connected"] is True)
        finally:
            try:
                if live:
                    require(cli("pause")["connected"] is False)
            finally:
                # Still inspect the durable status if pausing fails.
                result = review()
                print("m4_final_record="+result,flush=True)
        check_scope(cli,device,revision)
        require(result == ("accepted" if live else "cancelled"))
        print("m4_compose=paused_empty_outbox",flush=True)


if __name__ == "__main__":
    try:
        require(len(sys.argv) == 2 and sys.argv[1] in (
            "--once", "--offline", "--delayed", "--rehearse", "--rehearse-delayed"))
        require(not os.environ.get("CI") and restricted() and swap_disabled())
        with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="tuxt-check-") as directory:
            run(Path(directory), sys.argv[1])
    except Exception:
        print("m4_compose=incomplete_do_not_retry")
        sys.exit(1)
