// SPDX-License-Identifier: MPL-2.0

use super::*;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};
use tempfile::TempDir;
use tuxt_core::{Evidence, Service, Status, Uuid};
use tuxt_map::Handle;
use zeroize::Zeroizing;

#[derive(Clone)]
struct Fake(Mode, Result<Zeroizing<[u8; 32]>>);

impl KeySource for Fake {
    fn load(self, mode: Mode) -> Result<Key> {
        assert!(self.0 == mode);
        self.1.map(Key)
    }
}

pub(super) fn private() -> TempDir {
    tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

fn token() -> String {
    Uuid::now_v7().to_string()
}

pub(super) fn key() -> Zeroizing<[u8; 32]> {
    use std::io::Read;
    let mut bytes = Zeroizing::new([0; 32]);
    fs::File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut *bytes)
        .unwrap();
    bytes
}

async fn start(dir: &TempDir, mode: Mode, bytes: &Zeroizing<[u8; 32]>) -> Store {
    Store::open(dir.path().into(), mode, Fake(mode, Ok(bytes.clone())))
        .await
        .unwrap()
}

mod routes;

async fn bound_input(store: &Store) -> Observation {
    Observation {
        scope: bound(store).await.scope,
        ..observation()
    }
}

fn observation() -> Observation {
    Observation {
        scope: Scope {
            provider: Uuid::now_v7(),
            account: Uuid::now_v7(),
            device: Uuid::now_v7(),
            store: Uuid::now_v7(),
        },
        external_id: Uuid::now_v7().as_bytes().to_vec(),
        checkpoint: 1,
        evidence: Evidence {
            suspected_group: false,
            body: token(),
            sender: Some(token()),
            alternate_sender: None,
            service: Service::Unknown,
            source_ms: Some(100),
            observed_ms: 200,
        },
    }
}

#[tokio::test]
async fn restart_recovers_message_progress_and_ordered_changes() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let mut input = bound_input(&store).await;
    input.evidence.alternate_sender = Some(token());
    let id = store.apply(input.clone()).await.unwrap();
    store.close().await.unwrap();

    let store = start(&dir, Mode::Existing, &bytes).await;
    let saved = store.message(id).await.unwrap().unwrap();
    assert!(
        saved.id == id && saved.original == input.evidence && saved.status() == Status::Ambiguous
    );
    assert!(store.next_change(0).await.unwrap() == Some(Change { sequence: 1, id }));
    assert_eq!(store.checkpoint(input.scope).await.unwrap(), Some(1));
    let mut rx = store.subscribe();
    input.checkpoint = u64::MAX;
    input.evidence.observed_ms += 1;
    assert!(store.apply(input.clone()).await.unwrap() == id);
    assert!(store.next_change(1).await.unwrap().is_none());
    input.checkpoint = 3;
    input.external_id = Uuid::now_v7().as_bytes().to_vec();
    let other = store.apply(input.clone()).await.unwrap();
    assert!(id != other);
    assert_eq!(store.checkpoint(input.scope).await.unwrap(), Some(u64::MAX));
    rx.try_recv().unwrap();
    let change = store.next_change(1).await.unwrap().unwrap();
    assert!(change.id == other && change.sequence == 2);
    assert!(store.next_change(2).await.unwrap().is_none());
    store.close().await.unwrap();
}

#[tokio::test]
async fn canonical_provider_ids_only_match_in_one_scope() {
    let dir = private();
    let store = start(&dir, Mode::Create, &key()).await;
    let mut input = bound_input(&store).await;
    let numeric = 0xabu64;
    let canonical = |s: String| Handle::parse(&s).unwrap().numeric().to_be_bytes().to_vec();
    input.external_id = canonical(format!("{numeric:x}"));
    let id = store.apply(input.clone()).await.unwrap();
    input.external_id = canonical(format!("{numeric:016X}"));
    assert!(store.apply(input.clone()).await.unwrap() == id);
    let scope = input.scope;
    let mut ids = vec![id];
    for (revision, variant) in [
        Scope {
            provider: Uuid::now_v7(),
            ..scope
        },
        Scope {
            account: Uuid::now_v7(),
            ..scope
        },
        Scope {
            device: Uuid::now_v7(),
            ..scope
        },
        Scope {
            store: Uuid::now_v7(),
            ..scope
        },
        scope,
    ]
    .into_iter()
    .enumerate()
    {
        input.scope = variant;
        if variant == scope {
            store
                .select_route(scope, revision as i64 + 1)
                .await
                .unwrap();
            input.external_id = canonical(format!("{:x}", u64::MAX));
        } else {
            // Exercise all four identity dimensions below the device
            // registry, whose public selector requires a unique device.
            store
                .call(move |db| {
                    db.execute(
                        "INSERT INTO route(scope,locator) VALUES (?,?)",
                        rusqlite::params![records::scope_key(variant), token()],
                    )?;
                    Ok(())
                })
                .await
                .unwrap();
            store
                .select_route(variant, revision as i64 + 1)
                .await
                .unwrap();
            assert!(store.checkpoint(variant).await.unwrap().is_none());
        }
        let new = store.apply(input.clone()).await.unwrap();
        assert!(!ids.contains(&new));
        ids.push(new);
    }
    store.close().await.unwrap();
}

#[tokio::test]
async fn enrichment_and_first_conflict_each_publish_once() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let mut rx = store.subscribe();
    let mut input = bound_input(&store).await;
    let mut partial = input.clone();
    partial.evidence.sender = None;
    let id = store.apply(partial).await.unwrap();
    let original = input.evidence.clone();
    for _ in 0..2 {
        store.apply(input.clone()).await.unwrap();
    }
    input.evidence.body = token();
    for _ in 0..2 {
        store.apply(input.clone()).await.unwrap();
    }
    for sequence in 1..=3 {
        rx.try_recv().unwrap();
        assert!(store.next_change(sequence - 1).await.unwrap() == Some(Change { sequence, id }));
    }
    assert!(rx.try_recv().is_err());
    store.close().await.unwrap();
    let store = start(&dir, Mode::Existing, &bytes).await;
    let saved = store.message(id).await.unwrap().unwrap();
    assert!(saved.original == original && saved.conflict == Some(input.evidence));
    assert!(saved.status() == Status::Ambiguous);
    store.close().await.unwrap();
}

#[tokio::test]
async fn deferred_constraint_aborts_commit_without_publication() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let mut rx = store.subscribe();
    let input = bound_input(&store).await;
    store.call(|db| {
        db.execute_batch("CREATE TABLE fault(id BLOB REFERENCES messages(id) DEFERRABLE INITIALLY DEFERRED);
            CREATE TRIGGER fail AFTER INSERT ON changes BEGIN INSERT INTO fault VALUES(zeroblob(16)); END;")?;
        Ok(())
    }).await.unwrap();
    assert!(matches!(
        store.apply(input.clone()).await,
        Err(Error::Database)
    ));
    assert!(rx.try_recv().is_err());
    store.close().await.unwrap();
    let store = start(&dir, Mode::Existing, &bytes).await;
    assert!(store.checkpoint(input.scope).await.unwrap().is_none());
    assert!(store.next_change(0).await.unwrap().is_none());
    store
        .call(|db| {
            for table in ["messages", "evidence", "external_messages"] {
                assert_eq!(
                    db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))?,
                    0
                );
            }
            db.execute_batch("DROP TRIGGER fail; DROP TABLE fault;")?;
            Ok(())
        })
        .await
        .unwrap();
    store.apply(input).await.unwrap();
    assert_eq!(store.next_change(0).await.unwrap().unwrap().sequence, 1);
    store.close().await.unwrap();
}

#[tokio::test]
async fn unavailable_and_wrong_keys_never_replace_history() {
    let dir = private();
    let path = dir.path().join("history.db");
    let bytes = key();
    for mode in [Mode::Create, Mode::Existing] {
        for error in [Error::Locked, Error::Unavailable, Error::MissingKey] {
            let result = Store::open(dir.path().into(), mode, Fake(mode, Err(error))).await;
            assert!(result.err() == Some(error));
        }
        if mode == Mode::Create {
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
            let store = start(&dir, mode, &bytes).await;
            store.apply(bound_input(&store).await).await.unwrap();
            store.close().await.unwrap();
        }
    }
    let before = fs::read(&path).unwrap();
    for (mode, error) in [
        (Mode::Existing, Error::Unreadable),
        (Mode::Create, Error::UnsafePath),
    ] {
        let result = Store::open(dir.path().into(), mode, Fake(mode, Ok(key()))).await;
        assert!(result.err() == Some(error));
    }
    assert!(fs::read(&path).unwrap() == before);
    let store = start(&dir, Mode::Existing, &bytes).await;
    assert!(store.next_change(0).await.unwrap().is_some());
    store.close().await.unwrap();
}

#[tokio::test]
async fn reject_missing_empty_plaintext_and_insecure_paths() {
    let dir = private();
    let path = dir.path().join("history.db");
    let existing = || {
        Store::open(
            dir.path().into(),
            Mode::Existing,
            Fake(Mode::Existing, Ok(key())),
        )
    };
    assert!(existing().await.is_err());
    assert!(!path.exists());
    fs::File::create(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(existing().await.is_err());
    Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE unrelated(id);")
        .unwrap();
    let before = fs::read(&path).unwrap();
    assert!(existing().await.err() == Some(Error::Unreadable));
    assert!(fs::read(&path).unwrap() == before);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(existing().await.err() == Some(Error::UnsafePath));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(existing().await.err() == Some(Error::UnsafePath));
}

fn absent(bytes: &[u8], marker: &[u8]) {
    assert!(
        !bytes.windows(marker.len()).any(|part| part == marker),
        "sensitive marker detected"
    );
}

fn inspect(dir: &Path, marker: &[u8], bytes: &[u8]) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        assert_eq!(entry.metadata().unwrap().mode() & 0o777, 0o600);
        let data = fs::read(entry.path()).unwrap();
        absent(&data, marker);
        absent(&data, bytes);
        absent(&data, b"SQLite format 3");
    }
}

// Pass generated secrets through a private pipe. Never echo child output,
// including when a privacy assertion or native library fails.
#[tokio::test]
async fn crash_recovery_and_plaintext_scan() {
    if std::env::var_os("TUXT_CRASH_TEST").is_some() {
        interrupt_migration().await;
    }
    for version in [2, 3] {
        crash_and_retry(version).await;
    }
}

async fn crash_and_retry(version: i32) {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let dir = private();
    let bytes = key();
    let marker = token();
    if version == 2 {
        routes::before_crash(dir.path(), &Key(bytes.clone()), &marker);
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::crash_recovery_and_plaintext_scan",
            "--nocapture",
        ])
        .env("TUXT_CRASH_TEST", version.to_string())
        .env("SQLITE_TMPDIR", dir.path())
        .env("TMPDIR", dir.path())
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(bytes.as_ref()).unwrap();
    pipe.write_all(marker.as_bytes()).unwrap();
    drop(pipe);
    let output = child.wait_with_output().unwrap();
    for stream in [&output.stdout, &output.stderr] {
        absent(stream, marker.as_bytes());
        absent(stream, bytes.as_ref());
    }
    assert_eq!(output.status.code(), Some(73));
    assert!(
        dir.path()
            .join("history.db-journal")
            .metadata()
            .unwrap()
            .len()
            > 512
    );
    inspect(dir.path(), marker.as_bytes(), bytes.as_ref());
    if version == 2 {
        let db = open::keyed(&dir.path().join("history.db"), &Key(bytes.clone())).unwrap();
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            2
        );
        assert!(
            db.prepare("SELECT 1 FROM outbox WHERE status='submitting' AND (SELECT count(*) FROM changes)=2")
                .unwrap().exists([]).unwrap()
        );
        assert!(
            db.prepare("SELECT singleton FROM route")
                .unwrap()
                .exists([])
                .unwrap()
        );
    }
    let store = start(&dir, Mode::Existing, &bytes).await;
    let change = store.next_change(0).await.unwrap().unwrap();
    let saved = store.message(change.id).await.unwrap().unwrap();
    assert!(saved.original.body == marker && saved.original.sender.as_ref() == Some(&marker));
    if version == 2 {
        let id = store.next_change(1).await.unwrap().unwrap().id;
        assert!(store.next_change(2).await.unwrap() == Some(Change { sequence: 3, id }));
        let scope = store.route().await.unwrap().unwrap().scope;
        let page = store.snapshot(scope, String::new(), 10).await.unwrap();
        assert!(
            page.sequence == 3
                && page
                    .rows
                    .iter()
                    .any(|r| r.id == id && r.outbound == Some(SendStatus::Unknown))
        );
        assert!(!store.claim(id, scope).await.unwrap());
    }
    store.close().await.unwrap();
    inspect(dir.path(), marker.as_bytes(), bytes.as_ref());
}

async fn interrupt_migration() -> ! {
    use std::io::Read;
    let dir = std::env::current_dir().unwrap();
    let mut bytes = Zeroizing::new([0; 32]);
    std::io::stdin().read_exact(&mut *bytes).unwrap();
    let mut marker = String::new();
    std::io::stdin().read_to_string(&mut marker).unwrap();
    assert_eq!(marker.len(), 36);
    if std::env::var("TUXT_CRASH_TEST").unwrap() == "2" {
        let mut db = open::keyed(&dir.join("history.db"), &Key(bytes)).unwrap();
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        tx.execute_batch(include_str!("003.sql")).unwrap();
        tx.execute_batch(include_str!("004.sql")).unwrap();
        tx.pragma_update(None, "user_version", 4).unwrap();
        outbox::recover(&tx).unwrap();
        tx.cache_flush().unwrap();
        std::process::exit(73)
    }
    let store = Store::open(
        dir.clone(),
        Mode::Create,
        Fake(Mode::Create, Ok(bytes.clone())),
    )
    .await
    .unwrap();
    let mut input = bound_input(&store).await;
    input.evidence.body = marker.clone();
    input.evidence.sender = Some(marker.clone());
    input.external_id = marker.as_bytes().to_vec();
    store.apply(input.clone()).await.unwrap();
    let wrong = Store::open(dir.clone(), Mode::Existing, Fake(Mode::Existing, Ok(key()))).await;
    assert!(wrong.err() == Some(Error::Unreadable));
    store
        .call(|db| {
            assert_eq!(
                db.query_row("PRAGMA temp_store", [], |r| r.get::<_, i32>(0))?,
                2
            );
            db.execute_batch(
                "CREATE TEMP TABLE scratch AS SELECT * FROM evidence;
            PRAGMA journal_mode=WAL;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    input.external_id.push(0);
    store.apply(input).await.unwrap();
    assert!(dir.join("history.db-wal").metadata().unwrap().len() > 32);
    inspect(&dir, marker.as_bytes(), bytes.as_ref());
    store
        .call(|db| {
            db.execute_batch(
                "PRAGMA journal_mode=DELETE;
            BEGIN IMMEDIATE; DROP TABLE evidence; PRAGMA user_version=5;",
            )?;
            db.cache_flush()?;
            Ok(())
        })
        .await
        .unwrap();
    // Bypass destructors with an open transaction and a hot rollback journal.
    std::process::exit(73)
}

#[tokio::test]
async fn unknown_schema_is_left_in_place() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    store
        .call(|db| {
            db.pragma_update(None, "user_version", 5)?;
            Ok(())
        })
        .await
        .unwrap();
    store.close().await.unwrap();
    let path = dir.path().join("history.db");
    let before = fs::read(&path).unwrap();
    let result = Store::open(
        dir.path().into(),
        Mode::Existing,
        Fake(Mode::Existing, Ok(bytes)),
    )
    .await;
    assert!(result.err() == Some(Error::Schema));
    assert!(fs::read(path).unwrap() == before);
}

#[tokio::test]
async fn concurrent_replays_serialize_and_keep_one_event() {
    let dir = private();
    let store = start(&dir, Mode::Create, &key()).await;
    let input = bound_input(&store).await;
    let mut replay = input.clone();
    replay.checkpoint += 1;
    let (first, second) = tokio::join!(store.apply(input.clone()), store.apply(replay));
    assert!(first.unwrap() == second.unwrap());
    assert_eq!(store.checkpoint(input.scope).await.unwrap(), Some(2));
    assert!(store.next_change(1).await.unwrap().is_none());
    store.close().await.unwrap();
}

fn request(scope: Scope) -> SendRequest {
    SendRequest {
        caller: token(),
        request_id: token(),
        scope,
        recipient: format!("{}@{}.invalid", token(), token()),
        body: token(),
    }
}

async fn bound(store: &Store) -> Route {
    let route = Route {
        scope: observation().scope,
        locator: token(),
    };
    store.bind(route.clone()).await.unwrap();
    route
}

#[tokio::test]
async fn intent_claim_and_outcome_survive_replays() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let route = bound(&store).await;
    let scope = route.scope;
    let req = request(scope);
    let mut invalid = req.clone();
    invalid.recipient.push_str(&req.recipient);
    assert!(store.prepare(invalid).await.err() == Some(Error::Invalid));
    let (a, b) = tokio::join!(store.prepare(req.clone()), store.prepare(req.clone()));
    let ((receipt, fresh), (replay, other)) = (a.unwrap(), b.unwrap());
    assert!(fresh != other && replay == receipt);
    assert_eq!(receipt.status, SendStatus::Pending);
    let mut conflict = req.clone();
    conflict.body = token();
    assert!(store.prepare(conflict).await.err() == Some(Error::Conflict));
    let id = receipt.id;
    assert_eq!(
        store.claim(id, observation().scope).await,
        Err(Error::WrongRoute)
    );
    let (a, b) = tokio::join!(store.claim(id, scope), store.claim(id, scope));
    assert_ne!(a.unwrap(), b.unwrap());
    assert!(store.cancel(id).await.err() == Some(Error::Conflict));
    let accepted = store.finish(id, SendStatus::Accepted).await.unwrap();
    assert_eq!(store.high_water().await.unwrap(), 3);
    store.close().await.unwrap();

    let store = start(&dir, Mode::Existing, &bytes).await;
    assert!(store.route().await.unwrap() == Some(route));
    assert!(store.replay(req.clone()).await.unwrap() == Some(accepted));
    assert!(store.prepare(req.clone()).await.unwrap() == (accepted, false));
    assert!(!store.claim(id, scope).await.unwrap());
    let mut independent = req;
    independent.caller = token();
    let (new, fresh) = store.prepare(independent).await.unwrap();
    assert!(fresh && new.id != id);
    assert_eq!(
        store.cancel(new.id).await.unwrap().status,
        SendStatus::Cancelled
    );
    assert!(!store.claim(new.id, scope).await.unwrap());
    assert_eq!(store.high_water().await.unwrap(), 5);
    assert!(store.fail_pending(new.id).await.err() == Some(Error::Conflict));
    let before_claim = request(scope);
    let (last, _) = store.prepare(before_claim.clone()).await.unwrap();
    assert_eq!(
        store.fail_pending(last.id).await.unwrap().status,
        SendStatus::Failed
    );
    assert!(!store.claim(last.id, scope).await.unwrap());
    assert!(!store.prepare(before_claim).await.unwrap().1);
    store.close().await.unwrap();
}

async fn event_fault(store: &Store, enabled: bool) {
    store.call(move |db|{
        db.execute_batch(if enabled {
            "CREATE TEMP TRIGGER fault BEFORE INSERT ON changes BEGIN SELECT RAISE(ABORT,'fault'); END;"
        }else{"DROP TRIGGER fault;"})?;
        Ok(())
    }).await.unwrap();
}

#[tokio::test]
async fn faults_at_each_send_commit_never_retry_interrupted_submission() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let scope = bound(&store).await.scope;
    let mut rx = store.subscribe();
    let req = request(scope);
    event_fault(&store, true).await;
    assert!(store.prepare(req.clone()).await.err() == Some(Error::Database));
    assert!(store.replay(req.clone()).await.unwrap().is_none());
    assert!(rx.try_recv().is_err());
    event_fault(&store, false).await;
    let id = store.prepare(req.clone()).await.unwrap().0.id;
    event_fault(&store, true).await;
    assert_eq!(store.claim(id, scope).await, Err(Error::Database));
    assert_eq!(
        store.replay(req.clone()).await.unwrap().unwrap().status,
        SendStatus::Pending
    );
    event_fault(&store, false).await;
    let other = request(scope);
    store.prepare(other.clone()).await.unwrap();
    assert!(store.claim(id, scope).await.unwrap());
    event_fault(&store, true).await;
    assert!(store.finish(id, SendStatus::Accepted).await.err() == Some(Error::Database));
    assert_eq!(store.high_water().await.unwrap(), 3);
    store.close().await.unwrap();
    for _ in 0..2 {
        let store = start(&dir, Mode::Existing, &bytes).await;
        assert_eq!(store.high_water().await.unwrap(), 5);
        for (input, status) in [(&req, SendStatus::Unknown), (&other, SendStatus::Failed)] {
            let (receipt, new) = store.prepare(input.clone()).await.unwrap();
            assert!(!new && receipt.status == status);
            assert!(!store.claim(receipt.id, scope).await.unwrap());
        }
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn encrypted_history_search_groups_exact_addresses_and_isolates_uncertainty() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let route = bound(&store).await;
    let scope = route.scope;
    let req = request(scope);
    let (receipt, _) = store.prepare(req.clone()).await.unwrap();
    let address = req.recipient.clone();
    let contact = Contact {
        name: token(),
        address: address.clone(),
    };
    store
        .replace_contacts(scope, vec![contact.clone()])
        .await
        .unwrap();
    assert!(
        store
            .replace_contacts(
                scope,
                vec![Contact {
                    name: token(),
                    address: String::new()
                }]
            )
            .await
            .is_err()
    );
    let mut inbound = observation();
    inbound.scope = scope;
    inbound.evidence.sender = Some(address.clone());
    store.apply(inbound.clone()).await.unwrap();
    inbound.external_id.push(1);
    inbound.evidence.alternate_sender = Some(token());
    store.apply(inbound).await.unwrap();
    assert_eq!(
        store
            .bind(Route {
                scope,
                locator: token()
            })
            .await,
        Err(Error::WrongRoute)
    );
    assert!(store.apply(observation()).await.err() == Some(Error::WrongRoute));
    store.close().await.unwrap();
    for marker in [
        &route.locator,
        &req.body,
        &req.request_id,
        &contact.name,
        &address,
    ] {
        inspect(dir.path(), marker.as_bytes(), bytes.as_ref());
    }
    let store = start(&dir, Mode::Existing, &bytes).await;
    let conversations = store.conversations(scope, 10).await.unwrap();
    assert_eq!(conversations.sequence, 4);
    assert_eq!(conversations.rows.len(), 2);
    assert!(conversations.rows.iter().any(|r| r.ambiguous));
    let messages = store.messages(scope, address, 10).await.unwrap();
    assert_eq!(messages.rows.len(), 2);
    assert!(
        messages.rows[0].id == receipt.id && messages.rows[0].outbound == Some(SendStatus::Failed)
    );
    assert_eq!(
        store
            .snapshot(scope, req.body, 10)
            .await
            .unwrap()
            .rows
            .len(),
        1
    );
    assert_eq!(
        store
            .snapshot(scope, contact.name.clone(), 1)
            .await
            .unwrap()
            .rows
            .len(),
        1
    );
    assert!(store.contacts(scope).await.unwrap() == vec![contact]);
    assert!(store.conversations(observation().scope, 10).await.err() == Some(Error::WrongRoute));
    store.close().await.unwrap();
}

#[tokio::test]
async fn snapshot_stops_loading_large_bodies_and_tracks_sender_enrichment() {
    let dir = private();
    let store = start(&dir, Mode::Create, &key()).await;
    let scope = bound(&store).await.scope;
    let mut input = observation();
    input.scope = scope;
    input.evidence.body = token().repeat(12000);
    input.evidence.sender = None;
    for index in 0..5 {
        input.external_id.push(index);
        input.evidence.observed_ms += 1;
        store.apply(input.clone()).await.unwrap();
    }
    let snapshot = store.snapshot(scope, String::new(), 101).await.unwrap();
    assert_eq!(snapshot.rows.len(), 3);
    let id = snapshot.rows[0].id;
    assert!(snapshot.rows[0].ambiguous);
    assert!(store.message(id).await.unwrap().unwrap().status() == Status::Ambiguous);
    input.evidence.sender = Some(token());
    assert!(store.apply(input).await.unwrap() == id);
    let snapshot = store.snapshot(scope, String::new(), 101).await.unwrap();
    assert!(snapshot.rows[0].id == id && !snapshot.rows[0].ambiguous);
    assert!(store.message(id).await.unwrap().unwrap().status() == Status::Received);
    assert_eq!(snapshot.sequence, 6);
    store.close().await.unwrap();
}

#[tokio::test]
async fn blank_senders_stay_separate_and_accept_later_evidence() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let scope = bound(&store).await.scope;
    let mut input = observation();
    input.scope = scope;
    input.evidence.sender = Some(" \t".into());
    store.apply(input.clone()).await.unwrap();
    input.external_id.push(1);
    let id = store.apply(input.clone()).await.unwrap();
    // Simulate an existing row written before blank sender handling.
    store
        .call(move |db| {
            db.execute(
                "UPDATE evidence SET sender=? WHERE message_id=?",
                rusqlite::params![" \t\u{a0}", id.0.as_bytes()],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    store.close().await.unwrap();
    let store = start(&dir, Mode::Existing, &bytes).await;
    let conversations = store.conversations(scope, 10).await.unwrap();
    assert_eq!(conversations.rows.len(), 2);
    assert!(
        conversations
            .rows
            .iter()
            .all(|r| r.ambiguous && r.address.is_none())
    );
    assert!(store.message(id).await.unwrap().unwrap().status() == Status::Ambiguous);
    assert!(
        store
            .messages(scope, " \t".into(), 10)
            .await
            .unwrap()
            .rows
            .is_empty()
    );
    let sender = token();
    input.evidence.sender = Some(sender.clone());
    assert!(store.apply(input).await.unwrap() == id);
    let filtered = store.messages(scope, sender, 10).await.unwrap();
    assert!(filtered.rows.len() == 1 && filtered.rows[0].id == id);
    assert_eq!(filtered.sequence, 3);
    store.close().await.unwrap();
}
