// SPDX-License-Identifier: MPL-2.0

use super::*;
use records::scope_key;
use rusqlite::params;

fn prior(dir: &Path, key: &Key) -> Connection {
    let path = dir.join("history.db");
    open::initialize(dir, &path, key, include_str!("../001.sql")).unwrap();
    let db = open::keyed(&path, key).unwrap();
    db.execute_batch(include_str!("../002.sql")).unwrap();
    db.pragma_update(None, "user_version", 2).unwrap();
    db
}

fn seed(db: &Connection, input: &Observation) -> MessageId {
    let id = MessageId(Uuid::now_v7());
    let key = scope_key(input.scope);
    let bytes = id.0.as_bytes();
    let e = &input.evidence;
    db.execute("INSERT INTO messages VALUES (?)", [bytes])
        .unwrap();
    db.execute(
        "INSERT INTO external_messages VALUES (?,?,?)",
        params![key, input.external_id, bytes],
    )
    .unwrap();
    db.execute(
        "INSERT INTO evidence VALUES (?,0,?,?,?,'unknown',?,?)",
        params![
            bytes,
            e.body,
            e.sender,
            e.alternate_sender,
            e.source_ms,
            e.observed_ms
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO progress VALUES (?,?)",
        params![key, input.checkpoint.to_be_bytes()],
    )
    .unwrap();
    db.execute("INSERT INTO changes(message_id) VALUES (?)", [bytes])
        .unwrap();
    id
}

fn bind_old(db: &Connection, a: &Route) {
    db.execute(
        "INSERT INTO route VALUES (1,?,?)",
        params![scope_key(a.scope), a.locator],
    )
    .unwrap();
}

fn send_old(db: &Connection, req: &SendRequest, status: &str) -> MessageId {
    let id = MessageId(Uuid::now_v7());
    let bytes = id.0.as_bytes();
    db.execute("INSERT INTO messages VALUES (?)", [bytes])
        .unwrap();
    db.execute(
        "INSERT INTO outbox VALUES (?,?,?,?,?,?,1,?)",
        params![
            bytes,
            scope_key(req.scope),
            req.caller,
            req.request_id,
            req.recipient,
            req.body,
            status
        ],
    )
    .unwrap();
    db.execute("INSERT INTO changes(message_id) VALUES (?)", [bytes])
        .unwrap();
    id
}

fn route(scope: Scope) -> Route {
    Route {
        scope,
        locator: token(),
    }
}

#[tokio::test]
async fn migrated_history_survives_switch_restart_and_return() {
    let dir = private();
    let bytes = key();
    let mut input = observation();
    input.checkpoint = u64::MAX;
    let a = route(input.scope);
    let b = route(observation().scope);
    let shared = Contact {
        name: token(),
        address: input.evidence.sender.clone().unwrap(),
    };
    let private_name = token();
    let req = request(a.scope);
    let db = prior(dir.path(), &Key(bytes.clone()));
    bind_old(&db, &a);
    let original = seed(&db, &input);
    for name in [&shared.name, &private_name] {
        db.execute(
            "INSERT INTO contacts VALUES (?,?,?)",
            params![scope_key(a.scope), shared.address, name],
        )
        .unwrap();
    }
    let sent = send_old(&db, &req, "accepted");
    let receipt = Receipt {
        id: sent,
        status: SendStatus::Accepted,
    };
    drop(db);
    let store = start(&dir, Mode::Existing, &bytes).await;
    assert!(store.route().await.unwrap() == Some(a.clone()));
    assert!(store.message(original).await.unwrap().unwrap().original == input.evidence);
    for (after, id) in [(0, original), (1, sent)] {
        assert!(
            store.next_change(after).await.unwrap()
                == Some(Change {
                    sequence: after + 1,
                    id
                })
        );
    }
    assert!(store.replay(req.clone()).await.unwrap() == Some(receipt));
    let mut altered = req.clone();
    altered.recipient = request(a.scope).recipient;
    assert!(store.prepare(altered).await.err() == Some(Error::Conflict));
    assert!(store.apply(input.clone()).await.unwrap() == original);
    let before = store.contacts(a.scope).await.unwrap();
    assert_eq!(before.len(), 2);
    let page = store
        .snapshot(a.scope, private_name.clone(), 10)
        .await
        .unwrap();
    assert!(page.sequence == 2 && page.rows.len() == 1 && page.rows[0].id == original);
    store.save_route(b.clone()).await.unwrap();
    store.save_route(b.clone()).await.unwrap();
    assert!(store.route().await.unwrap() == Some(a.clone()));
    let pending = request(a.scope);
    let held = store.prepare(pending.clone()).await.unwrap().0;
    let mut wake = store.subscribe();
    store.select_route(b.scope, 0).await.unwrap();
    store.select_route(b.scope, 1).await.unwrap();
    assert!(wake.try_recv().is_err());
    assert!(store.next_change(0).await.err() == Some(Error::Expired));
    assert!(store.message(original).await.unwrap().is_none());
    assert!(store.apply(input.clone()).await.err() == Some(Error::WrongRoute));
    assert_eq!(store.checkpoint(a.scope).await, Err(Error::WrongRoute));
    assert_eq!(store.checkpoint(b.scope).await, Ok(None));
    assert!(store.contacts(a.scope).await.is_err());
    assert!(store.contacts(b.scope).await.unwrap().is_empty());
    assert!(store.replace_contacts(a.scope, vec![]).await.is_err());
    assert!(store.conversations(a.scope, 10).await.is_err());
    assert!(
        store
            .messages(a.scope, shared.address.clone(), 10)
            .await
            .is_err()
    );
    assert!(store.snapshot(a.scope, String::new(), 10).await.is_err());
    assert!(
        store
            .snapshot(b.scope, String::new(), 10)
            .await
            .unwrap()
            .rows
            .is_empty()
    );
    assert!(store.replay(req.clone()).await.err() == Some(Error::WrongRoute));
    assert!(store.prepare(pending.clone()).await.err() == Some(Error::WrongRoute));
    assert_eq!(store.claim(held.id, a.scope).await, Err(Error::WrongRoute));
    assert_eq!(store.claim(held.id, b.scope).await, Ok(false));
    assert!(store.cancel(held.id).await.is_err());
    assert!(store.fail_pending(held.id).await.is_err());
    assert!(store.finish(held.id, SendStatus::Accepted).await.is_err());
    let mut reuse = req.clone();
    reuse.scope = b.scope;
    assert!(store.replay(reuse.clone()).await.err() == Some(Error::Conflict));
    assert!(store.prepare(reuse).await.err() == Some(Error::Conflict));
    assert_eq!(store.high_water().await.unwrap(), 3);

    store
        .replace_contacts(b.scope, vec![shared.clone()])
        .await
        .unwrap();
    let mut second = input.clone();
    second.scope = b.scope;
    second.checkpoint = 7;
    let other = store.apply(second.clone()).await.unwrap();
    assert!(other != original && store.apply(second.clone()).await.unwrap() == other);
    second.external_id.push(1);
    second.evidence.alternate_sender = Some(token());
    let ambiguous = store.apply(second).await.unwrap();
    assert!(
        store
            .snapshot(b.scope, req.body.clone(), 10)
            .await
            .unwrap()
            .rows
            .is_empty()
    );
    let page = store.conversations(b.scope, 10).await.unwrap();
    assert!(page.sequence == 5 && page.rows.len() == 2);
    assert!(page.rows.iter().any(|r| r.id == ambiguous && r.ambiguous));
    let direct = store
        .messages(b.scope, shared.address.clone(), 10)
        .await
        .unwrap();
    assert!(direct.rows.len() == 1 && direct.rows[0].id == other);
    assert!(
        store
            .snapshot(b.scope, private_name, 10)
            .await
            .unwrap()
            .rows
            .is_empty()
    );
    assert!(
        store.next_change(3).await.unwrap()
            == Some(Change {
                sequence: 4,
                id: other
            })
    );
    store.close().await.unwrap();
    for marker in [
        &a.locator,
        &b.locator,
        &shared.name,
        &input.evidence.body,
        &req.body,
        &req.request_id,
    ] {
        inspect(dir.path(), marker.as_bytes(), bytes.as_ref());
    }

    let store = start(&dir, Mode::Existing, &bytes).await;
    assert!(store.route().await.unwrap() == Some(b.clone()));
    assert!(store.contacts(b.scope).await.unwrap() == vec![shared.clone()]);
    assert_eq!(store.checkpoint(b.scope).await, Ok(Some(7)));
    assert!(store.next_change(5).await.err() == Some(Error::Expired));
    let page = store.snapshot(b.scope, shared.name, 10).await.unwrap();
    assert!(
        page.sequence == 6
            && page.rows.len() == 2
            && page.rows.iter().all(|r| r.id == other || r.id == ambiguous)
    );
    store.select_route(a.scope, 1).await.unwrap();
    assert!(store.message(other).await.unwrap().is_none());
    assert!(store.apply(input.clone()).await.unwrap() == original);
    assert!(store.message(original).await.unwrap().unwrap().original == input.evidence);
    assert_eq!(store.checkpoint(a.scope).await, Ok(Some(u64::MAX)));
    assert!(store.contacts(a.scope).await.unwrap() == before);
    assert!(store.prepare(req).await.unwrap() == (receipt, false));
    assert!(
        store.replay(pending).await.unwrap()
            == Some(Receipt {
                id: held.id,
                status: SendStatus::Failed
            })
    );
    assert_eq!(store.high_water().await.unwrap(), 6);
    store.close().await.unwrap();
}

#[tokio::test]
async fn competing_switches_and_old_admissions_fail_closed() {
    let dir = private();
    let store = start(&dir, Mode::Create, &key()).await;
    let a = bound(&store).await;
    let b = route(observation().scope);
    let c = route(observation().scope);
    assert_eq!(store.select_route(b.scope, 1).await, Err(Error::WrongRoute));
    assert_eq!(
        store.save_route(route(a.scope)).await,
        Err(Error::WrongRoute)
    );
    assert_eq!(
        store
            .save_route(Route {
                scope: b.scope,
                locator: a.locator.to_ascii_uppercase()
            })
            .await,
        Err(Error::Conflict)
    );
    store.save_route(b.clone()).await.unwrap();
    store.save_route(c.clone()).await.unwrap();
    assert_eq!(store.bind(b.clone()).await, Err(Error::WrongRoute));
    let id = store.prepare(request(a.scope)).await.unwrap().0.id;
    let req = request(a.scope);
    let pending = store.prepare(req.clone()).await.unwrap().0;
    let held = pending.id;
    assert!(store.claim(id, a.scope).await.unwrap());
    assert_eq!(store.select_route(b.scope, 1).await, Err(Error::Conflict));
    assert!(store.route().await.unwrap() == Some(a.clone()));
    store.finish(id, SendStatus::Unknown).await.unwrap();
    let (left, right) = tokio::join!(
        store.select_route(b.scope, 1),
        store.select_route(c.scope, 1)
    );
    assert!(matches!(
        (left, right),
        (Ok(()), Err(Error::Conflict)) | (Err(Error::Conflict), Ok(()))
    ));
    store.select_route(a.scope, 2).await.unwrap();
    assert_eq!(store.select_route(b.scope, 1).await, Err(Error::Conflict));
    let sequence = store.high_water().await.unwrap();
    assert!(store.next_change(0).await.err() == Some(Error::Expired));
    assert!(store.fail_pending(held).await.err() == Some(Error::Conflict));
    assert!(store.replay(req).await.unwrap() == Some(pending));
    assert_eq!(
        store
            .snapshot(a.scope, String::new(), 10)
            .await
            .unwrap()
            .sequence,
        sequence
    );
    assert!(!store.claim(held, a.scope).await.unwrap());
    assert!(!store.claim(id, a.scope).await.unwrap());
    assert_eq!(
        store.cancel(held).await.unwrap().status,
        SendStatus::Cancelled
    );
    assert!(
        store.next_change(sequence).await.unwrap()
            == Some(Change {
                sequence: sequence + 1,
                id: held
            })
    );
    store.close().await.unwrap();
}

pub(super) fn before_crash(dir: &Path, key: &Key, marker: &str) {
    let db = prior(dir, key);
    let mut input = observation();
    input.evidence.body = marker.into();
    input.evidence.sender = Some(marker.into());
    bind_old(
        &db,
        &Route {
            scope: input.scope,
            locator: marker.into(),
        },
    );
    seed(&db, &input);
    send_old(&db, &request(input.scope), "submitting");
}

#[tokio::test]
async fn unbound_history_is_retained_but_never_adopted() {
    let dir = private();
    let bytes = key();
    let db = prior(dir.path(), &Key(bytes.clone()));
    let input = observation();
    let id = seed(&db, &input);
    drop(db);
    let store = start(&dir, Mode::Existing, &bytes).await;
    assert!(store.route().await.unwrap().is_none());
    assert!(store.message(id).await.unwrap().is_none());
    assert!(store.next_change(0).await.err() == Some(Error::Expired));
    assert_eq!(store.checkpoint(input.scope).await, Err(Error::WrongRoute));
    assert!(store.apply(input.clone()).await.err() == Some(Error::WrongRoute));
    assert_eq!(store.bind(route(input.scope)).await, Err(Error::Conflict));
    let fresh = bound(&store).await;
    assert!(
        store
            .snapshot(fresh.scope, String::new(), 10)
            .await
            .unwrap()
            .rows
            .is_empty()
    );
    assert!(store.message(id).await.unwrap().is_none());
    store.close().await.unwrap();
    let db = open::keyed(&dir.path().join("history.db"), &Key(bytes)).unwrap();
    assert!(records::message(&db, id).unwrap().unwrap().original == input.evidence);
    assert_eq!(records::checkpoint(&db, input.scope).unwrap(), Some(1));
}

#[tokio::test]
async fn migration_rolls_back_bad_view_and_missing_parent_then_recovers_once() {
    let dir = private();
    let bytes = key();
    let path = dir.path().join("history.db");
    let a = route(observation().scope);
    let db = prior(dir.path(), &Key(bytes.clone()));
    bind_old(&db, &a);
    let mut cases = vec![];
    for (status, expected) in [
        ("pending", SendStatus::Failed),
        ("submitting", SendStatus::Unknown),
        ("failed", SendStatus::Failed),
        ("accepted", SendStatus::Accepted),
        ("cancelled", SendStatus::Cancelled),
        ("unknown", SendStatus::Unknown),
    ] {
        let req = request(a.scope);
        let id = send_old(&db, &req, status);
        cases.push((
            req,
            Receipt {
                id,
                status: expected,
            },
        ));
    }
    drop(db);
    let before = fs::read(&path).unwrap();
    for err in [
        Error::Unavailable,
        Error::Locked,
        Error::MissingKey,
        Error::Unreadable,
    ] {
        let source = if err == Error::Unreadable {
            Ok(key())
        } else {
            Err(err)
        };
        assert!(
            Store::open(
                dir.path().into(),
                Mode::Existing,
                Fake(Mode::Existing, source)
            )
            .await
            .err()
                == Some(err)
        );
        assert!(fs::read(&path).unwrap() == before);
    }
    for fault in [
        "DROP VIEW history; CREATE VIEW history AS SELECT * FROM missing;",
        "PRAGMA defer_foreign_keys=ON; DELETE FROM route;",
        "CREATE TRIGGER fault AFTER INSERT ON changes BEGIN SELECT RAISE(ABORT,'fault'); END;",
    ] {
        let mut db = open::keyed(&path, &Key(bytes.clone())).unwrap();
        let migration = format!("{} {fault}", include_str!("../003.sql"));
        assert!(open::upgrade(&mut db, &migration).is_err());
        drop(db);
        let db = open::keyed(&path, &Key(bytes.clone())).unwrap();
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            2
        );
        assert!(
            db.prepare("SELECT singleton FROM route WHERE locator=?")
                .unwrap()
                .exists([&a.locator])
                .unwrap()
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM history WHERE outbound IN ('pending','submitting')",
                [],
                |r| r.get::<_, i32>(0)
            )
            .unwrap(),
            2
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM changes", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            6
        );
    }
    for _ in 0..2 {
        let store = start(&dir, Mode::Existing, &bytes).await;
        assert_eq!(store.high_water().await.unwrap(), 8);
        for (index, (req, receipt)) in cases.iter().enumerate() {
            let (saved, fresh) = store.prepare(req.clone()).await.unwrap();
            assert!(!fresh && saved == *receipt);
            assert!(!store.claim(saved.id, a.scope).await.unwrap());
            if index < 2 {
                assert!(
                    store
                        .next_change(6 + index as i64)
                        .await
                        .unwrap()
                        .unwrap()
                        .id
                        == saved.id
                );
            }
        }
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn saving_without_selection_never_grants_access_or_dispatch() {
    let dir = private();
    let bytes = key();
    drop(prior(dir.path(), &Key(bytes.clone())));
    let store = start(&dir, Mode::Existing, &bytes).await;
    let a = route(observation().scope);
    let b = route(observation().scope);
    store.save_route(a.clone()).await.unwrap();
    store.save_route(b.clone()).await.unwrap();
    assert!(store.route().await.unwrap().is_none());
    assert!(store.connection_route().await.err() == Some(Error::WrongRoute));
    assert_eq!(store.bind(a.clone()).await, Err(Error::WrongRoute));
    let req = request(a.scope);
    assert!(store.prepare(req.clone()).await.err() == Some(Error::WrongRoute));
    store.select_route(a.scope, 0).await.unwrap();
    let receipt = store.prepare(req.clone()).await.unwrap().0;
    store.select_route(b.scope, 1).await.unwrap();
    let second = store.prepare(request(b.scope)).await.unwrap().0;
    assert!(second.id != receipt.id);
    assert_eq!(
        store.cancel(second.id).await.unwrap().status,
        SendStatus::Cancelled
    );
    store.select_route(a.scope, 2).await.unwrap();
    assert!(store.prepare(req.clone()).await.unwrap() == (receipt, false));
    assert!(!store.claim(receipt.id, a.scope).await.unwrap());
    assert!(store.cancel(second.id).await.is_err());
    assert!(store.next_change(4).await.err() == Some(Error::Expired));
    store.close().await.unwrap();
}

#[tokio::test]
async fn aliases_preserve_one_history_row_and_one_owner() {
    let dir = private();
    let bytes = key();
    let path = dir.path().join("history.db");
    let original = observation();
    let mut alias = original.clone();
    alias.external_id.push(1);
    let db = prior(dir.path(), &Key(bytes.clone()));
    bind_old(&db, &route(original.scope));
    let id = seed(&db, &original);
    let add_mapping = |db: &Connection, scope: Scope| {
        db.execute(
            "INSERT INTO external_messages VALUES (?,?,?)",
            params![scope_key(scope), alias.external_id, id.0.as_bytes()],
        )
        .unwrap();
    };
    let foreign = observation().scope;
    add_mapping(&db, foreign);
    drop(db);
    let reopen = || {
        Store::open(
            dir.path().into(),
            Mode::Existing,
            Fake(Mode::Existing, Ok(bytes.clone())),
        )
    };
    assert!(reopen().await.err() == Some(Error::Schema));
    let db = open::keyed(&path, &Key(bytes.clone())).unwrap();
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db.execute(
            "UPDATE external_messages SET scope=? WHERE scope=?",
            params![scope_key(original.scope), scope_key(foreign)]
        )
        .unwrap(),
        1
    );
    drop(db);
    let store = reopen().await.unwrap();
    assert!(store.apply(original.clone()).await.unwrap() == id);
    assert!(store.apply(alias.clone()).await.unwrap() == id);
    let page = store
        .snapshot(original.scope, String::new(), 10)
        .await
        .unwrap();
    assert!(page.sequence == 1 && page.rows.len() == 1 && page.rows[0].id == id);
    store.close().await.unwrap();
    let db = open::keyed(&path, &Key(bytes.clone())).unwrap();
    add_mapping(&db, foreign);
    drop(db);
    assert!(reopen().await.err() == Some(Error::Schema));
}

#[tokio::test]
async fn claim_and_switch_cannot_both_commit() {
    let dir = private();
    let store = start(&dir, Mode::Create, &key()).await;
    let a = bound(&store).await;
    let b = route(observation().scope);
    store.save_route(b.clone()).await.unwrap();
    let id = store.prepare(request(a.scope)).await.unwrap().0.id;
    let (claim, switch) = tokio::join!(store.claim(id, a.scope), store.select_route(b.scope, 1));
    match (claim, switch) {
        (Ok(true), Err(Error::Conflict)) => {
            assert_eq!(store.high_water().await.unwrap(), 2);
            store.finish(id, SendStatus::Unknown).await.unwrap();
            store.select_route(b.scope, 1).await.unwrap();
        }
        (Err(Error::WrongRoute), Ok(())) => assert_eq!(store.high_water().await.unwrap(), 1),
        _ => panic!("claim and selection failed to serialize"),
    }
    assert!(store.route().await.unwrap() == Some(b));
    store.close().await.unwrap();
}
