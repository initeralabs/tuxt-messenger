// SPDX-License-Identifier: MPL-2.0

use super::*;

async fn another(base: &Path) -> Client {
    Client::connect(base.join("tuxt/tuxt.sock")).await.unwrap()
}

fn choose(id: &str, revision: i64) -> Method {
    Method::SelectDevice {
        device_id: id.into(),
        revision,
    }
}

fn synthetic_locator() -> String {
    Uuid::now_v7().as_bytes()[10..]
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

async fn save(client: &mut Client) -> String {
    let locator = synthetic_locator();
    let response = client
        .call(Method::SaveDevice {
            locator: locator.clone(),
        })
        .await
        .unwrap();
    assert!(
        client
            .call(Method::SaveDevice {
                locator: locator.to_ascii_lowercase()
            })
            .await
            .unwrap()
            == response
    );
    response["device_id"].as_str().unwrap().to_owned()
}

fn queued(id: &str, revision: i64, consent: bool) -> Method {
    Method::Queue {
        request_id: id.into(),
        recipient: format!("{id}@example.invalid"),
        text: id.into(),
        revision,
        consent,
    }
}

#[tokio::test]
async fn switching_expires_equal_cursors_and_pins_across_return() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let a = client.call(Method::Devices).await.unwrap();
    let first = a["devices"][0]["device_id"].as_str().unwrap();
    let b = save(&mut client).await;
    let mut observer = another(base.path()).await;
    let mut stale = another(base.path()).await;
    let watching = tokio::spawn(async move {
        observer
            .call(Method::WatchScoped {
                after: 0,
                revision: 1,
            })
            .await
    });
    tokio::task::yield_now().await;
    let choice = client.call(choose(&b, 1)).await.unwrap();
    assert!(choice["revision"] == 2 && !fake.status().map);
    assert!(matches!(
        timeout(Duration::from_secs(2), watching)
            .await
            .unwrap()
            .unwrap(),
        Err(Error::Expired)
    ));
    assert!(matches!(
        client.call(Method::Messages { address: None }).await,
        Err(Error::Expired)
    ));
    let mut selected = another(base.path()).await;
    let snapshot = selected.call(Method::Conversations).await.unwrap();
    assert!(snapshot["revision"] == 2 && snapshot["sequence"] == 0);
    assert!(matches!(
        selected
            .call(Method::WatchScoped {
                after: 0,
                revision: 1
            })
            .await,
        Err(Error::Expired)
    ));
    assert!(matches!(
        selected.call(send(&token(), &token())).await,
        Err(Error::Expired)
    ));
    fake.refuse_connection.store(true, Ordering::Release);
    assert!(matches!(
        selected.call(Method::Connect).await,
        Err(Error::Offline)
    ));
    assert!(selected.call(Method::Status).await.unwrap()["paused"] == true);
    fake.refuse_connection.store(false, Ordering::Release);
    selected.call(Method::Connect).await.unwrap();
    assert!(fake.status().scope.unwrap().device.to_string() == b);
    assert!(matches!(
        stale.call(Method::Unlock).await,
        Err(Error::Expired)
    ));
    assert!(fake.status().map);
    selected.call(choose(first, 2)).await.unwrap();
    assert!(matches!(
        stale.call(Method::Disconnect).await,
        Err(Error::Expired)
    ));
    assert!(matches!(
        stale.call(Method::Status).await,
        Err(Error::Expired)
    ));
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
    server.stop().await;
}

#[tokio::test]
async fn selection_drains_a_claim_and_serializes_competing_clients() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let b = save(&mut client).await;
    let c = save(&mut client).await;
    let mut left = another(base.path()).await;
    let mut right = another(base.path()).await;
    fake.pause.store(true, Ordering::Release);
    let sending = tokio::spawn(async move {
        let id = token();
        client
            .call(Method::SendScoped {
                recipient: format!("{id}@example.invalid"),
                text: token(),
                request_id: id,
                revision: 1,
            })
            .await
    });
    timeout(Duration::from_secs(3), fake.written.notified())
        .await
        .unwrap();
    let one = tokio::spawn(async move { left.call(choose(&b, 1)).await });
    let two = tokio::spawn(async move { right.call(choose(&c, 1)).await });
    tokio::task::yield_now().await;
    assert!(fake.status().map && !one.is_finished() && !two.is_finished());
    fake.resume.notify_one();
    assert!(sending.await.unwrap().unwrap()["status"] == "accepted");
    assert!(matches!(
        (one.await.unwrap(), two.await.unwrap()),
        (Ok(_), Err(Error::Expired)) | (Err(Error::Expired), Ok(_))
    ));
    assert!(!fake.status().map);
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 1);
    server.stop().await;
}

#[tokio::test]
async fn receipt_lookup_never_admits_or_retries_an_intent() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let id = token();
    let lookup = || Method::Receipt {
        revision: 1,
        request_id: id.clone(),
    };
    assert!(matches!(client.call(lookup()).await, Err(Error::NotFound)));
    assert!(client.call(Method::Status).await.unwrap()["sequence"] == 0);
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
    fake.uncertain.store(true, Ordering::Release);
    let saved = client.call(send(&id, &token())).await.unwrap();
    let sequence = client.call(Method::Status).await.unwrap()["sequence"].clone();
    server.stop().await;

    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    server.service.open(Mode::Existing, false).await.unwrap();
    for _ in 0..2 {
        let value = client.call(lookup()).await.unwrap();
        assert!(value["status"] == "unknown" && value["message_id"] == saved["message_id"]);
        assert!(value["held"] == false && value["revision"] == 1);
        assert!(value.as_object().unwrap().len() == 4);
    }
    assert!(client.call(Method::Status).await.unwrap()["sequence"] == sequence);
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 1);
    server.stop().await;
}

#[tokio::test]
async fn offline_queue_requires_consent_and_never_retries_uncertain_work() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    client.call(Method::Disconnect).await.unwrap();
    let id = token();
    assert!(matches!(
        client.call(queued(&id, 1, false)).await,
        Err(Error::Invalid)
    ));
    let queued_receipt = client.call(queued(&id, 1, true)).await.unwrap();
    assert!(queued_receipt["status"] == "queued");
    let cancelled = client.call(queued(&token(), 1, true)).await.unwrap();
    client
        .call(Method::Cancel {
            message_id: cancelled["message_id"].as_str().unwrap().into(),
        })
        .await
        .unwrap();
    server.stop().await;
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    server.service.open(Mode::Existing, false).await.unwrap();
    assert!(client.call(Method::Status).await.unwrap()["paused"] == true);
    server.service.dispatch_queued(server.policy.clone()).await;
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
    fake.uncertain.store(true, Ordering::Release);
    client.call(Method::Connect).await.unwrap();
    for _ in 0..2 {
        server.service.dispatch_queued(server.policy.clone()).await;
        let replay = client.call(queued(&id, 1, true)).await.unwrap();
        assert!(
            replay["status"] == "unknown" && replay["message_id"] == queued_receipt["message_id"]
        );
    }
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 1);
    server.stop().await;
}

#[tokio::test]
async fn drafts_and_delayed_claims_stay_on_their_admission_revision() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let a = client.call(Method::Devices).await.unwrap();
    let first = a["devices"][0]["device_id"].as_str().unwrap();
    let b = save(&mut client).await;
    let id = token();
    let recipient = format!("{id}@example.invalid");
    let edit = || Method::UpdateDraft {
        revision: 1,
        draft_revision: 0,
        recipient: recipient.clone(),
        text: Some(token()),
    };
    let draft = client.call(edit()).await.unwrap();
    let mut other = another(base.path()).await;
    assert!(matches!(other.call(edit()).await, Err(Error::Conflict)));
    client.call(queued(&id, 1, true)).await.unwrap();
    client.call(choose(&b, 1)).await.unwrap();
    for revision in [2, 3] {
        let mut selected = another(base.path()).await;
        selected.call(Method::Connect).await.unwrap();
        let view = selected
            .call(Method::Draft {
                revision,
                recipient: recipient.clone(),
            })
            .await
            .unwrap();
        server.service.dispatch_queued(server.policy.clone()).await;
        if revision == 2 {
            assert!(view["text"].is_null());
            selected.call(choose(first, 2)).await.unwrap();
        } else {
            assert!(view["text"] == draft["text"]);
            let page = selected
                .call(Method::Messages { address: None })
                .await
                .unwrap();
            assert!(page["rows"][0]["held"] == true);
        }
    }
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
    server.stop().await;
}

#[tokio::test]
async fn revoked_send_grant_prevents_queued_dispatch() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    client.call(queued(&token(), 1, true)).await.unwrap();
    server.policy.revoke();
    server.service.dispatch_queued(server.policy.clone()).await;
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
    server.stop().await;
}

#[tokio::test]
async fn sleep_link_loss_and_permission_denial_respect_pause_without_dispatch() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    assert_eq!(fake.connects.load(Ordering::SeqCst), 1);
    assert!(server.service.recovery_tick().await);
    // The provider invalidates MAP across resume, even before its next poll.
    fake.status.lock().unwrap().map = false;
    assert!(!server.service.recovery_tick().await);
    assert_eq!(fake.connects.load(Ordering::SeqCst), 2);
    fake.status.lock().unwrap().map = false;
    assert!(!server.service.recovery_tick().await);
    assert_eq!(fake.connects.load(Ordering::SeqCst), 3);
    {
        let mut status = fake.status.lock().unwrap();
        status.map = false;
        status.permission_required = true;
    }
    assert!(!server.service.recovery_tick().await);
    assert!(client.call(Method::Status).await.unwrap()["paused"] == true);
    server.stop().await;
    let (server, _, _) = Harness::start(base.path(), fake.clone()).await;
    server.service.open(Mode::Existing, false).await.unwrap();
    assert!(!server.service.recovery_tick().await);
    assert_eq!(fake.connects.load(Ordering::SeqCst), 3);
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
    server.stop().await;
}

#[tokio::test]
async fn late_group_evidence_isolates_history_and_never_fans_out() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;

    let address = format!("{}@example.invalid", token());
    let mut direct = incoming(&fake);
    direct.evidence.sender = Some(address.clone());
    let mut candidate = incoming(&fake);
    candidate.evidence.sender = Some(address.clone());
    candidate.evidence.observed_ms += 1;
    let mut group = candidate.clone();
    group.evidence.suspected_group = true;
    // A later incomplete scan must not undo the group indication.
    let (tx, rx) = mpsc::channel(4);
    for observation in [direct.clone(), candidate.clone(), group, candidate.clone()] {
        tx.send(Event::Observation {
            live: false,
            generation: 0,
            observation,
        })
        .await
        .unwrap();
    }
    drop(tx);
    server.service.receive(rx).await;

    let page = client.call(Method::Conversations).await.unwrap();
    assert!(page["sequence"] == 3 && page["rows"].as_array().unwrap().len() == 2);
    let isolated = &page["rows"][0];
    assert!(
        isolated["text"] == candidate.evidence.body
            && isolated["suspected_group"] == true
            && isolated["read_only"] == true
    );
    let search = client
        .call(Method::Search {
            query: candidate.evidence.body,
        })
        .await
        .unwrap();
    assert!(search["rows"].as_array().unwrap().as_slice() == [isolated.clone()]);
    let thread = client
        .call(Method::Messages {
            address: Some(address.clone()),
        })
        .await
        .unwrap();
    let rows = thread["rows"].as_array().unwrap();
    assert!(
        rows.len() == 1 && rows[0]["text"] == direct.evidence.body && rows[0]["read_only"] == false
    );

    let scoped = client
        .call(Method::History {
            revision: 1,
            address: Some(address.clone()),
            offset: 0,
            sequence: Some(3),
        })
        .await
        .unwrap();
    assert!(scoped == thread);

    // Neither the row ID nor a recipient list is a valid destination.
    for recipient in [
        isolated["message_id"].as_str().unwrap().to_owned(),
        format!("{address},{}@example.invalid", token()),
    ] {
        for method in [
            Method::SendScoped {
                recipient: recipient.clone(),
                request_id: token(),
                text: token(),
                revision: 1,
            },
            Method::Queue {
                recipient,
                request_id: token(),
                text: token(),
                revision: 1,
                consent: true,
            },
        ] {
            assert!(matches!(client.call(method).await, Err(Error::Invalid)));
        }
    }
    server.service.dispatch_queued(server.policy.clone()).await;
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
    assert!(client.call(Method::Conversations).await.unwrap() == page);

    // Explicit one-to-one compose remains independent of the group row.
    let receipt = client
        .call(Method::SendScoped {
            recipient: address,
            request_id: token(),
            text: token(),
            revision: 1,
        })
        .await
        .unwrap();
    assert!(receipt["status"] == "accepted");
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 1);
    server.stop().await;
}

#[tokio::test]
async fn legacy_wire_access_ends_as_soon_as_a_second_phone_is_saved() {
    use serde_json::{Value, json};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::UnixStream,
    };

    // Model the original client frames without depending on v2 serialization.
    async fn call(socket: &mut UnixStream, request: Value) -> Value {
        let bytes = serde_json::to_vec(&request).unwrap();
        socket.write_u32(bytes.len() as u32).await.unwrap();
        socket.write_all(&bytes).await.unwrap();
        let size = socket.read_u32().await.unwrap();
        assert!(size <= 1024 * 1024);
        let mut bytes = vec![0; size as usize];
        socket.read_exact(&mut bytes).await.unwrap();
        let response: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(response["id"] == request["id"] && response["jsonrpc"] == "2.0");
        response
    }

    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let path = base.path().join("tuxt/tuxt.sock");
    let mut legacy = UnixStream::connect(&path).await.unwrap();
    let hello = json!({"jsonrpc":"2.0","id":1,"method":"system.hello","params":{"version":1}});
    assert!(call(&mut legacy, hello.clone()).await["result"] == json!({"version":1}));
    let list = json!({"jsonrpc":"2.0","id":2,"method":"conversations.list"});
    let page = call(&mut legacy, list).await;
    assert!(page["result"]["sequence"] == 0 && page["result"].get("revision").is_none());

    save(&mut client).await;
    let submission = json!({"jsonrpc":"2.0","id":3,"method":"messages.send","params":{
        "client_request_id":token(), "recipient":format!("{}@example.invalid",token()), "text":token()
    }});
    let rejected = call(&mut legacy, submission).await;
    assert!(rejected["error"]["code"] == -32002 && rejected.get("result").is_none());
    let mut fresh = UnixStream::connect(&path).await.unwrap();
    assert!(call(&mut fresh, hello).await["error"]["code"] == -32002);
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
    assert!(client.call(Method::Status).await.unwrap()["sequence"] == 0);
    server.stop().await;
}

#[tokio::test]
async fn recovery_does_not_reopen_after_denial_during_vault_check() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    fake.status.lock().unwrap().map = false;
    fake.deny_map_on_fetch.store(true, Ordering::Release);
    assert!(!server.service.recovery_tick().await);
    assert!(!server.service.recovery_tick().await);
    assert_eq!(fake.connects.load(Ordering::SeqCst), 1);
    let status = client.call(Method::Status).await.unwrap();
    assert!(status["permission_required"] == true && status["paused"] == true);
    assert!(status.get("denial_stage").is_none());
    assert!(status.get("unresolved_probe").is_none());
    client.call(Method::Connect).await.unwrap();
    assert!(server.service.recovery_tick().await);
    assert_eq!(fake.connects.load(Ordering::SeqCst), 2);
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
    server.stop().await;
}

#[tokio::test]
async fn stale_denial_cannot_pause_another_route_after_transport_failure() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    {
        let mut status = fake.status.lock().unwrap();
        status.scope.as_mut().unwrap().device = Uuid::now_v7();
        status.deny(tuxt_bluetooth::Denial::Handshake);
        status.map = false;
    }
    fake.refuse_connection.store(true, Ordering::Release);
    assert!(!server.service.recovery_tick().await);
    assert!(client.call(Method::Connect).await.is_err());
    let status = client.call(Method::Status).await.unwrap();
    assert!(status["paused"] == false && status["permission_required"] == false);
    assert!(status.get("denial_stage").is_none());
    assert!(status["gap"] == true && status["map"] == false);
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
    server.stop().await;
}

#[tokio::test]
async fn unpaused_restart_reports_a_gap_before_recovery() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    server.stop().await;

    let (server, mut first, mut second) = Harness::start(base.path(), fake.clone()).await;
    server.service.open(Mode::Existing, false).await.unwrap();
    let offline = first.call(Method::Status).await.unwrap();
    assert!(offline["configured"] == true && offline["paused"] == false);
    assert!(offline["gap"] == true && offline["map"] == false);
    assert!(offline == second.call(Method::Status).await.unwrap());
    assert_eq!(fake.connects.load(Ordering::SeqCst), 1);

    // A reconnect tick may not dispatch the queue.
    assert!(!server.service.recovery_tick().await);
    let online = first.call(Method::Status).await.unwrap();
    assert!(online["map"] == true && online["gap"] == false);
    fake.status.lock().unwrap().gap = true;
    assert!(second.call(Method::Status).await.unwrap()["gap"] == true);
    server.stop().await;
}

#[tokio::test]
async fn submission_denial_pauses_the_next_queue_item_before_restart() {
    for (deny_put, outcome) in [(true, "failed"), (false, "accepted")] {
        let base = dir();
        let fake = Arc::new(Fake::default());
        let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
        setup(&mut client).await;
        let first = token();
        let second = token();
        client.call(queued(&first, 1, true)).await.unwrap();
        client.call(queued(&second, 1, true)).await.unwrap();
        fake.deny_put.store(deny_put, Ordering::Release);
        fake.deny_return_to_inbox
            .store(!deny_put, Ordering::Release);
        server.service.dispatch_queued(server.policy.clone()).await;
        assert_eq!(fake.attempts.load(Ordering::SeqCst), 1);
        // Stop without giving the recovery worker a chance to persist the denial.
        server.stop().await;

        let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
        server.service.open(Mode::Existing, false).await.unwrap();
        assert!(client.call(Method::Status).await.unwrap()["paused"] == true);
        assert!(!server.service.recovery_tick().await);
        server.service.dispatch_queued(server.policy.clone()).await;
        for (request_id, expected) in [(first, outcome), (second, "queued")] {
            let receipt = client
                .call(Method::Receipt {
                    request_id,
                    revision: 1,
                })
                .await
                .unwrap();
            assert!(receipt["status"] == expected);
        }
        assert_eq!(fake.connects.load(Ordering::SeqCst), 1);
        assert_eq!(fake.attempts.load(Ordering::SeqCst), 1);
        server.stop().await;
    }
}

#[tokio::test]
async fn gui_history_pages_and_drafts_respect_scope_and_sequence() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut a, mut b) = Harness::start(base.path(), fake).await;
    setup(&mut a).await;
    let id = token();
    let recipient = format!("{id}@example.invalid");
    let draft = |text, draft_revision| Method::UpdateDraft {
        revision: 1,
        recipient: recipient.clone(),
        text,
        draft_revision,
    };
    a.call(draft(Some(token()), 0)).await.unwrap();
    let list = b.call(Method::Drafts { revision: 1 }).await.unwrap();
    assert!(list["recipients"][0] == recipient && list["truncated"] == false);
    a.call(draft(None, 1)).await.unwrap();
    assert!(
        b.call(Method::Drafts { revision: 1 }).await.unwrap()["recipients"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    a.call(send(&id, &token())).await.unwrap();
    let page = |address, offset, sequence| Method::History {
        revision: 1,
        address,
        offset,
        sequence,
    };
    let snapshot = b.call(page(None, 0, None)).await.unwrap();
    let seq = snapshot["sequence"].as_i64();
    assert!(seq.is_some() && snapshot["rows"][0]["address"] == recipient);
    let direct = b.call(page(Some(recipient), 0, seq)).await.unwrap();
    assert!(direct["rows"] == snapshot["rows"]);
    assert!(
        b.call(page(None, 1, seq)).await.unwrap()["rows"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        b.call(page(None, 1, None)).await,
        Err(Error::Invalid)
    ));
    // A separate reader watches the same selection while another client
    // changes the snapshot between pages. Reconnect before rebuilding it.
    let mut reader = another(base.path()).await;
    let cursor = tuxt_client::Cursor::try_from(&snapshot).unwrap();
    let (event, change) = tokio::join!(
        reader.call(cursor.watch()),
        a.call(send(&token(), &token()))
    );
    change.unwrap();
    assert!(event.unwrap()["sequence"] == cursor.sequence + 1);
    drop(reader);
    let mut reader = another(base.path()).await;
    let fresh = reader.call(page(None, 0, None)).await.unwrap();
    assert!(fresh["rows"].as_array().unwrap().len() == 2);
    let latest = tuxt_client::Cursor::try_from(&fresh).unwrap();
    assert!(matches!(
        b.call(page(None, 1, seq)).await,
        Err(Error::Expired)
    ));
    let saved = save(&mut a).await;
    a.call(choose(&saved, 1)).await.unwrap();
    assert!(matches!(
        reader.call(latest.watch()).await,
        Err(Error::Expired)
    ));
    assert!(matches!(
        b.call(page(None, 0, None)).await,
        Err(Error::Expired)
    ));
    assert!(matches!(
        b.call(Method::Drafts { revision: 1 }).await,
        Err(Error::Expired)
    ));
    server.stop().await;
}

#[tokio::test]
async fn saved_names_match_only_paired_routes_and_remain_display_hints() {
    let base = dir();
    let locator = synthetic_locator();
    let name = token();
    let fake = Arc::new(Fake {
        paired_hint: Some((locator.to_ascii_lowercase(), name.clone())),
        ..Default::default()
    });
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let saved = client.call(Method::SaveDevice { locator }).await.unwrap();
    let first = client.call(Method::Devices).await.unwrap();
    let rows = first["devices"].as_array().unwrap();
    assert!(rows.len() == 2 && rows.iter().all(|row| row.get("locator").is_none()));
    let matched = rows
        .iter()
        .find(|row| row["device_id"] == saved["device_id"])
        .unwrap();
    assert!(matched["name"] == name && matched["selected"] == false);
    assert!(
        rows.iter()
            .any(|row| row["selected"] == true && row.get("name").is_none())
    );
    assert!(client.call(Method::Devices).await.unwrap() == first);
    assert!(fake.discoveries.load(Ordering::SeqCst) == 1);
    server.stop().await;
}

#[tokio::test]
async fn live_discovery_is_exclusive_and_bound_to_the_socket() {
    let base = dir();
    let fake = Arc::new(Fake {
        candidate: Some(synthetic_locator()),
        ..Default::default()
    });
    let (server, mut owner, mut next) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut owner).await;
    let poll = || Method::ScanNext { revision: 1 };
    let first = owner.call(poll()).await.unwrap();
    assert!(first["finished"] == false && first["devices"].as_array().unwrap().len() == 1);
    assert!(matches!(next.call(poll()).await, Err(Error::Busy)));
    drop(owner);
    timeout(Duration::from_secs(2), async {
        loop {
            match next.call(poll()).await {
                Ok(value) => {
                    assert!(value["finished"] == false);
                    break;
                }
                Err(Error::Busy) => tokio::task::yield_now().await,
                _ => panic!("unexpected scan outcome"),
            }
        }
    })
    .await
    .unwrap();
    fake.resume.notify_one();
    let second = next.call(poll()).await.unwrap();
    assert!(second["devices"].as_array().unwrap().len() == 2);
    assert!(next.call(poll()).await.unwrap()["finished"] == true);
    assert!(matches!(
        next.call(Method::ScanNext { revision: 2 }).await,
        Err(Error::Expired)
    ));
    server.stop().await;
}

#[tokio::test]
async fn discover_saved_and_cancel_an_explicit_pair_from_another_socket() {
    let base = dir();
    let locator = synthetic_locator();
    let fake = Arc::new(Fake {
        candidate: Some(locator.clone()),
        ..Default::default()
    });
    let (server, mut a, mut b) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut a).await;
    let bonds = b.call(Method::Discover { scan: false }).await.unwrap();
    assert!(
        bonds["devices"].as_array().unwrap().len() == 1 && bonds["devices"][0]["paired"] == true
    );
    assert!(bonds["incomplete"] == false && bonds["devices"][0]["signal"] == false);
    let saved = a
        .call(Method::SaveDevice {
            locator: locator.clone(),
        })
        .await
        .unwrap();
    let id = saved["device_id"].as_str().unwrap();
    let scan = b.call(Method::Discover { scan: true }).await.unwrap();
    assert!(
        scan["incomplete"] == true
            && scan["devices"][1]["signal"] == true
            && scan["devices"][1]["phone_class"] == true
    );
    assert!(scan["devices"][1]["device_id"] == id && scan["devices"][1]["paired"] == false);
    a.call(choose(id, 1)).await.unwrap();
    let mut third = another(base.path()).await;
    let mut fourth = another(base.path()).await;
    fake.wait_for_agent.store(true, Ordering::Release);
    let requested = locator.clone();
    let pairing =
        tokio::spawn(async move { third.call(Method::Pair { locator: requested }).await });
    timeout(Duration::from_secs(2), fake.agent_started.notified())
        .await
        .unwrap();
    assert!(matches!(
        fourth.call(Method::CancelPair { revision: 1 }).await,
        Err(Error::Expired)
    ));
    fourth
        .call(Method::CancelPair { revision: 2 })
        .await
        .unwrap();
    assert!(matches!(
        timeout(Duration::from_secs(2), pairing)
            .await
            .unwrap()
            .unwrap(),
        Err(Error::Offline)
    ));
    assert!(fourth.call(Method::Status).await.unwrap()["paused"] == true);
    assert!(matches!(
        fourth.call(Method::CancelPair { revision: 2 }).await,
        Err(Error::NotFound)
    ));
    fake.wait_for_agent.store(false, Ordering::Release);
    fourth.call(Method::Pair { locator }).await.unwrap();
    assert!(fourth.call(Method::Status).await.unwrap()["map"] == true);
    server.stop().await;
}

#[tokio::test]
async fn operator_release_requires_one_matching_approval_before_connect() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    client.call(Method::Disconnect).await.unwrap();
    let item = client.call(queued(&token(), 1, true)).await.unwrap();
    let operator = Arc::new(Policy::operator_validation(
        std::env::current_exe().unwrap(),
        server::Operator::Delayed,
    ));
    let mut session = crate::service::Session::default();
    server.service.hello(&mut session, 2).await.unwrap();
    let path = base.path().join("tuxt/dispatch-once");
    for approval in [
        None,
        Some(token()),
        Some(item["message_id"].as_str().unwrap().to_owned()),
    ] {
        if let Some(value) = &approval {
            std::fs::write(&path, value).unwrap();
            std::fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
        }
        let result = server
            .service
            .handle(Method::Connect, &operator, &mut session)
            .await;
        if approval.as_deref() == item["message_id"].as_str() {
            assert!(result.is_ok());
        } else {
            assert!(matches!(result, Err(Error::Forbidden)));
            assert!(client.call(Method::Status).await.unwrap()["paused"] == true);
        }
        assert!(!path.exists());
    }
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
    server.service.dispatch_queued(operator).await;
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 1);
    server.stop().await;
}

#[tokio::test]
async fn interactive_pair_is_private_single_use_and_durable_only_after_success() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut admin, _) = Harness::start(base.path(), fake.clone()).await;
    let locator = synthetic_locator();
    admin.call(Method::Setup).await.unwrap();
    admin
        .call(Method::Pair {
            locator: locator.clone(),
        })
        .await
        .unwrap();
    admin.call(Method::Disconnect).await.unwrap();
    let start = || Method::PairInteractive {
        revision: 1,
        locator: locator.clone(),
    };
    let confirm = |challenge, revision| Method::ConfirmPair {
        revision,
        challenge,
        approve: true,
    };
    fake.wait_for_agent.store(true, Ordering::Release);
    assert!(matches!(
        admin
            .call(Method::PairInteractive {
                revision: 1,
                locator: token()
            })
            .await,
        Err(Error::Conflict)
    ));
    let mut owner = another(base.path()).await;
    let prompt = owner.call(start()).await.unwrap();
    let old = prompt["challenge"].as_str().unwrap().to_owned();
    assert!(prompt["code"] == format!("{:06}", 7));
    assert!(matches!(
        admin.call(confirm(old.clone(), 1)).await,
        Err(Error::Expired)
    ));
    assert!(matches!(admin.call(start()).await, Err(Error::Busy)));
    assert!(matches!(
        owner.call(confirm(old.clone(), 2)).await,
        Err(Error::Expired)
    ));
    let mut next = another(base.path()).await;
    let new = next.call(start()).await.unwrap();
    assert!(new["challenge"] != old);
    assert!(matches!(
        next.call(confirm(old.clone(), 1)).await,
        Err(Error::Expired)
    ));
    assert!(
        another(base.path())
            .await
            .pair_interactive(1, locator.clone(), |_| async { false })
            .await
            .is_err()
    );
    assert!(admin.call(Method::Status).await.unwrap()["paused"] == true);
    assert_eq!(fake.connects.load(Ordering::Acquire), 1);

    let mut expired = another(base.path()).await;
    let expiring = expired.call(start()).await.unwrap()["challenge"]
        .as_str()
        .unwrap()
        .to_owned();
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(31)).await;
    tokio::time::resume();
    assert!(matches!(
        expired.call(confirm(expiring, 1)).await,
        Err(Error::Io | Error::Expired)
    ));
    let mut lost = another(base.path()).await;
    lost.call(start()).await.unwrap();
    drop(lost);
    timeout(Duration::from_secs(2), async {
        loop {
            match admin.call(start()).await {
                Err(Error::Busy) => tokio::task::yield_now().await,
                Ok(_) => break,
                _ => panic!("unexpected admission result"),
            }
        }
    })
    .await
    .unwrap();
    server.stop().await;
    let (server, mut admin, _) = Harness::start(base.path(), fake.clone()).await;
    admin.call(Method::Unlock).await.unwrap();
    assert!(admin.call(Method::Status).await.unwrap()["paused"] == true);
    assert!(matches!(
        admin.call(confirm(old, 1)).await,
        Err(Error::Expired)
    ));
    another(base.path())
        .await
        .pair_new(1, locator.clone(), token(), |code| async move {
            code == format!("{:06}", 7)
        })
        .await
        .unwrap();
    let status = admin.call(Method::Status).await.unwrap();
    assert!(status["paused"] == true && status["paired"] == true && status["map"] == false);
    assert!(!server.service.recovery_tick().await);
    fake.wait_for_agent.store(false, Ordering::Release);
    // A stale scan row must not silently turn pairing into MAP access.
    assert!(
        another(base.path())
            .await
            .pair_new(1, locator.clone(), token(), |_| async {
                panic!("existing bond prompted")
            })
            .await
            .is_err()
    );
    assert_eq!(fake.connects.load(Ordering::Acquire), 1);
    assert!(admin.call(Method::Status).await.unwrap()["paused"] == true);
    assert!(!server.service.recovery_tick().await);
    another(base.path())
        .await
        .pair_interactive(1, locator, |_| async { panic!("existing bond prompted") })
        .await
        .unwrap();
    assert_eq!(fake.connects.load(Ordering::Acquire), 2);
    assert_eq!(fake.submissions.load(Ordering::Acquire), 0);
    server.stop().await;
}

#[tokio::test]
async fn revoke_during_comparison_withholds_approval_and_resume() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut admin, _) = Harness::start(base.path(), fake.clone()).await;
    let locator = synthetic_locator();
    admin.call(Method::Setup).await.unwrap();
    admin
        .call(Method::Pair {
            locator: locator.clone(),
        })
        .await
        .unwrap();
    fake.wait_for_agent.store(true, Ordering::Release);
    let prompt = admin
        .call(Method::PairInteractive {
            locator,
            revision: 1,
        })
        .await
        .unwrap();
    server.policy.revoke();
    let result = admin
        .call(Method::ConfirmPair {
            challenge: prompt["challenge"].as_str().unwrap().into(),
            revision: 1,
            approve: true,
        })
        .await;
    assert!(matches!(result, Err(Error::Forbidden)));
    assert_eq!(fake.connects.load(Ordering::Acquire), 1);
    assert!(!fake.status().map);
    server.stop().await;
    let (server, mut admin, _) = Harness::start(base.path(), fake).await;
    admin.call(Method::Unlock).await.unwrap();
    assert!(admin.call(Method::Status).await.unwrap()["paused"] == true);
    server.stop().await;
}

#[tokio::test]
async fn client_exit_after_approval_keeps_the_queue_paused() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut admin, _) = Harness::start(base.path(), fake.clone()).await;
    let locator = synthetic_locator();
    admin.call(Method::Setup).await.unwrap();
    admin
        .call(Method::Pair {
            locator: locator.clone(),
        })
        .await
        .unwrap();
    admin.call(Method::Disconnect).await.unwrap();
    fake.wait_for_agent.store(true, Ordering::Release);
    fake.hold_after_bond.store(true, Ordering::Release);
    let owner = another(base.path()).await;
    let opening = tokio::spawn(owner.pair_interactive(1, locator, |_| async { true }));
    timeout(Duration::from_secs(2), fake.agent_started.notified())
        .await
        .unwrap();
    opening.abort();
    assert!(opening.await.is_err());
    // The fake clears its observed status when the daemon disconnects.
    timeout(Duration::from_secs(2), async {
        while fake.status().paired {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(admin.call(Method::Status).await.unwrap()["paused"] == true);
    assert!(!server.service.recovery_tick().await);
    assert_eq!(fake.connects.load(Ordering::Acquire), 1);
    assert_eq!(fake.submissions.load(Ordering::Acquire), 0);
    server.stop().await;
}

#[tokio::test]
async fn paired_but_denied_reports_scoped_stage_without_recovery_or_dispatch() {
    use tuxt_bluetooth::Denial;
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut admin, _) = Harness::start(base.path(), fake.clone()).await;
    admin.call(Method::Setup).await.unwrap();
    let locator = synthetic_locator();
    let saved = admin
        .call(Method::SaveDevice {
            locator: locator.clone(),
        })
        .await
        .unwrap();
    admin
        .call(choose(saved["device_id"].as_str().unwrap(), 0))
        .await
        .unwrap();
    *fake.opening_denial.lock().unwrap() = Some(Denial::Handshake);
    let result = another(base.path())
        .await
        .pair_interactive(1, locator, |_| async { panic!("bond reuse prompted") })
        .await;
    assert!(matches!(result, Err(Error::Offline)));
    let mut client = another(base.path()).await;
    let status = client.call(Method::Status).await.unwrap();
    assert!(
        status["paired"] == true
            && status["permission_required"] == true
            && status["paused"] == true
    );
    assert!(
        status["denial_stage"] == "handshake" && status["map"] == false && status["mns"] == false
    );
    assert!(status.get("validation").is_none() && status.get("generation").is_none());
    assert!(!server.service.recovery_tick().await);
    assert_eq!(fake.connects.load(Ordering::Acquire), 1);

    // A separate status-only integration on the same service sees the
    // existing boolean and never learns the operation that was refused.
    let grant = base.path().join("grant");
    std::fs::write(
        &grant,
        format!("status {}\n", std::env::current_exe().unwrap().display()),
    )
    .unwrap();
    std::fs::set_permissions(&grant, Permissions::from_mode(0o600)).unwrap();
    let policy = Arc::new(Policy::local(base.path().join("absent")).with_integration(grant));
    let path = base.path().join("integration.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    let api = server.service.clone();
    let (stop, wait) = oneshot::channel();
    let task = tokio::spawn(async move {
        server::serve(&listener, api, policy, async {
            let _ = wait.await;
            Ok(())
        })
        .await
        .unwrap()
    });
    let mut other = Client::connect(path).await.unwrap();
    let limited = other.call(Method::Status).await.unwrap();
    assert!(limited["permission_required"] == true && limited.get("denial_stage").is_none());
    *fake.opening_denial.lock().unwrap() = Some(Denial::Notifications);
    assert!(matches!(
        client.call(Method::Connect).await,
        Err(Error::Offline)
    ));
    let status = client.call(Method::Status).await.unwrap();
    assert!(status["denial_stage"] == "notifications" && status["paused"] == true);
    assert!(!server.service.recovery_tick().await);
    assert_eq!(fake.connects.load(Ordering::Acquire), 2);
    client.call(Method::Connect).await.unwrap();
    let status = client.call(Method::Status).await.unwrap();
    assert!(status.get("denial_stage").is_none() && status["permission_required"] == false);
    assert_eq!(fake.submissions.load(Ordering::Acquire), 0);
    stop.send(()).unwrap();
    task.await.unwrap();

    server.stop().await;
}

#[tokio::test]
async fn listing_denied_during_final_check_keeps_queue_paused_across_restart() {
    for interactive in [true, false] {
        let base = dir();
        let fake = Arc::new(Fake::default());
        let (server, mut admin, owner) = Harness::start(base.path(), fake.clone()).await;
        let locator = synthetic_locator();
        admin.call(Method::Setup).await.unwrap();
        admin
            .call(Method::Pair {
                locator: locator.clone(),
            })
            .await
            .unwrap();
        let request_id = token();
        admin.call(queued(&request_id, 1, true)).await.unwrap();
        admin.call(Method::Disconnect).await.unwrap();
        fake.deny_listing_after_connect
            .store(true, Ordering::Release);
        let result = if interactive {
            owner
                .pair_interactive(1, locator, |_| async { panic!("existing bond prompted") })
                .await
                .map(|_| ())
        } else {
            admin.call(Method::Connect).await.map(|_| ())
        };
        assert!(matches!(result, Err(Error::Offline)));
        assert!(!fake.listing_pending.load(Ordering::Acquire));
        let status = admin.call(Method::Status).await.unwrap();
        assert!(status["paused"] == true && status["map"] == false);
        assert!(status["denial_stage"] == "listing");
        // No recovery tick can repair a missing pause before shutdown.
        server.stop().await;
        *fake.status.lock().unwrap() = Status::default();
        let (server, mut admin, _) = Harness::start(base.path(), fake.clone()).await;
        server.service.open(Mode::Existing, false).await.unwrap();
        assert!(admin.call(Method::Status).await.unwrap()["paused"] == true);
        assert!(!server.service.recovery_tick().await);
        server.service.dispatch_queued(server.policy.clone()).await;
        assert_eq!(fake.connects.load(Ordering::Acquire), 2);
        assert_eq!(fake.attempts.load(Ordering::Acquire), 0);
        let receipt = admin
            .call(Method::Receipt {
                request_id,
                revision: 1,
            })
            .await
            .unwrap();
        assert!(receipt["status"] == "queued");
        server.stop().await;
    }
}

#[tokio::test]
async fn permission_setup_holds_pause_and_excludes_queue_and_recovery() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut admin, _) = Harness::start(base.path(), fake.clone()).await;
    admin.call(Method::Setup).await.unwrap();
    let id = save(&mut admin).await;
    admin.call(choose(&id, 0)).await.unwrap();
    let mut admin = another(base.path()).await;
    let attempt = || Method::ResumePermissionSetup {
        revision: 1,
        setup_id: token(),
    };
    assert!(matches!(
        admin
            .call(Method::ResumePermissionSetup {
                revision: 0,
                setup_id: token()
            })
            .await,
        Err(Error::Expired)
    ));
    fake.wait_for_agent.store(true, Ordering::Release);
    let mut other = another(base.path()).await;
    let result = tokio::spawn(async move { other.call(attempt()).await });
    timeout(Duration::from_secs(3), fake.agent_started.notified())
        .await
        .unwrap();
    assert!(matches!(admin.call(attempt()).await, Err(Error::Busy)));
    assert!(matches!(
        admin.call(Method::Connect).await,
        Err(Error::Busy)
    ));
    assert!(matches!(
        admin.call(queued(&token(), 1, true)).await,
        Err(Error::Busy)
    ));
    assert!(admin.call(Method::Status).await.unwrap()["paused"] == true);
    fake.wait_for_agent.store(false, Ordering::Release);
    fake.resume.notify_one();
    let result = result.await.unwrap().unwrap();
    assert!(result["handshake"] == true && result["paused"] == true && result["revision"] == 1);
    assert!(!server.service.recovery_tick().await);
    assert_eq!(fake.setups.load(Ordering::Acquire), 1);
    *fake.opening_denial.lock().unwrap() = Some(tuxt_bluetooth::Denial::Handshake);
    assert!(matches!(admin.call(attempt()).await, Err(Error::Offline)));
    let status = admin.call(Method::Status).await.unwrap();
    assert!(status["paused"] == true && status["map"] == false && status["mns"] == false);
    assert!(status["denial_stage"] == "handshake");
    assert!(!server.service.recovery_tick().await);
    admin.call(queued(&token(), 1, true)).await.unwrap();
    assert!(matches!(admin.call(attempt()).await, Err(Error::Conflict)));
    assert_eq!(fake.setups.load(Ordering::Acquire), 2);
    assert_eq!(fake.connects.load(Ordering::Acquire), 0);
    assert_eq!(fake.submissions.load(Ordering::Acquire), 0);
    server.stop().await;
}

#[tokio::test]
async fn permission_setup_rejects_active_routes() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut admin, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut admin).await;
    assert!(matches!(
        admin
            .call(Method::ResumePermissionSetup {
                revision: 1,
                setup_id: token()
            })
            .await,
        Err(Error::Conflict)
    ));
    assert_eq!(fake.setups.load(Ordering::Acquire), 0);
    server.stop().await;
}

#[tokio::test]
async fn stale_setup_close_cannot_disconnect_another_clients_resume() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut admin, _) = Harness::start(base.path(), fake.clone()).await;
    admin.call(Method::Setup).await.unwrap();
    let id = save(&mut admin).await;
    admin.call(choose(&id, 0)).await.unwrap();
    let mut first = another(base.path()).await;
    let mut second = another(base.path()).await;
    let start = |setup_id| Method::ResumePermissionSetup {
        revision: 1,
        setup_id,
    };
    let close = |setup_id| Method::ReleaseSetup {
        revision: 1,
        setup_id,
    };
    let a = token();
    let b = token();
    first.call(start(a.clone())).await.unwrap();
    second.call(start(b.clone())).await.unwrap();
    assert!(first.call(close(a)).await.unwrap()["released"] == false);
    assert!(second.call(close(b.clone())).await.unwrap()["released"] == true);
    assert!(second.call(close(b)).await.unwrap()["released"] == false);

    let a = token();
    first.call(start(a.clone())).await.unwrap();
    second.call(Method::Connect).await.unwrap();
    assert!(first.call(close(a)).await.unwrap()["released"] == false);
    let status = second.call(Method::Status).await.unwrap();
    assert!(status["revision"] == 1 && status["map"] == true && status["paused"] == false);
    assert_eq!(fake.submissions.load(Ordering::Acquire), 0);
    server.stop().await;
}
