#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# One encrypted, offline pre-migration backup. No key or phone access.
set +x
set -euo pipefail
umask 077
ulimit -c 0
[[ $# == 1 && -z ${CI:-} && $UID != 0 && $UID == "$EUID" ]] || exit 2
exec /usr/bin/python3 -I -B - "$1" 2>/dev/null <<'PY'
import fcntl, filecmp, os, shutil, stat, sys, tempfile
from pathlib import Path

def require(ok):
    if not ok:
        raise RuntimeError

def sync(path):
    fd=os.open(path,os.O_RDONLY|os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)

def backup(base):
    root=base/"tuxt"
    dest=base/"tuxt-before-e170e9a"
    require(base.is_absolute() and root.resolve(strict=True)==root)
    def verify(path,mode):
        s=path.lstat()
        require(s.st_uid==os.getuid() and s.st_mode==mode)
        if stat.S_ISREG(mode):
            require(s.st_nlink==1)
    verify(root,stat.S_IFDIR|0o700)
    verify(root/"writer.lock",stat.S_IFREG|0o600)
    with (root/"writer.lock").open("rb") as lock:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        require(not any(root.glob("history.db-*")))
        src=root/"history.db"
        verify(src,stat.S_IFREG|0o600)
        with src.open("rb") as reader:
            head=reader.read(16)
            require(len(head)==16 and head!=b"SQLite format 3\x00")
            reader.seek(0)
            dest.mkdir(mode=0o700)
            dst=dest/"history.db"
            with dst.open("xb") as writer:
                shutil.copyfileobj(reader,writer)
                writer.flush()
                os.fsync(writer.fileno())
        verify(dst,stat.S_IFREG|0o600)
        require(filecmp.cmp(src,dst,shallow=False))
        sync(dest)
        sync(base)

try:
    if sys.argv[1]=="--rehearse":
        with tempfile.TemporaryDirectory() as folder:
            base=Path(folder)
            root=base/"tuxt"
            root.mkdir(mode=0o700)
            (root/"writer.lock").touch()
            (root/"history.db").write_bytes(os.urandom(4096))
            backup(base)
            try:
                backup(base)
            except FileExistsError:
                print("synthetic_backup=pass")
                sys.exit(0)
            raise RuntimeError
    require(sys.argv[1]=="--backup")
    backup(Path(os.getenv("XDG_DATA_HOME") or Path.home()/".local/share"))
    print("encrypted_backup=verified")
except Exception:
    print("encrypted_backup=incomplete")
    sys.exit(1)
PY
