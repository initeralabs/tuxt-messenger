// SPDX-License-Identifier: MPL-2.0

use super::*;
use tokio::io::{DuplexStream, duplex};
use tuxt_core::{Service, Uuid};
use tuxt_map::Handle;
use tuxt_obex::{Codec, session::Limits};

fn scope() -> Scope {
    Scope {
        provider: Uuid::now_v7(),
        account: Uuid::now_v7(),
        device: Uuid::now_v7(),
        store: Uuid::now_v7(),
    }
}

#[test]
fn stale_callbacks_and_queued_observations_are_rejected() {
    let mut callback = mns::Event {
        generation: 2,
        instance: 0,
        kind: mns::Kind::NewMessage,
        handle: Some(Handle::parse(&format!("{:x}", 3)).unwrap()),
        folder: None,
    };
    assert!(!inbox::current(&callback, 3));
    assert!(inbox::current(&callback, 2));
    callback.folder = Some("telecom/msg/sent".into());
    assert!(!inbox::current(&callback, 2));
    callback.folder = None;
    callback.instance = 1;
    assert!(!inbox::current(&callback, 2));
    let route = scope();
    let mut status = Status {
        generation: 2,
        map: true,
        scope: Some(route),
        ..Status::default()
    };
    assert!(status.current(2, route));
    assert!(!status.current(1, route));
    assert!(!status.current(2, scope()));
    status.map = false;
    assert!(!status.current(2, route));
}

#[tokio::test]
async fn no_radio_or_submission_on_start() {
    let (provider, mut events) = Provider::start();
    assert!(!provider.status().map);
    assert!(provider.sync().await.is_err());
    assert!(provider.refresh_contacts().await.is_err());
    let recipient = format!("{}@example.invalid", Uuid::now_v7());
    assert!(valid_recipient(&recipient));
    assert!(!valid_recipient(&format!("{recipient},{recipient}")));
    assert_eq!(
        provider
            .submit(
                scope(),
                recipient,
                Uuid::now_v7().to_string(),
                Box::pin(async { true })
            )
            .await,
        Outcome::Failed
    );
    provider.disconnect().await.unwrap();
    assert!(events.try_recv().is_err());
}

type Peer = Codec<DuplexStream>;
async fn expect(peer: &mut Peer, code: u8, reply: &[u8]) {
    assert_eq!(peer.read().await.unwrap().code, code);
    peer.write(0xa0, reply).await.unwrap();
}

async fn handshake(peer: &mut Peer) {
    expect(peer, 0x80, &[16, 0, 16, 0]).await;
    for _ in 0..3 {
        expect(peer, 0x85, &[]).await;
    }
}

async fn link(stream: DuplexStream) -> Link<DuplexStream> {
    let client = Client::connect(stream, Limits::default(), Mailbox::Inbox)
        .await
        .unwrap();
    Link {
        phone: Address::default(),
        scope: scope(),
        generation: 1,
        client: Some(client),
        listener: tokio::spawn(std::future::pending()),
        lost: Arc::new(AtomicBool::new(false)),
    }
}

#[tokio::test]
async fn submission_ack_survives_failed_navigation_and_lost_ack_is_unknown() {
    for acknowledge in [true, false] {
        let (io, peer) = duplex(128);
        let server = async move {
            let mut peer = Codec::new(peer, 4096, 4096).unwrap();
            handshake(&mut peer).await;
            for _ in 0..2 {
                expect(&mut peer, 0x85, &[]).await;
            }
            assert_eq!(peer.read().await.unwrap().code, 0x82);
            if acknowledge {
                let digit = format!("{:x}", 7).as_bytes()[0];
                peer.write(0xa0, &[1, 0, 7, 0, digit, 0, 0]).await.unwrap();
                assert_eq!(peer.read().await.unwrap().code, 0x85);
            }
        };
        let desktop = async move {
            let mut link = link(io).await;
            let recipient = format!("{}@example.invalid", Uuid::now_v7());
            let attempt = Attempt::new(&recipient, &Uuid::now_v7().to_string()).unwrap();
            let (updates, status) = watch::channel(Status::default());
            assert_eq!(
                link.submit(attempt, Box::pin(async { true }), &updates)
                    .await,
                if acknowledge {
                    Outcome::Accepted
                } else {
                    Outcome::Unknown
                }
            );
            assert!(!status.borrow().permission_required);
            assert!(link.client.is_none());
        };
        tokio::join!(desktop, server);
    }
}

#[tokio::test(start_paused = true)]
async fn put_access_denial_drops_the_link_but_other_rejections_allow_navigation() {
    for code in [0xc1, 0xc3, 0xc4] {
        let denied = matches!(code, 0xc1 | 0xc3);
        let (io, peer) = duplex(128);
        let server = async move {
            let mut peer = Codec::new(peer, 4096, 4096).unwrap();
            handshake(&mut peer).await;
            for _ in 0..2 {
                expect(&mut peer, 0x85, &[]).await;
            }
            assert_eq!(peer.read().await.unwrap().code, 0x82);
            peer.write(code, &[]).await.unwrap();
            if denied {
                assert!(peer.read().await.is_err());
            } else {
                for _ in 0..2 {
                    expect(&mut peer, 0x85, &[]).await;
                }
            }
        };
        let desktop = async move {
            let mut link = link(io).await;
            let (updates, status) = watch::channel(Status {
                scope: Some(link.scope),
                map: true,
                ..Status::default()
            });
            let recipient = format!("{}@example.invalid", Uuid::now_v7());
            let attempt = Attempt::new(&recipient, &Uuid::now_v7().to_string()).unwrap();
            assert_eq!(
                link.submit(attempt, Box::pin(async { true }), &updates)
                    .await,
                Outcome::Failed
            );
            assert_eq!(link.client.is_none(), denied);
            assert_eq!(status.borrow().denied_for(link.scope), denied);
            assert_eq!(
                status.borrow().denial_stage(),
                denied.then_some("submission")
            );
            assert!(!status.borrow().denied_for(scope()));
        };
        tokio::join!(desktop, server);
    }
}

#[tokio::test(start_paused = true)]
async fn submission_navigation_denials_stop_recovery_without_changing_delivery_evidence() {
    for step in 0..4 {
        for refusal in [Some(0xc1), Some(0xc3), Some(0xc4), None] {
            let (io, peer) = duplex(128);
            let server = async move {
                let mut peer = Codec::new(peer, 4096, 4096).unwrap();
                handshake(&mut peer).await;
                for index in 0..=step {
                    if index == 2 {
                        let digit = format!("{:x}", 7).as_bytes()[0];
                        expect(&mut peer, 0x82, &[1, 0, 7, 0, digit, 0, 0]).await;
                    }
                    assert_eq!(peer.read().await.unwrap().code, 0x85);
                    if index < step {
                        peer.write(0xa0, &[]).await.unwrap();
                    } else if let Some(code) = refusal {
                        peer.write(code, &[]).await.unwrap();
                    }
                }
                // Timeout or refusal consumes the session. No further PUT is allowed.
                assert!(peer.read().await.is_err());
            };
            let desktop = async move {
                let mut link = link(io).await;
                let (updates, status) = watch::channel(Status {
                    scope: Some(link.scope),
                    map: true,
                    ..Status::default()
                });
                let recipient = format!("{}@example.invalid", Uuid::now_v7());
                let attempt = Attempt::new(&recipient, &Uuid::now_v7().to_string()).unwrap();
                let result = link
                    .submit(attempt, Box::pin(async { true }), &updates)
                    .await;
                assert_eq!(
                    result,
                    if step < 2 {
                        Outcome::Failed
                    } else {
                        Outcome::Accepted
                    }
                );
                assert!(link.client.is_none());
                let denied = matches!(refusal, Some(0xc1 | 0xc3));
                assert_eq!(status.borrow().denied_for(link.scope), denied);
                assert_eq!(
                    status.borrow().denial_stage(),
                    denied.then_some("navigation")
                );
                assert!(!status.borrow().denied_for(scope()));
            };
            tokio::join!(desktop, server);
        }
    }
}

async fn get(peer: &mut Peer, body: &str) {
    let mut reply = vec![0x49];
    reply.extend(((body.len() + 3) as u16).to_be_bytes());
    reply.extend(body.as_bytes());
    expect(peer, 0x83, &reply).await;
}

#[tokio::test]
async fn scan_to_scoped_observation_preserves_disagreement() {
    let (io, peer) = duplex(128);
    let id = 17u64;
    let body = Uuid::now_v7().to_string();
    let first = Uuid::now_v7().to_string();
    let second = Uuid::now_v7().to_string();
    let server = async {
        let mut peer = Codec::new(peer, 4096, 4096).unwrap();
        handshake(&mut peer).await;
        let page = format!(
            "<MAP-msg-listing><msg handle='{id:02X}' sender_addressing='{first}'/></MAP-msg-listing>"
        );
        // Only the first scan page carries recipient evidence.
        let initial = page.replace(
            "/>",
            &format!(" recipient_addressing='{first}&#59;{second}'/>"),
        );
        for xml in [&initial, "<MAP-msg-listing/>", &page, &page] {
            get(&mut peer, xml).await;
        }
        let message = format!(
            "BEGIN:BMSG\r\nVERSION:1.0\r\nSTATUS:UNREAD\r\nTYPE:SMS_GSM\r\nFOLDER:telecom/msg/inbox\r\nBEGIN:VCARD\r\nVERSION:2.1\r\nTEL:   \r\nTEL:{second}\r\nEMAIL:  \r\nEND:VCARD\r\nBEGIN:BENV\r\nBEGIN:BBODY\r\nCHARSET:UTF-8\r\nLENGTH:{}\r\nBEGIN:MSG\r\n{body}\r\nEND:MSG\r\nEND:BBODY\r\nEND:BENV\r\nEND:BMSG\r\n",
            22 + body.len()
        );
        get(&mut peer, &message).await;
    };
    let desktop = async {
        let mut link = link(io).await;
        let (tx, mut rx) = mpsc::channel(1);
        assert!(!inbox::sync(&mut link, &tx, None).await.unwrap());
        let Event::Observation {
            live,
            generation,
            observation,
        } = rx.try_recv().unwrap();
        assert!(!live);
        assert!(generation == 1 && observation.scope == link.scope);
        assert!(observation.external_id == id.to_be_bytes());
        assert!(observation.evidence.suspected_group);
        assert!(observation.evidence.sender.as_ref() == Some(&second));
        assert!(observation.evidence.alternate_sender.as_ref() == Some(&first));
        assert!(
            observation.evidence.service == Service::Unknown && observation.evidence.body == body
        );
    };
    tokio::join!(desktop, server);
}

#[test]
fn bounded_contact_expansion() {
    let snapshot = tuxt_pbap::Snapshot {
        cards: vec![tuxt_pbap::Card {
            formatted_name: Some("x".repeat(2048)),
            given: None,
            family: None,
            phones: vec![1.to_string(); 4096],
            emails: vec![],
        }],
    };
    assert!(transport::expand(snapshot).is_err());
}

#[tokio::test]
async fn supplemental_listing_falls_back_only_on_unsupported_requests() {
    for code in [0xc0, 0xd1, 0xc1, 0xc3] {
        let (io, peer) = duplex(128);
        let server = async {
            let mut peer = Codec::new(peer, 4096, 4096).unwrap();
            handshake(&mut peer).await;
            for _ in 0..2 {
                get(&mut peer, "<MAP-msg-listing/>").await;
            }
            let request = peer.read().await.unwrap();
            assert!(request.payload.ends_with(&[16, 4, 0, 0, 0, 0x28]));
            peer.write(code, &[]).await.unwrap();
            if matches!(code, 0xc0 | 0xd1) {
                let request = peer.read().await.unwrap();
                assert!(request.payload.ends_with(&[16, 4, 0, 0, 0, 0x1f]));
                let body = b"<MAP-msg-listing/>";
                let mut end = vec![0x49, 0, (body.len() + 3) as u8];
                end.extend(body);
                peer.write(0xa0, &end).await.unwrap();
            }
        };
        let desktop = async {
            let mut link = link(io).await;
            let (tx, _rx) = mpsc::channel(1);
            let result = inbox::sync(&mut link, &tx, None).await;
            match code {
                0xc0 | 0xd1 => assert!(matches!(result, Ok(false))),
                _ => assert!(
                    matches!(result, Err(tuxt_map::Error::Obex(tuxt_obex::Error::Refused(c))) if c==code)
                ),
            }
        };
        tokio::join!(server, desktop);
    }
}

#[tokio::test]
async fn malformed_retrieval_does_not_hide_another_listing_row() {
    exercise_malformed_retrieval(true).await;
}

#[tokio::test]
async fn short_supplemental_page_does_not_discard_the_rest_of_a_scan() {
    exercise_malformed_retrieval(false).await;
}

async fn exercise_malformed_retrieval(notification: bool) {
    let (io, peer) = duplex(128);
    let server = async {
        let mut peer = Codec::new(peer, 4096, 4096).unwrap();
        handshake(&mut peer).await;
        let page = format!(
            "<MAP-msg-listing><msg handle='{:X}'/><msg handle='{:X}'/></MAP-msg-listing>",
            4, 5
        );
        if notification {
            get(&mut peer, &page).await;
        } else {
            let boundary = format!("<MAP-msg-listing><msg handle='{:X}'/></MAP-msg-listing>", 5);
            for xml in [
                &page,
                &boundary,
                "<MAP-msg-listing/>",
                &page,
                "<MAP-msg-listing/>",
            ] {
                get(&mut peer, xml).await;
            }
        }
        // One malformed retrieval, then the next handle without a duplicate GET.
        get(&mut peer, "").await;
        let body = Uuid::now_v7().to_string();
        let message = format!(
            "BEGIN:BMSG\r\nVERSION:1.0\r\nSTATUS:UNREAD\r\nTYPE:SMS_GSM\r\nFOLDER:telecom/msg/inbox\r\nBEGIN:BENV\r\nBEGIN:BBODY\r\nCHARSET:UTF-8\r\nLENGTH:{}\r\nBEGIN:MSG\r\n{body}\r\nEND:MSG\r\nEND:BBODY\r\nEND:BENV\r\nEND:BMSG\r\n",
            22 + body.len()
        );
        get(&mut peer, &message).await;
    };
    let desktop = async {
        let mut link = link(io).await;
        let (tx, mut rx) = mpsc::channel(1);
        let callback = mns::Event {
            generation: 1,
            instance: 0,
            kind: mns::Kind::NewMessage,
            handle: Some(Handle::parse(&format!("{:x}", 4)).unwrap()),
            folder: None,
        };
        assert!(
            inbox::sync(&mut link, &tx, notification.then_some(callback))
                .await
                .unwrap()
        );
        let Event::Observation { observation, .. } = rx.try_recv().unwrap();
        assert!(observation.external_id == 5u64.to_be_bytes());
    };
    tokio::join!(desktop, server);
}

#[tokio::test(start_paused = true)]
async fn guard_denial_or_timeout_after_navigation_writes_no_put() {
    for stall in [false, true] {
        let (io, peer) = duplex(128);
        let (ready, mut signal) = oneshot::channel();
        let server = async move {
            let mut peer = Codec::new(peer, 4096, 4096).unwrap();
            handshake(&mut peer).await;
            expect(&mut peer, 0x85, &[]).await;
            assert_eq!(peer.read().await.unwrap().code, 0x85);
            ready.send(()).unwrap();
            peer.write(0xa0, &[]).await.unwrap();
            assert!(peer.read().await.is_err());
        };
        let desktop = async move {
            let mut link = link(io).await;
            let recipient = format!("{}@example.invalid", Uuid::now_v7());
            let attempt = Attempt::new(&recipient, &Uuid::now_v7().to_string()).unwrap();
            let guard = Box::pin(async move {
                signal.try_recv().unwrap();
                if stall {
                    std::future::pending::<()>().await;
                }
                false
            });
            let (updates, status) = watch::channel(Status::default());
            assert_eq!(link.submit(attempt, guard, &updates).await, Outcome::Failed);
            assert!(!status.borrow().permission_required);
            assert!(link.client.is_none());
        };
        tokio::join!(desktop, server);
    }
}

#[tokio::test]
async fn read_only_check_only_connects_navigates_and_disconnects() {
    let (stream, remote) = duplex(1024);
    let phone = async {
        let mut peer = Codec::new(remote, 4096, 4096).unwrap();
        handshake(&mut peer).await;
        expect(&mut peer, 0x81, &[]).await;
    };
    let (result, ()) = tokio::join!(
        transport::navigate_inbox(stream, transport::Probe::Navigation),
        phone
    );
    assert_eq!(result, Ok(()));
}

#[tokio::test]
async fn size_probe_uses_one_get_and_disconnects_even_on_missing_size() {
    for valid in [true, false] {
        let (stream, remote) = duplex(1024);
        let phone = async {
            let mut peer = Codec::new(remote, 4096, 4096).unwrap();
            handshake(&mut peer).await;
            let response: &[u8] = if valid {
                &[0x4c, 0, 7, 0x12, 2, 0, 0]
            } else {
                &[]
            };
            expect(&mut peer, 0x83, response).await;
            expect(&mut peer, 0x81, &[]).await;
        };
        let (result, ()) = tokio::join!(
            transport::navigate_inbox(stream, transport::Probe::Size),
            phone
        );
        assert_eq!(
            result,
            if valid {
                Ok(())
            } else {
                Err(InboxCheckError::Size)
            }
        );
    }
}

#[tokio::test]
async fn listing_probe_disconnects_without_following_the_handle() {
    let (stream, remote) = duplex(1024);
    let phone = async {
        let mut peer = Codec::new(remote, 4096, 4096).unwrap();
        handshake(&mut peer).await;
        let listing = format!(
            r#"<MAP-msg-listing><msg handle="{:x}"/></MAP-msg-listing>"#,
            u64::MAX
        );
        let mut response = vec![0x49];
        response.extend(((listing.len() + 3) as u16).to_be_bytes());
        response.extend(listing.as_bytes());
        expect(&mut peer, 0x83, &response).await;
        expect(&mut peer, 0x81, &[]).await;
    };
    let (result, ()) = tokio::join!(
        transport::navigate_inbox(stream, transport::Probe::Listing),
        phone
    );
    assert_eq!(result, Ok(()));
}

#[tokio::test]
async fn overlap_probe_only_lists_then_disconnects() {
    let (stream, remote) = duplex(1024);
    let phone = async {
        let mut peer = Codec::new(remote, 4096, 4096).unwrap();
        handshake(&mut peer).await;
        for start in [0, 1, 0] {
            let mut xml = String::from("<MAP-msg-listing>");
            for id in start..2 {
                xml.push_str(&format!(r#"<msg handle="{id:x}"/>"#));
            }
            xml.push_str("</MAP-msg-listing>");
            let mut response = vec![0x49];
            response.extend(((xml.len() + 3) as u16).to_be_bytes());
            response.extend(xml.as_bytes());
            expect(&mut peer, 0x83, &response).await;
        }
        expect(&mut peer, 0x81, &[]).await;
    };
    let (result, ()) = tokio::join!(
        transport::navigate_inbox(stream, transport::Probe::Overlap),
        phone
    );
    assert_eq!(result, Ok(()));
}

#[tokio::test]
async fn session_check_compares_numeric_sets_and_closes_before_reopening() {
    for (pages, expected) in [
        (vec![vec![10, 11], vec![11, 10]], Ok(())),
        (
            vec![vec![10, 11], vec![11, 12]],
            Err(InboxCheckError::ChangedSample),
        ),
        (
            vec![vec![10, 11], vec![]],
            Err(InboxCheckError::ShortSample),
        ),
        (vec![vec![10]], Err(InboxCheckError::ShortSample)),
        (vec![vec![10, 10]], Err(InboxCheckError::Listing)),
    ] {
        let (tx, mut rx) = mpsc::channel(1);
        let desktop = async {
            let result = transport::compare_sessions(|| {
                let (stream, remote) = duplex(1024);
                tx.try_send(remote).unwrap();
                std::future::ready(Ok(stream))
            })
            .await;
            drop(tx);
            assert_eq!(result, expected);
        };
        let phone = async {
            for (index, page) in pages.into_iter().enumerate() {
                let remote = rx.recv().await.unwrap();
                let mut peer = Codec::new(remote, 4096, 4096).unwrap();
                handshake(&mut peer).await;
                let request = peer.read().await.unwrap();
                assert_eq!(request.code, 0x83);
                assert!(
                    request
                        .payload
                        .ends_with(&[0x4c, 0, 17, 1, 2, 0, 2, 2, 2, 0, 0, 16, 4, 0, 0, 0, 2])
                );
                let mut xml = String::from("<MAP-msg-listing>");
                for id in page {
                    let value = if index == 0 {
                        format!("{id:x}")
                    } else {
                        format!("{id:016X}")
                    };
                    xml.push_str(&format!(r#"<msg handle="{value}"/>"#));
                }
                xml.push_str("</MAP-msg-listing>");
                let mut response = vec![0x49];
                response.extend(((xml.len() + 3) as u16).to_be_bytes());
                response.extend(xml.as_bytes());
                peer.write(0xa0, &response).await.unwrap();
                assert_eq!(peer.read().await.unwrap().code, 0x81);
                assert!(rx.is_empty());
                peer.write(0xa0, &[]).await.unwrap();
            }
            assert!(rx.recv().await.is_none());
        };
        tokio::join!(desktop, phone);
    }
}

#[tokio::test]
async fn folder_probe_only_navigates_existing_folders_and_stops_on_refusal() {
    for refused in [None, Some(0), Some(1), Some(2), Some(3)] {
        let (stream, remote) = duplex(1024);
        let phone = async {
            let mut peer = Codec::new(remote, 4096, 4096).unwrap();
            handshake(&mut peer).await;
            for (index, folder) in [None, Some("outbox"), None, Some("inbox")]
                .into_iter()
                .enumerate()
            {
                let packet = peer.read().await.unwrap();
                assert_eq!(packet.code, 0x85);
                // Both SETPATH flags include "don't create".
                let expected = match folder {
                    None => vec![3, 0],
                    Some(name) => {
                        let mut bytes = vec![2, 0, 1, 0, (5 + 2 * name.len()) as u8];
                        bytes.extend(name.encode_utf16().chain([0]).flat_map(u16::to_be_bytes));
                        bytes
                    }
                };
                assert_eq!(packet.payload, expected);
                if refused == Some(index) {
                    peer.write(0xc3, &[]).await.unwrap();
                    assert!(peer.read().await.is_err());
                    return;
                }
                peer.write(0xa0, &[]).await.unwrap();
            }
            expect(&mut peer, 0x81, &[]).await;
        };
        let (result, ()) = tokio::join!(
            transport::navigate_inbox(stream, transport::Probe::FolderRoundTrip),
            phone
        );
        assert_eq!(
            result,
            match refused {
                None => Ok(()),
                Some(0 | 1) => Err(InboxCheckError::EnterOutbox),
                Some(_) => Err(InboxCheckError::ReturnInbox),
            }
        );
    }
}

#[tokio::test(start_paused = true)]
async fn notification_probe_only_registers_and_unregisters_even_on_callback_timeout() {
    for connected in [true, false] {
        let (stream, remote) = duplex(1024);
        let (status, ready) = watch::channel(Status::default());
        let phone = async {
            let mut peer = Codec::new(remote, 4096, 4096).unwrap();
            handshake(&mut peer).await;
            for enabled in [1, 0] {
                let packet = peer.read().await.unwrap();
                assert_eq!(packet.code, 0x82);
                let mut expected = b"\x42\x00\x25x-bt/MAP-NotificationRegistration\0".to_vec();
                expected.extend([0x4c, 0, 6, 14, 1, enabled, 0x49, 0, 4, b'0']);
                assert_eq!(packet.payload, expected);
                peer.write(0xa0, &[]).await.unwrap();
                if enabled == 1 && connected {
                    status.send_modify(|s| s.mns = true);
                }
            }
            expect(&mut peer, 0x81, &[]).await;
        };
        let (result, ()) = tokio::join!(transport::notification_round_trip(stream, ready), phone);
        assert_eq!(
            result,
            if connected {
                Ok(())
            } else {
                Err(InboxCheckError::Callback)
            }
        );
    }
}

#[test]
fn callback_loss_during_scan_needs_a_fresh_pass() {
    for disconnected in [true, false] {
        let (updates, status) = watch::channel(Status {
            generation: 2,
            mns: true,
            ..Status::default()
        });
        let lost = AtomicBool::new(false);
        callback_loss(&updates, 1, &lost, true);
        assert!(!status.borrow().gap && status.borrow().mns && !lost.load(Ordering::Relaxed));
        callback_loss(&updates, 2, &lost, disconnected);
        assert!(status.borrow().gap);
        assert_eq!(status.borrow().mns, !disconnected);
        finish_scan(&updates, &lost, true, false);
        assert!(status.borrow().gap);
        assert!(lost.swap(false, Ordering::Relaxed));
        finish_scan(&updates, &lost, false, false);
        assert!(status.borrow().gap);
        finish_scan(&updates, &lost, true, false);
        assert!(!status.borrow().gap);
    }
}

#[test]
fn resume_invalidates_profiles_and_generation_guard_before_the_next_poll() {
    let route = scope();
    let status = Status {
        scope: Some(route),
        map: true,
        pbap: true,
        mns: true,
        generation: 5,
        suspend_time: Duration::from_secs(100),
        ..Default::default()
    };
    assert!(
        status
            .after_sleep(Duration::from_millis(100001))
            .current(5, route)
    );
    // A listener can already be ready while MAP registration is pending.
    let opening = Status {
        map: false,
        ..status
    };
    assert!(!opening.slept_since_open(Duration::from_millis(100001)));
    assert!(opening.slept_since_open(Duration::from_millis(100200)));
    assert!(!opening.after_sleep(Duration::from_millis(100200)).mns);
    let resumed = status.after_sleep(Duration::from_millis(100200));
    assert!(!resumed.current(5, route));
    assert!(resumed.gap && !resumed.mns && !resumed.pbap && !resumed.map);
}

#[tokio::test]
async fn failed_map_keeps_advertisement_only_until_retry() {
    let mut pending = None;
    let (first, mut closed) = oneshot::channel::<()>();
    transport::renew_profile(&mut pending, async { Ok(((), first)) })
        .await
        .unwrap();
    // A failed MAP handshake leaves the profile in the actor.
    assert!(matches!(
        closed.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    // Even if BlueZ is unavailable on retry, the old handle must be gone.
    assert!(
        transport::renew_profile(&mut pending, async {
            assert!(matches!(
                closed.try_recv(),
                Err(oneshot::error::TryRecvError::Closed)
            ));
            Err::<((), _), _>(Error)
        })
        .await
        .is_err()
    );
    assert!(pending.is_none());
    let (next, received) = oneshot::channel::<()>();
    transport::renew_profile(&mut pending, async { Ok(((), next)) })
        .await
        .unwrap();
    pending.take().unwrap().send(()).unwrap();
    received.await.unwrap();
}

#[tokio::test]
async fn disconnect_preserves_scoped_access_denial_for_recovery() {
    let saved = scope();
    let (commands, queue) = mpsc::channel(1);
    let (updates, status) = watch::channel(Status {
        scope: Some(saved),
        permission_required: true,
        denial: Some(Denial::Listing),
        gap: true,
        ..Default::default()
    });
    let (events, _rx) = mpsc::channel(1);
    let actor = tokio::spawn(run(queue, updates, events));
    let provider = Provider { commands, status };
    provider.disconnect().await.unwrap();
    let state = provider.status();
    assert!(state.permission_required && state.gap && !state.map);
    assert!(state.scope == Some(saved));
    assert!(provider.recover(String::new(), saved).await.is_err());
    assert_eq!(provider.status().generation(), state.generation());
    assert_eq!(provider.status().denial_stage(), Some("listing"));
    // An explicit attempt can clear it. An invalid locator keeps this offline.
    assert!(provider.connect(String::new(), saved, false).await.is_err());
    assert!(!provider.status().permission_required);
    assert_eq!(provider.status().denial_stage(), None);
    drop(provider);
    actor.await.unwrap();
}

#[tokio::test]
async fn recovery_defers_unresolved_services_before_and_after_transport_open() {
    use transport::{Readiness::*, recovery_transport};
    for (before, after, opened, allowed) in [
        (Ok(Resolving), Ok(Ready), false, false),
        (Err(Error), Ok(Ready), false, false),
        (Ok(Disconnected), Ok(Disconnected), true, false),
        (Ok(Ready), Err(Error), true, false),
        (Ok(Ready), Ok(Resolving), true, false),
        (Ok(Disconnected), Ok(Ready), true, true),
        (Ok(Ready), Ok(Ready), true, true),
    ] {
        let (status, _) = watch::channel(Status {
            suspend_time: suspend_time(),
            ..Default::default()
        });
        let mut samples = [before, after].into_iter();
        let mut attempted = false;
        let result = recovery_transport(
            ConnectMode::Recovery,
            &status,
            || std::future::ready(samples.next().unwrap()),
            async {
                attempted = true;
                Ok(())
            },
        )
        .await;
        assert_eq!(attempted, opened);
        assert_eq!(result.is_ok(), allowed);
    }
    for mode in [ConnectMode::Pair, ConnectMode::Explicit] {
        assert!(
            recovery_transport(
                mode,
                &watch::channel(Status::default()).0,
                || std::future::ready(Err(Error)),
                async { Ok(()) }
            )
            .await
            .is_ok()
        );
    }
}

#[test]
fn only_explicit_access_refusals_set_a_scoped_denial() {
    use tuxt_map::Error::{Navigation, Obex};
    use tuxt_obex::Error::{Refused, Timeout};
    let saved = scope();
    for (error, stage, expected) in [
        (Obex(Refused(0xc1)), Denial::Handshake, Some("handshake")),
        (
            Navigation(1, Refused(0xc3)),
            Denial::Handshake,
            Some("navigation"),
        ),
        (
            Obex(Refused(0xc3)),
            Denial::Notifications,
            Some("notifications"),
        ),
        (Obex(Refused(0xc1)), Denial::Listing, Some("listing")),
        (Obex(Refused(0xc0)), Denial::Listing, None),
        (Obex(Refused(0xd3)), Denial::Handshake, None),
        (Navigation(0, Refused(0xc4)), Denial::Handshake, None),
        (Obex(Timeout), Denial::Handshake, None),
    ] {
        let (updates, state) = watch::channel(Status {
            scope: Some(saved),
            ..Default::default()
        });
        transport::classify_access(&updates, error, stage);
        assert_eq!(state.borrow().denial_stage(), expected);
        assert_eq!(state.borrow().denied_for(saved), expected.is_some());
        assert!(!state.borrow().denied_for(scope()));
    }
}

#[tokio::test(start_paused = true)]
async fn unresolved_cache_has_bounded_grace_and_still_requires_secure_map() {
    use transport::{Readiness::*, recovery_transport};
    let saved = scope();
    let mode = ConnectMode::Recovery;
    let sleep = suspend_time();
    let (status, _) = watch::channel(Status::default().opening(saved, 1, mode, sleep));
    for elapsed in [0, 29] {
        tokio::time::advance(Duration::from_secs(elapsed)).await;
        let result: Result<()> =
            recovery_transport(mode, &status, || std::future::ready(Ok(Resolving)), async {
                panic!("transport opened during discovery grace")
            })
            .await;
        assert!(result.is_err());
        let previous = *status.borrow();
        status.send_replace(previous.opening(saved, previous.generation + 1, mode, sleep));
    }
    tokio::time::advance(Duration::from_secs(1)).await;
    let waiting = *status.borrow();
    assert!(waiting.resolving_since.is_some());
    assert!(!waiting.unresolved_probe);
    for (scope, action, sleep) in [
        (scope(), mode, Duration::ZERO),
        (saved, ConnectMode::Explicit, Duration::ZERO),
        (saved, mode, sleep + Duration::from_secs(2)),
    ] {
        assert!(
            waiting
                .opening(scope, 4, action, sleep)
                .resolving_since
                .is_none()
        );
    }
    let unresolved = || std::future::ready(Ok(Resolving));
    assert!(
        recovery_transport(mode, &status, unresolved, async { Err::<(), _>(Error) })
            .await
            .is_err()
    );
    assert!(status.borrow().unresolved_probe);
    assert!(
        !status
            .borrow()
            .opening(saved, 4, mode, Duration::ZERO)
            .unresolved_probe
    );
    for after in [Err(Error), Ok(Disconnected), Ok(Ready), Ok(Resolving)] {
        status.send_replace(waiting);
        let mut samples = [Ok(Resolving), after].into_iter();
        let result = recovery_transport(
            mode,
            &status,
            || std::future::ready(samples.next().unwrap()),
            async { Ok(()) },
        )
        .await;
        assert_eq!(result.is_ok(), matches!(after, Ok(Ready | Resolving)));
        assert!(samples.next().is_none());
        let state = *status.borrow();
        assert_eq!(state.resolving_since.is_some(), after == Ok(Resolving));
        assert!(state.gap && !state.map && !state.mns && !state.permission_required);
    }
}

#[tokio::test(start_paused = true)]
async fn adapter_recovery_keeps_one_secure_stream_until_discovery_settles() {
    use transport::{Readiness::*, recovery_transport};
    for (next, seconds, allowed) in [
        (Ok(Ready), 1, true),
        (Ok(Resolving), 30, true),
        (Ok(Disconnected), 1, false),
        (Err(Error), 1, false),
    ] {
        let (status, _) = watch::channel(Status::default().opening(
            scope(),
            1,
            ConnectMode::Recovery,
            suspend_time(),
        ));
        let start = tokio::time::Instant::now();
        let mut samples = [Ok(Disconnected), Ok(Resolving)].into_iter();
        let (stream, mut peer) = duplex(1);
        let result = recovery_transport(
            ConnectMode::Recovery,
            &status,
            || std::future::ready(samples.next().unwrap_or(next)),
            async { Ok(stream) },
        )
        .await;
        assert_eq!(result.is_ok(), allowed);
        assert_eq!(start.elapsed(), Duration::from_secs(seconds));
        assert!(status.borrow().waiting_on_stream);
        assert!(!status.borrow().map && status.borrow().gap);
        drop(result);
        use tokio::io::AsyncReadExt;
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
    }
}

#[test]
fn shared_contacts_keep_local_numbers_and_filter_invalid_email() {
    let card = tuxt_pbap::Card {
        formatted_name: Some("Fixture".into()),
        phones: vec![
            "+1 (202) 555-0100".into(),
            "555-0100".into(),
            "+44 (0) 20 1234 5678".into(),
        ],
        emails: vec!["valid@example.invalid".into(), "not an email".into()],
        ..Default::default()
    };
    let rows = transport::expand(tuxt_pbap::Snapshot { cards: vec![card] }).unwrap();
    assert_eq!(
        rows.iter().map(|(_, a)| a.as_str()).collect::<Vec<_>>(),
        [
            "+12025550100",
            "555-0100",
            "+44 (0) 20 1234 5678",
            "valid@example.invalid"
        ]
    );
}

#[test]
fn shared_email_and_formatted_numbers_do_not_select_an_arbitrary_name() {
    let card = |name: &str, phone: &str| tuxt_pbap::Card {
        formatted_name: Some(name.into()),
        phones: vec![phone.into()],
        emails: vec!["shared@example.invalid".into()],
        ..Default::default()
    };
    let rows = transport::expand(tuxt_pbap::Snapshot {
        cards: vec![
            card("One", "+1 (202) 555-0100"),
            card("Two", "+12025550100"),
            card("One", "+12025550100"),
        ],
    })
    .unwrap();
    assert!(rows.is_empty());
}

#[tokio::test]
async fn map_setup_distinguishes_access_refusals_from_callback_readiness() {
    // CONNECT, notification registration, three SETPATHs. No operation may
    // follow a refusal. The peer never supplies an inbound MNS connection.
    for (step, expected) in [
        (0, Some("handshake")),
        (1, Some("notifications")),
        (2, Some("navigation")),
        (3, Some("navigation")),
        (4, Some("navigation")),
        (5, None),
    ] {
        for refusal in [0xc1, 0xc3] {
            let (stream, peer) = duplex(512);
            let (updates, state) = watch::channel(Status {
                paired: true,
                scope: Some(scope()),
                ..Default::default()
            });
            let server = async move {
                let mut peer = Codec::new(peer, 4096, 4096).unwrap();
                for (index, code) in [0x80, 0x82, 0x85, 0x85, 0x85].into_iter().enumerate() {
                    assert_eq!(peer.read().await.unwrap().code, code);
                    if index == step {
                        peer.write(refusal, &[]).await.unwrap();
                        break;
                    }
                    peer.write(0xa0, if index == 0 { &[16, 0, 16, 0] } else { &[] })
                        .await
                        .unwrap();
                }
                assert!(peer.read().await.is_err());
            };
            let desktop = async {
                let client = transport::open_mas(stream, &updates).await?;
                transport::register_notifications(client, &updates).await?;
                Ok::<(), Error>(())
            };
            let (result, ()) = tokio::join!(desktop, server);
            assert_eq!(result.is_err(), expected.is_some());
            let status = *state.borrow();
            assert!(status.paired && !status.mns);
            assert_eq!(status.denial_stage(), expected);
            assert_eq!(status.permission_required, expected.is_some());
            if expected.is_some() {
                for mode in [ConnectMode::Pair, ConnectMode::Explicit] {
                    assert_eq!(status.retain_advertisement(mode, false), step == 0);
                    assert!(!status.retain_advertisement(mode, true));
                }
                assert!(!status.retain_advertisement(ConnectMode::Recovery, false));
            }
        }
    }
}

#[test]
fn blocked_or_unpaired_device_cannot_keep_a_denied_advertisement() {
    let mut state = Status::default();
    state.deny(Denial::Handshake);
    assert!(!state.retain_advertisement(ConnectMode::Pair, false));
    state.paired = true;
    state.deny(Denial::Blocked);
    assert!(!state.retain_advertisement(ConnectMode::Explicit, false));
}

#[tokio::test(start_paused = true)]
async fn interactive_pairing_waits_for_local_mns_not_mas() {
    let mas = bluer::Uuid::from_u128(0x00001132_0000_1000_8000_00805f9b34fb);
    let mns = bluer::Uuid::from_u128(0x00001133_0000_1000_8000_00805f9b34fb);
    let mut samples = [None, Some([mas].into()), Some([mns].into())].into_iter();
    transport::await_mns_publication(|| std::future::ready(Ok(samples.next().unwrap())))
        .await
        .unwrap();
    assert_eq!(samples.len(), 0);
    // A later check must not rely on the previously observed UUID.
    assert_eq!(
        transport::await_mns_publication(|| async { Ok(Some([mas].into())) }).await,
        Err(Error)
    );
    assert_eq!(
        transport::await_mns_publication(std::future::pending).await,
        Err(Error)
    );
    let mut reads = 0;
    assert_eq!(
        transport::await_mns_publication(|| {
            reads += 1;
            std::future::ready(Err(Error))
        })
        .await,
        Err(Error)
    );
    assert_eq!(reads, 1);
}

#[test]
fn mns_registration_matches_authenticated_rfcomm_record() {
    let profile = transport::mns_profile();
    assert_eq!(profile.uuid, transport::MNS_UUID);
    assert_eq!(profile.role, Some(bluer::rfcomm::Role::Server));
    assert_eq!(profile.require_authentication, Some(true));
    assert_eq!(profile.channel, Some(17));
    assert_eq!(profile.version, Some(0x0101));
    assert_eq!(profile.psm, None);
    assert_eq!(
        profile.service_record.as_deref(),
        Some(include_str!("mns.xml"))
    );
}

#[tokio::test]
async fn setup_only_sends_one_mas_connect_and_closes_without_selecting_a_folder() {
    for (reply, close) in [(0xa0, 0xa0), (0xc1, 0), (0xc3, 0), (0xa0, 0xc3), (0xa0, 0)] {
        let (stream, peer) = duplex(512);
        let (updates, state) = watch::channel(Status::default());
        let server = async move {
            let mut peer = Codec::new(peer, 4096, 4096).unwrap();
            let connect = peer.read().await.unwrap();
            assert_eq!(connect.code, 0x80);
            assert_eq!(&connect.payload[4..7], &[0x46, 0, 19]);
            assert_eq!(
                &connect.payload[7..],
                &0xbb582b40_420c_11db_b0de_0800200c9a66_u128.to_be_bytes()
            );
            let params = [16, 0, 16, 0, 0xcb, 0, 0, 0, 1];
            peer.write(reply, if close == 0 { &[] } else { &params })
                .await
                .unwrap();
            if close != 0 {
                let disconnect = peer.read().await.unwrap();
                assert_eq!(disconnect.code, 0x81);
                assert_eq!(disconnect.payload, &params[4..]);
                peer.write(close, &[]).await.unwrap();
            }
            assert!(peer.read().await.is_err());
        };
        let (result, ()) = tokio::join!(transport::permission_handshake(stream, &updates), server);
        assert_eq!(result.is_ok(), close == 0xa0);
        let status = *state.borrow();
        assert!(!status.map && !status.mns && !status.pbap);
        assert_eq!(
            status.denial_stage(),
            (reply != 0xa0).then_some("handshake")
        );
    }
}

#[test]
fn only_the_current_uninterrupted_paired_scope_can_resume_a_hold() {
    let selected = scope();
    let now = Duration::from_secs(2);
    let mut state = Status::default().opening(selected, 1, ConnectMode::PairNew, now);
    assert!(!state.can_resume_hold(selected, now));
    state.paired = true;
    assert!(state.can_resume_hold(selected, now));
    assert!(!state.can_resume_hold(scope(), now));
    assert!(!state.can_resume_hold(selected, now + Duration::from_secs(1)));
    state.deny(Denial::Handshake);
    assert!(!state.can_resume_hold(selected, now));
}
