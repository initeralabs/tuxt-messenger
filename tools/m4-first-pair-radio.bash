#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Passive adapter check for a new bond. Never select a cached phone.
set +x
set -euo pipefail
ulimit -c 0
[[ $# == 1 && -z ${CI:-} && $UID != 0 && $UID == "$EUID" ]] || exit 2
exec /usr/bin/python3 -I -B - "$1" 2>/dev/null <<'PY'
import getpass, json, re, subprocess, sys, warnings
MNS="00001133-0000-1000-8000-00805f9b34fb"

def eligible(radios):
    if len(radios)!=1:
        return False
    radio=radios[0]
    services=radio["UUIDs"]["data"]
    return (radio["Powered"]["data"] is True and radio["Discovering"]["data"] is False
            and isinstance(services,list) and all(v.lower()!=MNS for v in services))

def candidate(objects, expected):
    if not re.fullmatch(r"(?:[a-fA-F0-9]{2}:){5}[a-fA-F0-9]{2}", expected):
        return "invalid"
    matches=[]
    for item in objects.values():
        if "org.bluez.Device1" in item:
            dev=item["org.bluez.Device1"]
            if dev["Address"]["data"].upper()==expected.upper():
                matches.append(dev)
    if not matches:
        return "not_cached"
    if len(matches)!=1:
        return "ambiguous"
    dev=matches[0]
    if any(dev.get(k,{}).get("data") is True for k in ("Paired","Bonded")):
        return "already_paired"
    if any(dev.get(k,{}).get("data") is not False for k in ("Paired","Bonded","Blocked","Connected")):
        return "unsafe_or_unknown"
    return "cached_unpaired"

try:
    if sys.argv[1]=="--rehearse":
        radio=dict(Powered=dict(data=True),Discovering=dict(data=False),UUIDs=dict(data=[]))
        assert eligible([radio]) and not eligible([]) and not eligible([radio,radio])
        for key,value in (("Powered",False),("Discovering",True),("UUIDs",[MNS.upper()])):
            assert not eligible([dict(radio,**{key:dict(data=value)})])
        address="02:00:00:00:00:AB"
        dev={"Address":dict(data=address)}
        for key in ("Paired","Bonded","Blocked","Connected"):
            dev[key]=dict(data=False)
        obj={"org.bluez.Device1":dev}
        assert candidate({},address)=="not_cached"
        assert candidate({1:obj},address.lower())=="cached_unpaired"
        assert candidate({1:obj,2:obj},address)=="ambiguous"
        assert candidate({}, "invalid")=="invalid"
        for key in ("Paired","Bonded"):
            dev[key]["data"]=True
            assert candidate({1:obj},address)=="already_paired"
            dev[key]["data"]=False
        del dev["Blocked"]
        assert candidate({1:obj},address)=="unsafe_or_unknown"
        print("synthetic_adapter=pass")
        sys.exit(0)
    if sys.argv[1] not in ("--check","--check-unpaired"):
        sys.exit(2)
    if sys.argv[1]=="--check-unpaired":
        warnings.simplefilter("error",getpass.GetPassWarning)
        expected=getpass.getpass("Test iPhone Bluetooth address with colons (hidden): ")
    reply=json.loads(subprocess.run(["busctl","--system","--auto-start=no",
        "--allow-interactive-authorization=no","--timeout=5","--json=short","call",
        "org.bluez","/","org.freedesktop.DBus.ObjectManager","GetManagedObjects"],
        capture_output=True,timeout=7,check=True).stdout)
    if reply["type"]!="a{oa{sa{sv}}}":
        raise ValueError
    objects,=reply["data"]
    if not eligible([o["org.bluez.Adapter1"] for o in objects.values() if "org.bluez.Adapter1" in o]):
        print("first_pair_adapter=unavailable")
        sys.exit(1)
    print("first_pair_adapter=powered_idle_no_mns")
    if sys.argv[1]=="--check-unpaired":
        result=candidate(objects,expected)
        print("first_pair_candidate="+result)
        sys.exit(0 if result in ("cached_unpaired","not_cached") else 1)
except Exception:
    print("first_pair_adapter=unknown")
    sys.exit(2)
PY
