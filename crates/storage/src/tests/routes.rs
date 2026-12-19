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
    assert_eq!(store.paused(a.scope).await, Ok(true));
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
    wake.try_recv().unwrap();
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
        let migration = format!("{} {fault}", include_str!("../004.sql"));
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

#[tokio::test]
async fn registry_switch_and_pause_are_durable_and_atomic() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let a = bound(&store).await;
    let b = route(observation().scope);
    assert_eq!(store.paused(a.scope).await, Ok(false));
    let mut duplicate = b.clone();
    duplicate.scope.device = a.scope.device;
    assert_eq!(store.save_route(duplicate).await, Err(Error::Conflict));
    store.save_route(b.clone()).await.unwrap();
    let registry = store.registry().await.unwrap();
    assert!(registry.selected == Some(a.scope) && registry.routes == [a.clone(), b.clone()]);
    assert_eq!(
        store.set_paused(b.scope, false).await,
        Err(Error::WrongRoute)
    );
    store.call(|db|{
        db.execute_batch("CREATE TRIGGER stop_pause BEFORE UPDATE OF paused ON route BEGIN SELECT RAISE(ABORT,'fault'); END;")?;
        Ok(())
    }).await.unwrap();
    assert_eq!(
        store.select_route(b.scope, registry.revision).await,
        Err(Error::Database)
    );
    let unchanged = store.registry().await.unwrap();
    assert!(unchanged.selected == registry.selected && unchanged.revision == registry.revision);
    store
        .call(|db| Ok(db.execute_batch("DROP TRIGGER stop_pause")?))
        .await
        .unwrap();
    store
        .select_route(b.scope, registry.revision)
        .await
        .unwrap();
    store.close().await.unwrap();
    let store = start(&dir, Mode::Existing, &bytes).await;
    let after = store.registry().await.unwrap();
    assert!(after.selected == Some(b.scope) && after.revision == registry.revision + 1);
    assert_eq!(store.paused(b.scope).await, Ok(true));
    store.set_paused(b.scope, false).await.unwrap();
    store.select_route(b.scope, after.revision).await.unwrap();
    assert_eq!(store.paused(b.scope).await, Ok(false));
    store.close().await.unwrap();
}

#[tokio::test]
async fn drafts_compare_revisions_across_clients_phones_and_deletions() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let a = bound(&store).await;
    let b = route(observation().scope);
    store.save_route(b.clone()).await.unwrap();
    let req = request(a.scope);
    let address = req.recipient;
    let marker = req.body;
    assert!(store.draft(a.scope, address.clone()).await.unwrap() == Draft::default());
    let edit = || store.edit_draft(a.scope, address.clone(), 0, Some(marker.clone()));
    let (left, right) = tokio::join!(edit(), edit());
    assert!(matches!(
        (left, right),
        (Ok(_), Err(Error::Conflict)) | (Err(Error::Conflict), Ok(_))
    ));
    assert!(
        store
            .draft(a.scope, request(a.scope).recipient)
            .await
            .unwrap()
            == Draft::default()
    );
    store.select_route(b.scope, 1).await.unwrap();
    assert!(store.draft(a.scope, address.clone()).await.err() == Some(Error::WrongRoute));
    assert!(
        store
            .edit_draft(a.scope, address.clone(), 1, None)
            .await
            .err()
            == Some(Error::WrongRoute)
    );
    assert!(store.draft(b.scope, address.clone()).await.unwrap() == Draft::default());
    store
        .edit_draft(b.scope, address.clone(), 0, Some(token()))
        .await
        .unwrap();
    store.select_route(a.scope, 2).await.unwrap();
    store.close().await.unwrap();
    inspect(dir.path(), marker.as_bytes(), bytes.as_ref());
    inspect(dir.path(), address.as_bytes(), bytes.as_ref());
    let store = start(&dir, Mode::Existing, &bytes).await;
    let saved = store.draft(a.scope, address.clone()).await.unwrap();
    assert!(saved.revision == 1 && saved.body == Some(marker));
    let deleted = store
        .edit_draft(a.scope, address.clone(), 1, None)
        .await
        .unwrap();
    assert!(deleted.revision == 2 && deleted.body.is_none());
    assert!(
        store
            .edit_draft(a.scope, address.clone(), 0, Some(token()))
            .await
            .err()
            == Some(Error::Conflict)
    );
    assert!(store.draft(a.scope, address).await.unwrap() == deleted);
    assert_eq!(store.high_water().await, Ok(0));
    store.close().await.unwrap();
}

#[tokio::test]
async fn queued_consent_survives_restart_but_cannot_cross_a_switch() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let a = bound(&store).await;
    let b = route(observation().scope);
    store.save_route(b.clone()).await.unwrap();
    let req = request(a.scope);
    let (held, fresh) = store.enqueue(req.clone()).await.unwrap();
    assert!(fresh && held.status == SendStatus::Queued);
    assert!(store.prepare(req.clone()).await.err() == Some(Error::Conflict));
    assert!(!store.claim(held.id, a.scope).await.unwrap());
    assert!(store.fail_pending(held.id).await.err() == Some(Error::Conflict));
    let now = request(a.scope);
    let immediate = store.prepare(now.clone()).await.unwrap().0;
    assert!(store.enqueue(now).await.err() == Some(Error::Conflict));
    assert!(!store.claim_queued(immediate.id, a.scope).await.unwrap());
    store.set_paused(a.scope, true).await.unwrap();
    assert!(store.queued(a.scope).await.unwrap().is_empty());
    assert!(!store.claim_queued(held.id, a.scope).await.unwrap());
    store.close().await.unwrap();
    inspect(dir.path(), req.body.as_bytes(), bytes.as_ref());
    let store = start(&dir, Mode::Existing, &bytes).await;
    assert!(store.enqueue(req.clone()).await.unwrap() == (held, false));
    assert!(store.queued(a.scope).await.unwrap().is_empty());
    store.set_paused(a.scope, false).await.unwrap();
    let page = store.snapshot(a.scope, String::new(), 10).await.unwrap();
    assert!(page.rows.iter().all(|r| !r.held));
    let candidates = store.queued(a.scope).await.unwrap();
    assert!(
        candidates.len() == 1
            && candidates[0].0 == held.id
            && candidates[0].1.body == req.body
            && candidates[0].1.recipient == req.recipient
    );
    store.select_route(b.scope, 1).await.unwrap();
    store.set_paused(b.scope, false).await.unwrap();
    assert!(store.queued(b.scope).await.unwrap().is_empty());
    assert!(store.queued(a.scope).await.err() == Some(Error::WrongRoute));
    assert!(!store.claim_queued(held.id, b.scope).await.unwrap());
    assert!(store.cancel(held.id).await.err() == Some(Error::Conflict));
    store.select_route(a.scope, 2).await.unwrap();
    store.set_paused(a.scope, false).await.unwrap();
    assert!(store.queued(a.scope).await.unwrap().is_empty());
    assert!(!store.claim_queued(held.id, a.scope).await.unwrap());
    assert!(store.enqueue(req.clone()).await.unwrap() == (held, false));
    let page = store.snapshot(a.scope, String::new(), 10).await.unwrap();
    assert!(
        page.rows
            .iter()
            .any(|r| r.id == held.id && r.held && r.outbound == Some(SendStatus::Queued))
    );
    let cancelled = store.cancel(held.id).await.unwrap();
    assert!(cancelled.status == SendStatus::Cancelled);
    assert!(store.enqueue(req).await.unwrap() == (cancelled, false));
    store.close().await.unwrap();
}

#[tokio::test]
async fn interrupted_queue_claim_recovers_unknown_once() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let scope = bound(&store).await.scope;
    let req = request(scope);
    let id = store.enqueue(req.clone()).await.unwrap().0.id;
    let (first, second) =
        tokio::join!(store.claim_queued(id, scope), store.claim_queued(id, scope));
    assert_ne!(first.unwrap(), second.unwrap());
    assert!(store.cancel(id).await.err() == Some(Error::Conflict));
    store.close().await.unwrap();
    for _ in 0..2 {
        let store = start(&dir, Mode::Existing, &bytes).await;
        assert!(store.queued(scope).await.unwrap().is_empty());
        assert!(
            store.enqueue(req.clone()).await.unwrap()
                == (
                    Receipt {
                        id,
                        status: SendStatus::Unknown
                    },
                    false
                )
        );
        assert!(store.replay(req.clone()).await.err() == Some(Error::Conflict));
        assert!(!store.claim_queued(id, scope).await.unwrap());
        assert_eq!(store.high_water().await, Ok(3));
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn group_evidence_is_sticky_and_never_creates_a_direct_thread() {
    let dir = private();
    let bytes = key();
    let store = start(&dir, Mode::Create, &bytes).await;
    let mut input = bound_input(&store).await;
    let scope = input.scope;
    let sender = input.evidence.sender.clone().unwrap();
    let (id, new) = store.apply_new(input.clone()).await.unwrap();
    assert!(new);
    input.evidence.body = token();
    assert!(store.apply_new(input.clone()).await.unwrap() == (id, false));
    input.evidence.suspected_group = true;
    assert!(store.apply_new(input.clone()).await.unwrap() == (id, false));
    input.external_id.push(1);
    let (_, new) = store.apply_new(input.clone()).await.unwrap();
    assert!(new);
    input.evidence.suspected_group = false;
    assert!(!store.apply_new(input).await.unwrap().1);
    store.close().await.unwrap();
    let store = start(&dir, Mode::Existing, &bytes).await;
    let page = store.conversations(scope, 10).await.unwrap();
    assert!(page.rows.len() == 2 && page.rows.iter().all(|r| r.suspected_group && r.ambiguous));
    assert!(
        store
            .messages(scope, sender, 10)
            .await
            .unwrap()
            .rows
            .is_empty()
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn version_three_upgrade_retries_without_inventing_queue_consent() {
    let dir = private();
    let bytes = key();
    let path = dir.path().join("history.db");
    let input = observation();
    let a = route(input.scope);
    let b = route(observation().scope);
    let req = request(a.scope);
    let mut db = prior(dir.path(), &Key(bytes.clone()));
    bind_old(&db, &a);
    let incoming = seed(&db, &input);
    let outgoing = send_old(&db, &req, "pending");
    db.execute_batch(include_str!("../003.sql")).unwrap();
    db.execute(
        "INSERT INTO route(scope,locator) VALUES (?,?)",
        params![scope_key(b.scope), b.locator],
    )
    .unwrap();
    db.execute("UPDATE selection SET revision=9", []).unwrap();
    db.pragma_update(None, "user_version", 3).unwrap();

    let interrupted = format!("{} DROP TABLE drafts;", include_str!("../004.sql"));
    assert!(open::upgrade(&mut db, &interrupted).is_err());
    drop(db);
    let db = open::keyed(&path, &Key(bytes.clone())).unwrap();
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
            .unwrap(),
        3
    );
    assert!(
        db.prepare("SELECT 1 FROM history WHERE message_id=? AND outbound='pending'")
            .unwrap()
            .exists([outgoing.0.as_bytes()])
            .unwrap()
    );
    drop(db);
    let store = start(&dir, Mode::Existing, &bytes).await;
    let registry = store.registry().await.unwrap();
    assert!(
        registry.selected == Some(a.scope)
            && registry.revision == 9
            && registry.routes == [a.clone(), b]
    );
    assert!(store.message(incoming).await.unwrap().unwrap().original == input.evidence);
    assert_eq!(store.paused(a.scope).await, Ok(true));
    assert!(
        store.replay(req.clone()).await.unwrap()
            == Some(Receipt {
                id: outgoing,
                status: SendStatus::Failed
            })
    );
    assert!(store.enqueue(req).await.err() == Some(Error::Conflict));
    assert!(store.queued(a.scope).await.unwrap().is_empty());
    assert_eq!(store.high_water().await, Ok(3));
    store.close().await.unwrap();
}

#[tokio::test]
async fn migration_isolates_address_lists_without_a_rescan() {
    for conflict in [false, true] {
        for alternate in [false, true] {
            let dir = private();
            let bytes = key();
            let input = observation();
            let scope = input.scope;
            let db = prior(dir.path(), &Key(bytes.clone()));
            bind_old(&db, &route(scope));
            let id = seed(&db, &input);
            if conflict {
                db.execute(
                    "INSERT INTO evidence SELECT message_id,1,?,sender,NULL,service,source_ms,observed_ms
                     FROM evidence WHERE message_id=?",
                    params![token(), id.0.as_bytes()],
                ).unwrap();
            }
            let list = format!(
                "{}{}{}",
                token(),
                if alternate { ';' } else { ',' },
                token()
            );
            let sender = if alternate {
                input.evidence.sender.unwrap()
            } else {
                list.clone()
            };
            db.execute(
                "UPDATE evidence SET sender=?,alternate_sender=? WHERE message_id=? AND conflict=?",
                params![sender, alternate.then_some(list), id.0.as_bytes(), conflict],
            )
            .unwrap();
            if alternate {
                // Model an already-upgraded preview with missing safety flags.
                db.execute_batch(include_str!("../003.sql")).unwrap();
                db.execute_batch(include_str!("../004.sql")).unwrap();
                db.pragma_update(None, "user_version", 4).unwrap();
            }
            drop(db);
            let store = start(&dir, Mode::Existing, &bytes).await;
            let message = store.message(id).await.unwrap().unwrap();
            assert!(message.original.suspected_group != conflict);
            assert!(message.conflict.is_some_and(|e| e.suspected_group) == conflict);
            let page = store.conversations(scope, 10).await.unwrap();
            assert!(page.rows.len() == 1 && page.rows[0].ambiguous && page.rows[0].suspected_group);
            assert!(
                store
                    .messages(scope, sender, 10)
                    .await
                    .unwrap()
                    .rows
                    .is_empty()
            );
            assert_eq!(store.high_water().await, Ok(1));
            store.close().await.unwrap();
        }
    }
}

#[tokio::test]
async fn submission_receipts_are_bound_to_caller_and_selected_route() {
    let dir = private();
    let store = start(&dir, Mode::Create, &key()).await;
    let a = bound(&store).await.scope;
    let b = route(observation().scope);
    store.save_route(b.clone()).await.unwrap();
    let request = request(a);
    let (queued, _) = store.enqueue(request.clone()).await.unwrap();
    let lookup =
        |scope, caller| store.submission_receipt(scope, caller, request.request_id.clone());
    assert!(lookup(a, token()).await.unwrap().is_none());
    assert!(lookup(a, request.caller.clone()).await.unwrap() == Some((queued, false)));
    store.select_route(b.scope, 1).await.unwrap();
    assert!(lookup(a, request.caller.clone()).await.err() == Some(Error::WrongRoute));
    assert!(
        lookup(b.scope, request.caller.clone())
            .await
            .unwrap()
            .is_none()
    );
    store.select_route(a, 2).await.unwrap();
    assert!(lookup(a, request.caller.clone()).await.unwrap() == Some((queued, true)));
    let cancelled = store.cancel(queued.id).await.unwrap();
    assert!(lookup(a, request.caller.clone()).await.unwrap() == Some((cancelled, false)));
    assert_eq!(store.high_water().await, Ok(2));
    store.close().await.unwrap();
}

#[tokio::test]
async fn outbox_review_pages_are_complete_and_expire_on_change() {
    let dir = private();
    let store = start(&dir, Mode::Create, &key()).await;
    let a = bound(&store).await.scope;
    let b = route(observation().scope);
    store.save_route(b.clone()).await.unwrap();
    let mut expected = Vec::new();
    for _ in 0..101 {
        expected.push(store.enqueue(request(a)).await.unwrap().0.id);
    }
    for state in [
        SendStatus::Accepted,
        SendStatus::Failed,
        SendStatus::Unknown,
    ] {
        let id = store.prepare(request(a)).await.unwrap().0.id;
        assert!(store.claim(id, a).await.unwrap());
        store.finish(id, state).await.unwrap();
        if state == SendStatus::Unknown {
            expected.push(id);
        }
    }
    let first = store.outbox(a, 0, None, 100).await.unwrap();
    assert_eq!(first.rows.len(), 100);
    let seq = Some(first.sequence);
    let last = store.outbox(a, 100, seq, 100).await.unwrap();
    assert_eq!(last.rows.len(), 2);
    for row in first.rows.iter().chain(&last.rows) {
        let index = expected.iter().position(|id| *id == row.id).unwrap();
        expected.swap_remove(index);
        assert!(!row.held);
    }
    assert!(expected.is_empty());
    assert!(store.outbox(a, 100, None, 100).await.err() == Some(Error::Invalid));
    let queued = first
        .rows
        .iter()
        .find(|row| row.outbound == Some(SendStatus::Queued))
        .unwrap();
    store.cancel(queued.id).await.unwrap();
    assert!(store.outbox(a, 100, seq, 100).await.err() == Some(Error::Expired));
    store.select_route(b.scope, 1).await.unwrap();
    assert!(store.outbox(a, 0, None, 100).await.err() == Some(Error::WrongRoute));
    assert!(
        store
            .outbox(b.scope, 0, None, 100)
            .await
            .unwrap()
            .rows
            .is_empty()
    );
    store.select_route(a, 2).await.unwrap();
    let fresh = store.outbox(a, 0, None, 200).await.unwrap();
    assert_eq!(fresh.rows.len(), 101);
    assert_eq!(fresh.rows.iter().filter(|row| row.held).count(), 100);
    store.close().await.unwrap();
}
