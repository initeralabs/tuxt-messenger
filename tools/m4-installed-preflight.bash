#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Read-only. Never start Tuxt, read message bodies or activate BlueZ.
set +x
set -euo pipefail
ulimit -c 0
[[ $# == 1 && -z ${CI:-} && $UID != 0 && $UID == "$EUID" ]] || exit 2
cd "$(dirname "$0")/.."
if [[ $1 == --rehearse ]]; then
    mkdir -p target/m4-review
    cp Cargo.lock target/m4-review/Cargo.lock
    cat >target/m4-review/Cargo.toml <<'MANIFEST'
[workspace]
[package]
name="tuxt-offline-review"
version="0.1.0"
edition="2024"
[[bin]]
name="tuxt-offline-review"
path="../../tools/m4_store_review.rs"
[dependencies]
tuxt-storage={path="../../crates/storage"}
rustix={version="1",features=["process"]}
rusqlite={version="0.37",features=["bundled-sqlcipher"]}
tokio={version="1",features=["rt","macros","sync","time"]}
async-trait="0.1"
secret-service={version="5.1",features=["rt-tokio-crypto-rust"]}
sha2="0.10"
zeroize="1"
getrandom="0.4"
[dev-dependencies]
tempfile="3"
MANIFEST
    args=(--offline --manifest-path target/m4-review/Cargo.toml --target-dir target)
    cargo test "${args[@]}"
    cargo build --locked "${args[@]}"
fi
exec /usr/bin/python3 -I -B - "$1" 2>/dev/null <<'PY'
import json, os, subprocess, sys
from pathlib import Path
sys.path.insert(0,str(Path("tools").resolve()))
from m3_private import require

def inspect(names, mode):
    if any(n.startswith("history.db") for n in names):
        return "history_requires_offline_review"
    if names - {"writer.lock","notifications"}:
        return "unknown_files"
    if mode != "private":
        return "preview_requires_review"
    return "no_history_private"

def check():
    if sys.argv[1]=="--rehearse":
        require(inspect(set(),"private")=="no_history_private")
        require(inspect({"history.db"},"private")=="history_requires_offline_review")
        require(inspect({"history.db-wal"},"private")=="history_requires_offline_review")
        require(inspect({"other"},"private")=="unknown_files")
        require(inspect(set(),"full")=="preview_requires_review")
        print("synthetic_preflight=pass")
        return 0
    require(sys.argv[1] in ("--check","--offline-review"))
    raw=subprocess.run(["systemctl","--user","show-environment","--output=json"],
                       capture_output=True,check=True,timeout=5)
    env=json.loads(raw.stdout)
    require(isinstance(env,dict) and env["HOME"]==str(Path.home()))
    base=Path(env.get("XDG_DATA_HOME") or Path.home()/".local/share")
    require(base.is_absolute() and base==Path(os.getenv("XDG_DATA_HOME") or Path.home()/".local/share"))
    root=base/"tuxt"
    require(not root.is_symlink())
    names={p.name for p in root.iterdir()} if root.exists() else set()
    mode=env.get("TUXT_NOTIFICATIONS","private")
    if "notifications" in names:
        pref=root/"notifications"
        require(not pref.is_symlink() and pref.is_file() and pref.stat().st_size<=32)
        mode=pref.read_text()
    result=inspect(names,mode)
    print("ordinary_store="+result)
    print("preview="+("private" if mode=="private" else "review_required"))
    if sys.argv[1]=="--offline-review":
        require(mode=="private" and "history.db" in names and "writer.lock" in names)
        require(not (root/"writer.lock").is_symlink())
        require("integration" not in names)
        return subprocess.run([Path("target/debug/tuxt-offline-review").resolve()],
                              cwd=root,timeout=20,stdin=subprocess.DEVNULL).returncode
    return int(result!="no_history_private")
try:
    sys.exit(check())
except Exception:
    print("installed_preflight=incomplete")
    sys.exit(2)
PY
