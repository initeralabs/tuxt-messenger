#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# One explicitly selected check. Size mode allows one MaxListCount=0 GET.
# Listing mode requests at most one entry with the date/time mask.
# Overlap compares up to three date/time-only pages (2, 1, 2) in memory.
# Sessions mode compares two bounded samples in separate MAP sessions.
# Only --notifications-only temporarily registers MNS and waits for a callback.
# No mode retrieves messages, submits or retries.
set +x
set -euo pipefail
exec 2>/dev/null
ulimit -c 0
umask 077
if (( UID == 0 || UID != EUID || $# != 1 )); then
    echo 'map_check=invalid_invocation'
    exit 2
fi
cd "$(dirname "$0")/.." || exit 2
python3 -I -B - "$1" <<'PY'
import os
from pathlib import Path
import stat
import subprocess
import sys


sys.path.insert(0, str(Path("tools").resolve()))
from m3_private import cached_locator

mode = sys.argv[1]
labels = {"--folders-only": "folder_check", "--size-only": "size_check",
          "--listing-only": "listing_check", "--overlap-only": "overlap_check",
          "--sessions-only": "sessions_check", "--notifications-only": "mns_check"}
if mode not in labels:
    sys.exit(2)


def stop(reason):
    print(labels[mode] + "=" + reason)
    sys.exit(1)


def run():
    helper = Path("target/debug/examples/m2-inbox-check")
    info = helper.lstat()
    if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid()
            or info.st_mode & 0o6022 or not os.access(helper, os.X_OK)):
        stop("helper_unavailable")
    address = cached_locator(True)
    if subprocess.run(["pgrep", "-u", str(os.getuid()), "-x", "tuxtd"],
                      capture_output=True, timeout=5).returncode != 1:
        stop("daemon_not_confirmed_stopped")
    # Keep the selector in memory and pass it only over the helper's stdin.
    result = subprocess.run([str(helper), mode], input=address,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=70)
    if mode == "--notifications-only" and result.returncode == 0:
        print("registration=pass\nsecure_callback=pass\nunregistration=pass\nsession_close=pass")
        return
    if mode == "--overlap-only" and result.returncode in (21, 22):
        print("overlap_check=inconclusive\nsession_close=pass")
        sys.exit(2)
    if mode == "--sessions-only":
        if result.returncode in (24, 25):
            # A short sample can end the check before a second session.
            print("sessions_check=inconclusive\nsession_cleanup=pass")
            sys.exit(2)
        if result.returncode == 0:
            print("sessions_check=pass\nboth_sessions_closed=pass")
            return
    if result.returncode:
        stop({10: "adapter", 11: "selection", 12: "profile", 13: "peer_security",
              14: "transport", 15: "access_refused", 16: "inbox", 17: "close",
              18: "timeout", 19: "size_response", 20: "listing_response",
              23: "mismatch", 26: "outbox", 27: "return_inbox",
              28: "registration", 29: "callback", 30: "unregistration"}.get(result.returncode, "helper"))
    if mode != "--folders-only":
        print(labels[mode] + "=pass\nsession_close=pass")
        return
    print("secure_rfcomm=pass\nmap_inbox_outbox_inbox=pass\nsession_close=pass")


try:
    run()
except subprocess.TimeoutExpired:
    stop("timeout")
except Exception:
    stop("incomplete")
PY
