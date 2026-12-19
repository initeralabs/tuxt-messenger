// SPDX-License-Identifier: MPL-2.0

use std::{fs, os::unix::fs::MetadataExt, path::Path};

use rusqlite::{Connection, OpenFlags, ffi};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

use crate::{Error, Result};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Create,
    Existing,
}

pub struct Key(pub Zeroizing<[u8; 32]>);

/// Called on the worker. Existing must only retrieve the original secret.
/// Create is explicit setup and must never overwrite an existing secret.
pub trait KeySource: Send + 'static {
    fn load(self, mode: Mode) -> Result<Key>;
}

pub(super) fn keyed(path: &Path, key: &Key) -> Result<Connection> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    if db.is_readonly("main")? {
        return Err(Error::UnsafePath);
    }
    // SAFETY: this thread exclusively owns the live connection. SQLCipher
    // copies exactly 32 bytes during the call. No key appears in SQL text.
    let rc = unsafe { ffi::sqlite3_key(db.handle(), key.0.as_ptr().cast(), 32) };
    if rc != ffi::SQLITE_OK {
        return Err(Error::Cipher);
    }
    // SQLCipher logging is process-wide and defaults to stderr.
    static QUIET: std::sync::OnceLock<Result<()>> = std::sync::OnceLock::new();
    (*QUIET.get_or_init(|| {
        db.query_row("PRAGMA cipher_log_level=NONE", [], |_| Ok(()))?;
        Ok(())
    }))?;
    let version: String = db
        .query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .map_err(|_| Error::Cipher)?;
    if !version.starts_with("4.") {
        return Err(Error::Cipher);
    }
    // Setting a key alone does not authenticate an existing file.
    db.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))
        .map_err(|_| Error::Unreadable)?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY; PRAGMA synchronous=FULL;")?;
    Ok(db)
}

const APPLICATION: i32 = 0x54555854;
const FIRST: &str = include_str!("001.sql");

pub(super) fn initialize(dir: &Path, path: &Path, key: &Key, migration: &str) -> Result<()> {
    let stage = NamedTempFile::new_in(dir)?;
    let mut db = keyed(stage.path(), key)?;
    let tx = db.transaction()?;
    tx.execute_batch(migration)?;
    tx.pragma_update(None, "application_id", APPLICATION)?;
    tx.pragma_update(None, "user_version", 1)?;
    tx.commit()?;
    db.close().map_err(|_| Error::Database)?;
    stage.as_file().sync_all()?;
    stage
        .persist_noclobber(path)
        .map_err(|_| Error::UnsafePath)?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

pub(super) fn open(dir: &Path, mode: Mode, source: impl KeySource) -> Result<Connection> {
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.mode() & 0o7777 != 0o700 {
        return Err(Error::UnsafePath);
    }
    let path = dir.join("history.db");
    for name in [
        "history.db",
        "history.db-wal",
        "history.db-shm",
        "history.db-journal",
    ] {
        match dir.join(name).symlink_metadata() {
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && (mode == Mode::Create || name != "history.db") => {}
            Ok(file)
                if mode == Mode::Existing
                    && file.is_file()
                    && file.uid() == meta.uid()
                    && file.nlink() == 1
                    && file.mode() & 0o7777 == 0o600
                    && (name != "history.db" || file.len() > 0) => {}
            _ => return Err(Error::UnsafePath),
        }
    }
    let key = source.load(mode)?;
    if mode == Mode::Create {
        initialize(dir, &path, &key, FIRST)?;
    }
    let mut db = keyed(&path, &key)?;
    upgrade(&mut db, include_str!("004.sql"))?;
    Ok(db)
}

pub(super) fn upgrade(db: &mut Connection, migration: &str) -> Result<()> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let app: i32 = tx.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    let version: i32 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if app != APPLICATION || !(1..=4).contains(&version) {
        return Err(Error::Schema);
    }
    if version == 1 {
        tx.execute_batch(include_str!("002.sql"))?;
    }
    if version < 3 {
        tx.execute_batch(include_str!("003.sql"))?;
    }
    if version < 4 {
        tx.execute_batch(migration)?;
        tx.pragma_update(None, "user_version", 4)?;
    }
    // Early schema-4 previews also stored unclassified address lists.
    // Repair metadata in the same transaction, including frozen conflicts.
    // Do not rewrite original addresses, clear prior flags or emit alerts.
    tx.execute(
        "UPDATE evidence SET suspected_group=1 WHERE suspected_group=0 AND
        (instr(sender, ',') OR instr(sender, ';')
         OR instr(alternate_sender, ',') OR instr(alternate_sender, ';'))",
        [],
    )?;
    crate::outbox::recover(&tx)?;
    // Resolve the view and its dependencies before publishing the upgrade.
    tx.prepare("SELECT scope,message_id,address,body,observed_ms,ambiguous,outbound,suspected_group FROM history")?;
    tx.prepare("SELECT scope,recipient,body,revision FROM drafts")?;
    tx.prepare("SELECT scope,paused FROM route")?;
    tx.prepare("SELECT delayed FROM outbox")?;
    if tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))? != 4
        || tx.prepare("PRAGMA foreign_key_check")?.exists([])?
        || !tx
            .prepare("SELECT revision,replay_floor FROM selection WHERE singleton=1")?
            .exists([])?
        || tx
            .prepare("SELECT 1 FROM external_messages GROUP BY message_id HAVING min(scope) <> max(scope)")?
            .exists([])?
        || tx
            .prepare("SELECT 1 FROM outbox JOIN evidence USING(message_id)")?
            .exists([])?
        || tx
            .prepare("SELECT 1 FROM outbox JOIN external_messages USING(message_id)")?
            .exists([])?
    {
        return Err(Error::Schema);
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_first_migration_never_publishes_partial_schema() {
        let dir = crate::tests::private();
        let path = dir.path().join("history.db");
        let key = Key(crate::tests::key());
        let invalid = format!("{FIRST} CREATE TABLE messages(id);");
        assert!(initialize(dir.path(), &path, &key, &invalid).is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        initialize(dir.path(), &path, &key, FIRST).unwrap();
        let db = keyed(&path, &key).unwrap();
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn version_one_upgrade_preserves_history_and_rolls_back_on_failure() {
        let dir = crate::tests::private();
        let path = dir.path().join("history.db");
        let key = Key(crate::tests::key());
        initialize(dir.path(), &path, &key, FIRST).unwrap();
        let mut db = keyed(&path, &key).unwrap();
        let id = tuxt_core::MessageId(tuxt_core::Uuid::now_v7());
        let body = tuxt_core::Uuid::now_v7().to_string();
        db.execute("INSERT INTO messages(id) VALUES (?)", [id.0.as_bytes()])
            .unwrap();
        db.execute("INSERT INTO evidence(message_id,conflict,body,service,observed_ms,sender) VALUES (?,0,?,'unknown',1,'   ')",rusqlite::params![id.0.as_bytes(),body]).unwrap();
        db.execute(
            "INSERT INTO changes(message_id) VALUES (?)",
            [id.0.as_bytes()],
        )
        .unwrap();
        let change = crate::records::next_change(&db, 0).unwrap();
        let migration = include_str!("004.sql");
        let invalid = format!("{migration} CREATE TABLE messages(id);");
        assert!(upgrade(&mut db, &invalid).is_err());
        drop(db);
        let mut db = keyed(&path, &key).unwrap();
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            1
        );
        upgrade(&mut db, migration).unwrap();
        let message = crate::records::message(&db, id).unwrap().unwrap();
        assert!(message.original.body == body);
        assert!(message.original.sender.is_none());
        assert!(message.status() == tuxt_core::Status::Ambiguous);
        assert!(crate::records::next_change(&db, 0).unwrap() == change);
    }
}
