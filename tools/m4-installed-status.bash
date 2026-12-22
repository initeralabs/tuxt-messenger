#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Inspect the running installed service, without starting it or opening any link.
set +x
set -euo pipefail
ulimit -c 0
[[ $# == 1 && -z ${CI:-} && $UID != 0 && $UID == "$EUID" ]] || exit 2
exec /usr/bin/python3 -I -B - "$1" "$0" 2>/dev/null <<'PY'
import json,subprocess,sys
from pathlib import Path
cli = "/usr/bin/tuxt"
def check(s, page):
    if s["locked"] is not False:
        print("history=locked")
        return 2
    print("history=open")
    for k in ("configured","paused","paired","map","mns","gap","permission_required","pbap","ancs"):
        if type(s[k])!=bool:
            return 2
        print(k+"="+("yes" if s[k] else "no"))
    if s["configured"]:
        box=page(str(s["revision"]))
        if box["revision"]!=s["revision"] or box["rows"]!=[] or box["truncated"] is not False:
            print("outbox=review_required")
            return 1
        print("outbox=clear")
    return int(s["permission_required"] or s["pbap"] or s["ancs"])

def search(read):
    s=read("status")
    assert s["paused"] and not s["locked"] and not s["map"] and not s["mns"]
    page=read("messages")
    latest=page["rows"][0]
    assert latest["status"]=="received" and not latest["read_only"]
    assert latest["address"] and latest["message_id"]
    found=read("search",payload=latest["address"].encode())
    assert page["sequence"]==found["sequence"]==s["sequence"]
    assert page["revision"]==found["revision"]==s["revision"]
    assert sum(r["message_id"]==latest["message_id"] for r in found["rows"])==1
    assert read("status")==s
    print("offline_direct_search=pass")

def read(*args,payload=b""):
    return json.loads(subprocess.run([cli,*args],input=payload,
        capture_output=True,check=True,timeout=18).stdout)
try:
    if sys.argv[1]=="--rehearse":
        fake=dict(locked=False,configured=True,revision=1,paused=True,paired=False,map=False,
                  mns=False,gap=False,permission_required=False,pbap=False,ancs=False)
        assert check(fake,lambda _: dict(revision=1,rows=[],truncated=False))==0
        assert check(fake,lambda _: dict(revision=1,rows=[],truncated=True))==1
        fake.update(sequence=5)
        page=dict(revision=1,sequence=5,rows=[dict(status="received",read_only=False,address="fixture",message_id="item")])
        search(lambda cmd,**kw: fake if cmd=="status" else page)
        print("synthetic_status=pass")
    elif sys.argv[1]=="--offline-search":
        search(read)
    elif sys.argv[1] in ("--check","--gui-test"):
        if sys.argv[1]=="--gui-test":
            cli=str(Path(sys.argv[2]).resolve().parents[1]/"target/gui-test/tuxt")
        sys.exit(check(read("status"),lambda rev:read("outbox","--revision",rev)))
    else:
        sys.exit(2)
except Exception:
    print("installed_status=unavailable")
    sys.exit(2)
PY
