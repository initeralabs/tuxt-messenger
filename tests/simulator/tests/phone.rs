// SPDX-License-Identifier: MPL-2.0

//! A scripted phone. Small duplex buffers force progress on both sides.
use tokio::{
    io::{DuplexStream, duplex},
    sync::mpsc,
    time::{Duration, timeout},
};
use tuxt_map::{Client, Mailbox, inbox::Batch, mns};
use tuxt_obex::{Codec, headers, session::Limits};

type Peer = Codec<DuplexStream>;
const ID: [u8; 5] = [0xcb, 0, 0, 0, 1];
const TARGET: [u8; 16] = 0xbb582b41_420c_11db_b0de_0800200c9a66_u128.to_be_bytes();

fn link() -> (DuplexStream, Peer) {
    let (a, b) = duplex(32);
    (a, Codec::new(b, 4096, 4096).unwrap())
}
fn field(id: u8, value: &[u8]) -> Vec<u8> {
    let mut out = vec![id];
    out.extend(u16::try_from(value.len() + 3).unwrap().to_be_bytes());
    out.extend(value);
    out
}
fn name(text: &str) -> Vec<u8> {
    field(
        1,
        &text
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>(),
    )
}
async fn read(peer: &mut Peer, code: u8) -> Vec<u8> {
    let packet = peer.read().await.unwrap();
    assert_eq!(packet.code, code);
    packet.payload
}
async fn register(peer: &mut Peer, enabled: bool) {
    let fields = read(peer, 0x82).await;
    assert!(
        fields
            == [
                ID.to_vec(),
                field(0x42, b"x-bt/MAP-NotificationRegistration\0"),
                field(0x4c, &[14, 1, u8::from(enabled)]),
                field(0x49, b"0")
            ]
            .concat()
    );
    peer.write(0xa0, &[]).await.unwrap();
}
async fn open_folder(peer: &mut Peer, folder: &str) {
    let hello = read(peer, 0x80).await;
    assert!(
        hello[4..]
            == field(
                0x46,
                &0xbb582b40_420c_11db_b0de_0800200c9a66_u128.to_be_bytes()
            )
    );
    peer.write(0xa0, &[&[16, 0, 16, 0][..], &ID].concat())
        .await
        .unwrap();
    for segment in ["telecom", "msg", folder] {
        let path = read(peer, 0x85).await;
        assert!(path == [&[2, 0][..], &ID, &name(segment)].concat());
        peer.write(0xa0, &[]).await.unwrap();
    }
}
async fn inbox(peer: &mut Peer) {
    open_folder(peer, "inbox").await;
    register(peer, true).await;
}
async fn subscribe(io: DuplexStream) -> Client<DuplexStream> {
    let mut client = Client::connect(io, Limits::default(), Mailbox::Inbox)
        .await
        .unwrap();
    client.notifications(true).await.unwrap();
    client
}
async fn callback(peer: &mut Peer) {
    let hello = [vec![16, 0, 16, 0], field(0x46, &TARGET)].concat();
    peer.write(0x80, &hello).await.unwrap();
    let reply = read(peer, 0xa0).await;
    assert!(reply[4..] == [ID.to_vec(), field(0x4a, &TARGET)].concat());
}
async fn event(peer: &mut Peer, instance: u8, kind: &str, id: u8) {
    let xml = format!(
        "<MAP-event-report version='1.0'><event type='{kind}' handle='{id:02X}' folder='telecom/msg/inbox'/></MAP-event-report>"
    );
    let (a, b) = xml.as_bytes().split_at(41);
    let start = [
        ID.to_vec(),
        field(0x42, b"x-bt/MAP-event-report\0"),
        field(0x4c, &[15, 1, instance]),
        field(0x48, a),
    ]
    .concat();
    peer.write(2, &start).await.unwrap();
    read(peer, 0x90).await;
    peer.write(0x82, &field(0x49, b)).await.unwrap();
    read(peer, 0xa0).await;
}
async fn request(peer: &mut Peer, id: u8) {
    let fields = read(peer, 0x83).await;
    assert!(
        fields
            == [
                ID.to_vec(),
                field(0x42, b"x-bt/message\0"),
                name(&format!("{id:02X}")),
                field(0x4c, &[20, 1, 1])
            ]
            .concat()
    );
}
async fn respond(peer: &mut Peer, id: u8) {
    let data = format!(
        "BEGIN:BMSG\r\nVERSION:1.0\r\nSTATUS:UNREAD\r\nTYPE:SMS_GSM\r\nFOLDER:telecom/msg/inbox\r\nBEGIN:BENV\r\nBEGIN:BBODY\r\nCHARSET:UTF-8\r\nLENGTH:24\r\nBEGIN:MSG\r\n{id:02X}\r\nEND:MSG\r\nEND:BBODY\r\nEND:BENV\r\nEND:BMSG\r\n"
    );
    peer.write(0xa0, &field(0x49, data.as_bytes()))
        .await
        .unwrap();
}
async fn check(batch: &mut Batch, client: &mut Client<DuplexStream>, id: u8) {
    let got = batch.retrieve_next(client).await.unwrap().unwrap();
    assert!(got.handle.as_str() == format!("{id:02X}") && got.message.text == got.handle.as_str());
}
async fn page(peer: &mut Peer, offset: u16, ids: &[u8]) {
    let fields = read(peer, 0x83).await;
    let params = headers(&fields)
        .map(Result::unwrap)
        .find(|h| h.id == 0x4c)
        .unwrap();
    assert_eq!(&params.value[..6], &[1, 2, 0, 8, 2, 2]);
    assert_eq!(&params.value[6..8], &offset.to_be_bytes());
    let mut xml = String::from("<MAP-msg-listing>");
    for id in ids {
        xml.push_str(&format!("<msg handle='{id:02X}'/>"));
    }
    xml.push_str("</MAP-msg-listing>");
    peer.write(0xa0, &field(0x49, xml.as_bytes()))
        .await
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn callbacks_progress_during_get_and_reordered_duplicates_coalesce() {
    let (map, mut mas) = link();
    let (mns, mut callback_peer) = link();
    let (tx, mut rx) = mpsc::channel(8);
    let listener = mns::serve(mns, Limits::default(), 1, move |e| tx.try_send(e).unwrap());
    let phone = async {
        inbox(&mut mas).await;
        callback(&mut callback_peer).await;
        event(&mut callback_peer, 0, "NewMessage", 2).await;
        request(&mut mas, 2).await;
        // Deliberately withhold the GET reply until all reports have been acknowledged.
        for (instance, kind, id) in [
            (0, "MessageShift", 1),
            (0, "NewMessage", 1),
            (0, "NewMessage", 2),
            (1, "NewMessage", 3),
            (0, "SendingSuccess", 4),
        ] {
            event(&mut callback_peer, instance, kind, id).await;
        }
        respond(&mut mas, 2).await;
        request(&mut mas, 1).await;
        respond(&mut mas, 1).await;
        register(&mut mas, false).await;
        callback_peer.write(0x81, &ID).await.unwrap();
        read(&mut callback_peer, 0xa0).await;
    };
    let desktop = async {
        let mut client = subscribe(map).await;
        let mut batch = Batch::new(1, 0, 2);
        batch.notify(rx.recv().await.unwrap());
        check(&mut batch, &mut client, 2).await;
        for _ in 0..5 {
            batch.notify(rx.recv().await.unwrap());
        }
        check(&mut batch, &mut client, 1).await;
        assert!(batch.retrieve_next(&mut client).await.unwrap().is_none());
        assert!(!batch.needs_rescan());
        client.notifications(false).await.unwrap();
    };
    timeout(Duration::from_secs(5), async {
        let (result, (), ()) = tokio::join!(listener, phone, desktop);
        result.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn link_drop_stale_callback_and_moving_capped_pages() {
    let (map, mut mas) = link();
    let (mns, mut old) = link();
    let (next, mut fresh) = link();
    let (new_mns, mut new_peer) = link();
    let (tx, mut rx) = mpsc::channel(2);
    let new_tx = tx.clone();
    let resumed = mns::serve(new_mns, Limits::default(), 8, move |e| {
        new_tx.try_send(e).unwrap()
    });
    let listener = mns::serve(mns, Limits::default(), 7, move |e| tx.try_send(e).unwrap());
    let phone = async move {
        inbox(&mut mas).await;
        callback(&mut old).await;
        event(&mut old, 0, "NewMessage", 3).await;
        request(&mut mas, 3).await;
        event(&mut old, 0, "NewMessage", 9).await;
        drop(mas);
        drop(old);
        inbox(&mut fresh).await;
        callback(&mut new_peer).await;
        event(&mut new_peer, 0, "NewMessage", 5).await;
        request(&mut fresh, 5).await;
        respond(&mut fresh, 5).await;
        new_peer.write(0x81, &ID).await.unwrap();
        read(&mut new_peer, 0xa0).await;
        // Only two rows returned for eight requested. An insertion shifts the next page.
        for (offset, ids) in [
            (0, &[3, 2][..]),
            (1, &[3, 2]),
            (0, &[4, 3]),
            (0, &[4, 3]),
            (1, &[3, 2]),
            (2, &[2, 1]),
            (3, &[1]),
            (0, &[4, 3]),
        ] {
            page(&mut fresh, offset, ids).await;
        }
        for id in [3, 2, 4, 1] {
            request(&mut fresh, id).await;
            respond(&mut fresh, id).await;
        }
        register(&mut fresh, false).await;
    };
    let desktop = async {
        let mut client = subscribe(map).await;
        let mut batch = Batch::new(7, 0, 4);
        batch.notify(rx.recv().await.unwrap());
        assert!(batch.retrieve_next(&mut client).await.is_err());
        let mut client = subscribe(next).await;
        let mut batch = Batch::new(8, 0, 5);
        batch.notify(rx.recv().await.unwrap());
        batch.notify(rx.recv().await.unwrap());
        check(&mut batch, &mut client, 5).await;
        let scan = batch.scan(&mut client, 8, 4).await.unwrap();
        assert!(scan.moved && scan.gap);
        for id in [3, 2, 4, 1] {
            check(&mut batch, &mut client, id).await;
        }
        assert!(!batch.needs_rescan());
        assert!(batch.retrieve_next(&mut client).await.unwrap().is_none());
        client.notifications(false).await.unwrap();
    };
    timeout(Duration::from_secs(5), async {
        let (result, connected, (), ()) = tokio::join!(listener, resumed, phone, desktop);
        connected.unwrap();
        assert!(matches!(
            result,
            Err(tuxt_map::Error::Obex(tuxt_obex::Error::TruncatedPacket))
        ));
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn short_pages_reach_empty_and_stuck_pages_stop() {
    let (map, mut mas) = link();
    let phone = async {
        inbox(&mut mas).await;
        for (offset, ids) in [
            (0, &[2, 1][..]),
            (1, &[1]),
            (2, &[]),
            (0, &[2, 1]),
            (0, &[2, 1]),
            (1, &[2, 1]),
            (0, &[2, 1]),
        ] {
            page(&mut mas, offset, ids).await;
        }
        register(&mut mas, false).await;
    };
    let desktop = async {
        let mut client = subscribe(map).await;
        let mut batch = Batch::new(1, 0, 2);
        let stable = batch.scan(&mut client, 8, 6).await.unwrap();
        assert!(!stable.moved && !stable.gap);
        let stuck = batch.scan(&mut client, 8, 6).await.unwrap();
        assert!(!stuck.moved && stuck.gap);
        client.notifications(false).await.unwrap();
    };
    timeout(Duration::from_secs(5), async {
        tokio::join!(phone, desktop);
    })
    .await
    .unwrap();
}

mod submission;

#[tokio::test(start_paused = true)]
async fn identity_across_events_overlapping_listings_and_reconnect() {
    use tuxt_simulator::{Change, Index, Scope};
    let mut index = Index::default();
    let source = Scope {
        provider: 1,
        account: 1,
        device: 1,
        store: 1,
        instance: 0,
    };
    let mut original = None;
    for pass in 0..2 {
        let active = index.connect(source);
        let (map, mut mas) = link();
        let (mns, mut notifications) = link();
        let (tx, mut rx) = mpsc::channel(2);
        let listener = mns::serve(mns, Limits::default(), active.generation(), move |e| {
            tx.try_send(e).unwrap()
        });
        let server = async {
            inbox(&mut mas).await;
            callback(&mut notifications).await;
            for _ in 0..2 {
                event(&mut notifications, 0, "NewMessage", 10).await;
            }
            request(&mut mas, 10).await;
            respond(&mut mas, 10).await;
            // A new batch re-fetches the original. Both handles carry the
            // same complete bMessage, including identical body bytes.
            page(&mut mas, 0, &[11, 10]).await;
            page(&mut mas, 1, &[10]).await;
            page(&mut mas, 2, &[]).await;
            page(&mut mas, 0, &[11, 10]).await;
            for id in [11, 10] {
                request(&mut mas, id).await;
                respond(&mut mas, 10).await;
            }
            register(&mut mas, false).await;
            notifications.write(0x81, &ID).await.unwrap();
            read(&mut notifications, 0xa0).await;
        };
        let desktop = async {
            let mut client = subscribe(map).await;
            let mut events = active.batch(2);
            for _ in 0..2 {
                events.notify(rx.recv().await.unwrap());
            }
            let result = events.retrieve_next(&mut client).await.unwrap().unwrap();
            let event_handle = result.handle.clone();
            let change = index.apply(active, result);
            if pass == 0 {
                let Some(Change::Inserted(id)) = change else {
                    panic!("expected first insertion")
                };
                original = Some(id);
                assert_eq!(index.records().len(), 1);
            } else {
                assert!(change.is_none());
            }
            assert!(events.retrieve_next(&mut client).await.unwrap().is_none());
            let mut listings = active.batch(2);
            assert!(!listings.scan(&mut client, 8, 3).await.unwrap().gap);
            let mut changes = 0;
            while let Some(result) = listings.retrieve_next(&mut client).await.unwrap() {
                match index.apply(active, result) {
                    Some(Change::Inserted(_)) => changes += 1,
                    None => (),
                    _ => panic!("unexpected identity change"),
                }
            }
            assert_eq!(changes, if pass == 0 { 1 } else { 0 });
            assert!(index.lookup(source, &event_handle) == original);
            assert_eq!(index.records().len(), 2);
            assert!(index.records()[0].text == index.records()[1].text);
            client.notifications(false).await.unwrap();
        };
        timeout(Duration::from_secs(5), async {
            let (result, (), ()) = tokio::join!(listener, server, desktop);
            result.unwrap();
        })
        .await
        .unwrap();
        index.disconnect(active);
    }
}

#[tokio::test(start_paused = true)]
async fn individual_texting_survives_denied_contacts_and_absent_ancs() {
    use tuxt_ancs::Capability;
    use tuxt_map::{Attempt, Submission, bmessage};
    use tuxt_pbap::{Budget, Error, pull};

    let (incoming, mut inbox_peer) = link();
    let (outgoing, mut outbox_peer) = link();
    let (callback_io, mut notification_peer) = link();
    let (contacts, mut book_peer) = link();
    let (tx, mut rx) = mpsc::channel(1);
    let listener = mns::serve(callback_io, Limits::default(), 1, move |e| {
        tx.try_send(e).unwrap()
    });
    let phone = async {
        inbox(&mut inbox_peer).await;
        callback(&mut notification_peer).await;
        open_folder(&mut outbox_peer, "outbox").await;
        let hello = read(&mut book_peer, 0x80).await;
        assert!(
            hello[4..]
                == field(
                    0x46,
                    &0x796135f0_f0c5_11d8_0966_0800200c9a66_u128.to_be_bytes()
                )
        );
        book_peer.write(0xc3, &[]).await.unwrap();
        assert!(book_peer.read().await.is_err());

        let sent = read(&mut outbox_peer, 0x82).await;
        let body = headers(&sent)
            .map(Result::unwrap)
            .find(|h| h.id == 0x49)
            .unwrap();
        let decoded = bmessage::decode(body.value).unwrap();
        assert!(decoded.recipients.len() == 1 && decoded.recipients[0].phones == ["+12025550123"]);
        outbox_peer.write(0xa0, &name("A")).await.unwrap();

        event(&mut notification_peer, 0, "NewMessage", 11).await;
        request(&mut inbox_peer, 11).await;
        respond(&mut inbox_peer, 11).await;
        register(&mut inbox_peer, false).await;
        notification_peer.write(0x81, &ID).await.unwrap();
        read(&mut notification_peer, 0xa0).await;
    };
    let desktop = async {
        let mut inbox = subscribe(incoming).await;
        let mut outbox = Client::connect(outgoing, Limits::default(), Mailbox::Outbox)
            .await
            .unwrap();
        assert!(Capability::Absent.session().is_none());
        let result = pull(contacts, Limits::default(), Budget::default()).await;
        assert!(matches!(result, Err(Error::Denied)));

        let mut attempt = Attempt::new("+12025550123", "synthetic").unwrap();
        assert!(matches!(
            attempt.submit(&mut outbox).await.unwrap(),
            Submission::Accepted(_)
        ));
        let mut batch = Batch::new(1, 0, 1);
        batch.notify(rx.recv().await.unwrap());
        check(&mut batch, &mut inbox, 11).await;
        inbox.notifications(false).await.unwrap();
    };
    timeout(Duration::from_secs(5), async {
        let (result, (), ()) = tokio::join!(listener, phone, desktop);
        result.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn changed_middle_boundary_with_stable_head_cannot_hide_a_gap() {
    let (map, mut mas) = link();
    let phone = async {
        inbox(&mut mas).await;
        for _ in 0..2 {
            for (offset, ids) in [
                (0, &[5, 4][..]),
                (1, &[4, 3]),
                (2, &[2, 1]),
                (3, &[1]),
                (4, &[]),
                (0, &[5, 4]),
            ] {
                page(&mut mas, offset, ids).await;
            }
        }
        register(&mut mas, false).await;
    };
    let desktop = async {
        let mut client = subscribe(map).await;
        let mut batch = Batch::new(1, 0, 8);
        let scan = batch.scan(&mut client, 8, 5).await.unwrap();
        assert!(scan.moved && scan.gap);
        client.notifications(false).await.unwrap();
    };
    timeout(Duration::from_secs(5), async {
        tokio::join!(phone, desktop);
    })
    .await
    .unwrap();
}
