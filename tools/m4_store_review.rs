// SPDX-License-Identifier: MPL-2.0
// Offline metadata only. No daemon, provider, key creation or unlock prompt.
#[allow(dead_code)]
#[path = "../apps/daemon/src/keys.rs"]
mod keys;
use keys::Vault;
use rusqlite::{Connection, OpenFlags, ffi};
use std::{os::unix::fs::MetadataExt, path::Path, process::ExitCode};
use tuxt_storage::{Key, Mode};

fn review(db: &Connection, version: i32) -> rusqlite::Result<bool> {
    let clear: bool = db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM outbox WHERE status NOT IN ('accepted','failed','cancelled'))",
        [], |r| r.get(0))?;
    let held: bool = version < 4
        || db.query_row(
            "SELECT count(*)=1 AND min(selection.scope IS NULL OR route.paused IS 1)
         FROM selection LEFT JOIN route USING(scope)",
            [],
            |r| r.get(0),
        )?;
    println!("outbox={}", if clear { "clear" } else { "review_required" });
    println!(
        "startup={}",
        if held {
            "paused_or_unselected"
        } else {
            "may_reconnect"
        }
    );
    Ok(clear && held)
}

fn inspect(path: &Path, key: Key) -> Option<bool> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .ok()?;
    // SAFETY: this connection is exclusively held here. SQLCipher copies
    // the 32 bytes during the call. The key never appears in SQL.
    if unsafe { ffi::sqlite3_key(db.handle(), key.0.as_ptr().cast(), 32) } != ffi::SQLITE_OK {
        return None;
    }
    db.execute_batch("PRAGMA query_only=ON; PRAGMA temp_store=MEMORY; BEGIN")
        .ok()?;
    if !db.is_readonly("main").ok()? {
        return None;
    }
    let app: i32 = db
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .map_err(|_| println!("database=unreadable"))
        .ok()?;
    let version: i32 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).ok()?;
    if app != 0x54555854 || !(2..=4).contains(&version) {
        println!("schema=unrecognized");
        return None;
    }
    if version < 4 {
        println!("schema=migration_required");
    }
    review(&db, version).ok()
}

async fn run() -> Option<bool> {
    let root = std::env::current_dir().ok()?;
    let lock = std::fs::File::open(root.join("writer.lock")).ok()?;
    lock.try_lock().ok()?;
    let path = root.join("history.db");
    let uid = rustix::process::getuid().as_raw();
    for (p, mode) in [(&root, 0o40700), (&path, 0o100600)] {
        let meta = p.symlink_metadata().ok()?;
        if meta.uid() != uid || meta.mode() != mode || (meta.is_file() && meta.nlink() != 1) {
            return None;
        }
    }
    println!("offline_paths=verified");
    let key = match keys::Desktop.fetch(Mode::Existing, false).await {
        Ok(key) => key,
        Err(e) => {
            println!(
                "keyring={}",
                match e {
                    tuxt_storage::Error::Locked => "locked",
                    tuxt_storage::Error::MissingKey => "missing",
                    tuxt_storage::Error::Conflict => "ambiguous",
                    _ => "unavailable",
                }
            );
            return None;
        }
    };
    println!("offline_store=checking");
    inspect(&path, key)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Some(true) => ExitCode::SUCCESS,
        Some(false) => ExitCode::FAILURE,
        None => {
            println!("offline_review=unavailable");
            ExitCode::from(2)
        }
    }
}

#[test]
fn encrypted_fixture() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("fixture");
    let key = || Key(zeroize::Zeroizing::new([9; 32]));
    let db = Connection::open(&path).unwrap();
    // SAFETY: exclusive fixture connection, fixed synthetic key.
    assert_eq!(
        unsafe { ffi::sqlite3_key(db.handle(), key().0.as_ptr().cast(), 32) },
        ffi::SQLITE_OK
    );
    db.execute_batch(
        "PRAGMA application_id=0x54555854; PRAGMA user_version=4;
      CREATE TABLE selection(scope); CREATE TABLE route(scope,paused); CREATE TABLE outbox(status);
      INSERT INTO selection VALUES(NULL)",
    )
    .unwrap();
    assert_eq!(inspect(&path, key()), Some(true));
    db.execute_batch("INSERT INTO route VALUES(1,0); UPDATE selection SET scope=1")
        .unwrap();
    assert_eq!(inspect(&path, key()), Some(false));
    db.execute_batch("UPDATE route SET paused=1").unwrap();
    assert_eq!(inspect(&path, key()), Some(true));
    db.execute_batch("PRAGMA user_version=2").unwrap();
    assert_eq!(inspect(&path, key()), Some(true));
    db.execute_batch("PRAGMA user_version=4").unwrap();
    for status in ["queued", "pending", "submitting", "unknown"] {
        db.execute("INSERT INTO outbox VALUES(?)", [status])
            .unwrap();
        assert_eq!(inspect(&path, key()), Some(false));
        db.execute("DELETE FROM outbox", []).unwrap();
    }
}
