// SPDX-License-Identifier: MPL-2.0

use tokio::io::{DuplexStream, duplex};
use tuxt_map::{Attempt, Client, Error, Mailbox, Submission, bmessage};
use tuxt_obex::{Codec, headers, session::Limits};

type Peer = Codec<DuplexStream>;
const ID: [u8; 5] = [0xcb, 0, 0, 0, 1];
const EMAIL: &str = "fixture@example.invalid";

fn field(id: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![id];
    out.extend(((data.len() + 3) as u16).to_be_bytes());
    out.extend(data);
    out
}
fn name(s: &str) -> Vec<u8> {
    field(
        1,
        &s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>(),
    )
}

async fn connect(mailbox: Mailbox) -> (Client<DuplexStream>, Peer) {
    let folder = match mailbox {
        Mailbox::Inbox => "inbox",
        Mailbox::Sent => "sent",
        Mailbox::Outbox => "outbox",
    };
    let (stream, other) = duplex(2048);
    let mut peer = Codec::new(other, 512, 2048).unwrap();
    peer.write(0xa0, &[&[16, 0, 2, 0][..], &ID].concat())
        .await
        .unwrap();
    for _ in 0..3 {
        peer.write(0xa0, &[]).await.unwrap();
    }
    let client = Client::connect(stream, Limits::default(), mailbox)
        .await
        .unwrap();
    let packet = peer.read().await.unwrap();
    assert_eq!(packet.code, 0x80);
    assert_eq!(
        &packet.payload[4..],
        field(
            0x46,
            &0xbb582b40_420c_11db_b0de_0800200c9a66_u128.to_be_bytes()
        )
    );
    for part in ["telecom", "msg", folder] {
        let packet = peer.read().await.unwrap();
        assert_eq!(packet.code, 0x85);
        assert_eq!(packet.payload, [&[2, 0][..], &ID, &name(part)].concat());
    }
    (client, peer)
}

#[tokio::test]
async fn paged_listing_and_utf8_retrieval() {
    let (mut client, mut peer) = connect(Mailbox::Inbox).await;
    assert!(matches!(
        client.push(EMAIL, "x").await,
        Err(Error::WrongFolder)
    ));
    peer.write(0x90, &field(0x48, b"<MAP-msg-listing>"))
        .await
        .unwrap();
    peer.write(
        0xa0,
        &field(0x49, br#"<msg handle="0A"/></MAP-msg-listing>"#),
    )
    .await
    .unwrap();
    let rows = client.list(257, 10).await.unwrap();
    let packet = peer.read().await.unwrap();
    assert_eq!(packet.code, 0x83);
    assert_eq!(
        packet.payload,
        [
            ID.to_vec(),
            field(0x42, b"x-bt/MAP-msg-listing\0"),
            field(1, &[]),
            field(0x4c, &[1, 2, 0, 10, 2, 2, 1, 1, 16, 4, 0, 0, 0, 31])
        ]
        .concat()
    );
    assert_eq!(peer.read().await.unwrap().payload, ID);
    peer.write(0xa0, &field(0x49, &bmessage::encode(EMAIL, "α").unwrap()))
        .await
        .unwrap();
    let message = client.retrieve(&rows[0].handle).await.unwrap();
    assert_eq!(message.text, "α");
    let packet = peer.read().await.unwrap();
    assert_eq!(packet.code, 0x83);
    assert_eq!(
        packet.payload,
        [
            ID.to_vec(),
            field(0x42, b"x-bt/message\0"),
            name("0A"),
            field(0x4c, &[20, 1, 1])
        ]
        .concat()
    );
}

#[tokio::test]
async fn supplemental_listing_requests_addresses_and_classifies_only_matching_rows() {
    let (mut client, mut peer) = connect(Mailbox::Inbox).await;
    let xml = br#"<MAP-msg-listing><msg handle="1" recipient_addressing="a; "/><msg handle="2" recipient_addressing="a&#59;b"/><msg handle="3" sender_addressing="a,b"/></MAP-msg-listing>"#;
    peer.write(0xa0, &field(0x49, xml)).await.unwrap();
    let rows = client.list_participants(3).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert!(
        !rows[0].multiple_addresses && rows[1].multiple_addresses && rows[2].multiple_addresses
    );
    let packet = peer.read().await.unwrap();
    assert_eq!(packet.code, 0x83);
    assert!(packet.payload.ends_with(&field(
        0x4c,
        &[1, 2, 0, 3, 2, 2, 0, 0, 16, 4, 0, 0, 0, 0x28]
    )));
}

async fn expect_put(peer: &mut Peer) {
    let packet = peer.read().await.unwrap();
    assert_eq!(packet.code, 0x82);
    let fields = headers(&packet.payload)
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        fields.iter().map(|h| h.id).collect::<Vec<_>>(),
        [0xcb, 0x42, 1, 0x4c, 0xc3, 0x49]
    );
    assert_eq!(fields[1].value, b"x-bt/message\0");
    assert!(fields[2].value.is_empty());
    assert_eq!(fields[3].value, [20, 1, 1]);
    assert_eq!(
        fields[4].value,
        (fields[5].value.len() as u32).to_be_bytes()
    );
    assert_eq!(
        bmessage::decode(fields[5].value).unwrap().recipients[0].emails,
        [EMAIL]
    );
}

#[tokio::test]
async fn rejected_preflight_emits_zero_then_one_put_accepted() {
    let (mut client, mut peer) = connect(Mailbox::Outbox).await;
    assert!(matches!(
        client.push(EMAIL, &"x".repeat(512)).await,
        Err(Error::TooLarge)
    ));
    assert!(matches!(
        client.push("invalid", "x").await,
        Err(Error::InvalidAddress)
    ));
    peer.write(0xa0, &name("0B")).await.unwrap();
    assert!(
        matches!(client.push(EMAIL,"x").await.unwrap(),Submission::Accepted(h) if h.as_str()=="0B")
    );
    drop(client);
    expect_put(&mut peer).await;
    assert!(peer.read().await.is_err());
}

#[tokio::test]
async fn rejection_and_ambiguous_acknowledgements() {
    for (code, reply) in [
        (0xc3, vec![]),
        (0xa0, vec![]),
        (0xa0, name("z")),
        (0xa0, [name("1"), name("2")].concat()),
        (0xa0, vec![1, 0]),
    ] {
        let (mut client, mut peer) = connect(Mailbox::Outbox).await;
        peer.write(code, &reply).await.unwrap();
        let result = client.push(EMAIL, "x").await.unwrap();
        if code == 0xc3 {
            assert!(matches!(result, Submission::Rejected(0xc3)));
        } else {
            assert!(matches!(result, Submission::Unknown));
        }
        drop(client);
        expect_put(&mut peer).await;
        assert!(peer.read().await.is_err());
    }
}

#[tokio::test]
async fn lost_acknowledgement_is_unknown() {
    let (mut client, mut peer) = connect(Mailbox::Outbox).await;
    let (result, ()) = tokio::join!(client.push(EMAIL, "x"), async {
        expect_put(&mut peer).await;
        drop(peer);
    });
    assert!(matches!(result.unwrap(), Submission::Unknown));
}

#[tokio::test]
async fn full_packet_limit_counts_connection_id_and_headers() {
    let (mut client, mut peer) = connect(Mailbox::Outbox).await;
    // Prefix, ID, Type, Name, application parameters, Length and End-of-Body prefix.
    let overhead = 3 + 5 + 16 + 3 + 6 + 5 + 3;
    let text = (1..512)
        .map(|n| "x".repeat(n))
        .find(|s| bmessage::encode(EMAIL, s).unwrap().len() + overhead == 512)
        .unwrap();
    assert!(matches!(
        client.push(EMAIL, &format!("{text}x")).await,
        Err(Error::TooLarge)
    ));
    peer.write(0xa0, &name("A")).await.unwrap();
    assert!(matches!(
        client.push(EMAIL, &text).await.unwrap(),
        Submission::Accepted(_)
    ));
    drop(client);
    let packet = peer.read().await.unwrap();
    assert_eq!(packet.code, 0x82);
    assert_eq!(packet.payload.len() + 3, 512);
    assert!(peer.read().await.is_err());
}

#[tokio::test]
async fn cancelled_after_put_retains_unknown_on_another_connection() {
    let (mut client, mut peer) = connect(Mailbox::Outbox).await;
    let mut attempt = Attempt::new(EMAIL, "x").unwrap();
    tokio::select! {
        _ = attempt.submit(&mut client) => panic!("peer withheld the acknowledgement"),
        _ = expect_put(&mut peer) => {}
    }
    assert!(matches!(attempt.outcome(), Some(Submission::Unknown)));
    assert!(peer.read().await.is_err());

    let (mut fresh, mut other) = connect(Mailbox::Outbox).await;
    assert!(matches!(
        attempt.submit(&mut fresh).await.unwrap(),
        Submission::Unknown
    ));
    drop(fresh);
    assert!(other.read().await.is_err());
}

#[tokio::test(start_paused = true)]
async fn timeout_after_put_is_not_a_preflight_failure() {
    let (mut client, mut peer) = connect(Mailbox::Outbox).await;
    let mut attempt = Attempt::new(EMAIL, "x").unwrap();
    let (result, ()) = tokio::join!(attempt.submit(&mut client), expect_put(&mut peer));
    assert!(matches!(result.unwrap(), Submission::Unknown));
    assert!(matches!(attempt.outcome(), Some(Submission::Unknown)));
    assert!(peer.read().await.is_err());
}

#[tokio::test]
async fn preflight_does_not_mark_an_attempt_unknown() {
    let (mut client, mut peer) = connect(Mailbox::Outbox).await;
    let mut attempt = Attempt::new(EMAIL, &"x".repeat(512)).unwrap();
    assert!(matches!(
        attempt.submit(&mut client).await,
        Err(Error::TooLarge)
    ));
    assert!(attempt.outcome().is_none());
    drop(client);
    assert!(peer.read().await.is_err());
}

#[tokio::test]
async fn switch_to_inbox_and_request_only_short_subjects() {
    let (client, mut peer) = connect(Mailbox::Outbox).await;
    peer.write(0xa0, &[]).await.unwrap();
    peer.write(0xa0, &[]).await.unwrap();
    let mut inbox = client.select(Mailbox::Inbox).await.unwrap();
    for expected in [
        [vec![3, 0], ID.to_vec()].concat(),
        [vec![2, 0], ID.to_vec(), name("inbox")].concat(),
    ] {
        let packet = peer.read().await.unwrap();
        assert_eq!(packet.code, 0x85);
        assert_eq!(packet.payload, expected);
    }
    assert!(matches!(
        inbox.push(EMAIL, "x").await,
        Err(Error::WrongFolder)
    ));
    peer.write(0xa0, &field(0x49, b"<MAP-msg-listing/>"))
        .await
        .unwrap();
    assert!(inbox.previews(10, 20).await.unwrap().is_empty());
    let packet = peer.read().await.unwrap();
    assert_eq!(packet.code, 0x83);
    assert!(packet.payload.ends_with(&field(
        0x4c,
        &[1, 2, 0, 10, 2, 2, 0, 0, 16, 4, 0, 0, 0, 1, 19, 1, 20]
    )));
}

#[tokio::test]
async fn refused_parent_move_stops_before_entering_outbox() {
    let (client, mut peer) = connect(Mailbox::Inbox).await;
    peer.write(0xc3, &[]).await.unwrap();
    assert!(matches!(
        client.select(Mailbox::Outbox).await,
        Err(Error::Navigation(1, tuxt_obex::Error::Refused(0xc3)))
    ));
    assert_eq!(peer.read().await.unwrap().code, 0x85);
    assert!(peer.read().await.is_err());
}

#[tokio::test]
async fn peer_timeouts_and_server_failures_are_not_definitive_rejections() {
    for status in [0xc8, 0xd0, 0xd4] {
        let (mut client, mut peer) = connect(Mailbox::Outbox).await;
        peer.write(status, &[]).await.unwrap();
        let mut attempt = Attempt::new(EMAIL, "x").unwrap();
        for _ in 0..2 {
            assert!(matches!(
                attempt.submit(&mut client).await.unwrap(),
                Submission::Unknown
            ));
        }
        drop(client);
        expect_put(&mut peer).await;
        assert!(peer.read().await.is_err());
    }
}

#[tokio::test]
async fn size_only_requests_zero_entries_and_requires_one_valid_size() {
    let (mut client, mut peer) = connect(Mailbox::Inbox).await;
    for size in [0u16, 257, u16::MAX] {
        let [hi, lo] = size.to_be_bytes();
        peer.write(0xa0, &field(0x4c, &[0x0d, 1, 0, 0x12, 2, hi, lo]))
            .await
            .unwrap();
        assert_eq!(client.listing_size().await, Ok(size));
        let packet = peer.read().await.unwrap();
        assert_eq!(packet.code, 0x83);
        assert_eq!(
            packet.payload,
            [
                ID.to_vec(),
                field(0x42, b"x-bt/MAP-msg-listing\0"),
                field(1, &[]),
                field(0x4c, &[1, 2, 0, 0])
            ]
            .concat()
        );
    }
    let valid = field(0x4c, &[0x12, 2, 0, 0]);
    for invalid in [
        vec![],
        field(0x4c, &[0x12, 1, 0]),
        field(0x4c, &[0x12, 2, 0]),
        [valid.clone(), valid.clone()].concat(),
        [valid, field(0x49, &[1])].concat(),
    ] {
        peer.write(0xa0, &invalid).await.unwrap();
        assert_eq!(client.listing_size().await, Err(Error::InvalidListing));
        assert_eq!(peer.read().await.unwrap().code, 0x83);
    }
}

#[tokio::test]
async fn diagnostic_listing_requests_only_datetime_and_at_most_one_entry() {
    let (mut client, mut peer) = connect(Mailbox::Inbox).await;
    let row = format!(r#"<msg handle="{:x}"/>"#, u64::MAX);
    for (rows, valid) in [
        (String::new(), true),
        (row.clone(), true),
        (row.repeat(2), false),
        ("<msg/>".into(), false),
    ] {
        let xml = format!("<MAP-msg-listing>{rows}</MAP-msg-listing>");
        peer.write(0xa0, &field(0x49, xml.as_bytes()))
            .await
            .unwrap();
        assert_eq!(client.check_listing().await.is_ok(), valid);
        let packet = peer.read().await.unwrap();
        assert_eq!(packet.code, 0x83);
        assert_eq!(
            packet.payload,
            [
                ID.to_vec(),
                field(0x42, b"x-bt/MAP-msg-listing\0"),
                field(1, &[]),
                field(0x4c, &[1, 2, 0, 1, 2, 2, 0, 0, 16, 4, 0, 0, 0, 2])
            ]
            .concat()
        );
    }
}

#[tokio::test]
async fn diagnostic_overlap_checks_offsets_handles_and_movement() {
    use tuxt_map::Overlap;
    let (mut client, mut peer) = connect(Mailbox::Inbox).await;
    let a = 10;
    let b = 11;
    for (first, overlap, last, expected) in [
        (vec![a, b], vec![b], vec![a, b], Overlap::Verified),
        (vec![], vec![], vec![], Overlap::ShortPage),
        (vec![a], vec![], vec![], Overlap::ShortPage),
        (vec![a, a], vec![], vec![], Overlap::Mismatch),
        (vec![a, b], vec![a], vec![a, b], Overlap::Mismatch),
        (vec![a, b], vec![], vec![a, b], Overlap::Mismatch),
        (vec![a, b], vec![b], vec![b, a], Overlap::MovingWindow),
    ] {
        let mut requests = vec![(0, 2, first)];
        if !last.is_empty() {
            requests.extend([(1, 1, overlap), (0, 2, last)]);
        }
        let server = async {
            for (offset, count, ids) in requests {
                let packet = peer.read().await.unwrap();
                assert_eq!(packet.code, 0x83);
                assert_eq!(
                    packet.payload,
                    [
                        ID.to_vec(),
                        field(0x42, b"x-bt/MAP-msg-listing\0"),
                        field(1, &[]),
                        field(0x4c, &[1, 2, 0, count, 2, 2, 0, offset, 16, 4, 0, 0, 0, 2])
                    ]
                    .concat()
                );
                let mut xml = String::from("<MAP-msg-listing>");
                for id in ids {
                    let value = if offset == 0 {
                        format!("{id:x}")
                    } else {
                        format!("{id:016X}")
                    };
                    xml.push_str(&format!(r#"<msg handle="{value}"/>"#));
                }
                xml.push_str("</MAP-msg-listing>");
                peer.write(0xa0, &field(0x49, xml.as_bytes()))
                    .await
                    .unwrap();
            }
        };
        let (actual, ()) = tokio::join!(client.check_overlap(), server);
        assert_eq!(actual, Ok(expected));
    }
}

#[tokio::test]
async fn overflow_keeps_group_evidence_for_already_scheduled_rows() {
    use tuxt_map::{Handle, inbox::Batch};
    let (mut client, mut peer) = connect(Mailbox::Inbox).await;
    let mut batch = Batch::new(1, 0, 2);
    let head = r#"<msg handle="1"/><msg handle="2"/>"#;
    // A moving page exceeds capacity, then repeats an earlier row with
    // new recipient evidence absent from the final leading-page check.
    let overlap =
        r#"<msg handle="2"/><msg handle="3"/><msg handle="01" recipient_addressing="a;b"/>"#;
    for page in [head, overlap, head] {
        let xml = format!("<MAP-msg-listing>{page}</MAP-msg-listing>");
        peer.write(0xa0, &field(0x49, xml.as_bytes()))
            .await
            .unwrap();
    }
    let scan = batch.scan(&mut client, 3, 4).await.unwrap();
    assert!(scan.gap && batch.needs_rescan());
    assert!(scan.multiple_addresses(&Handle::parse("1").unwrap()));
    assert!(!scan.multiple_addresses(&Handle::parse("2").unwrap()));
    let mut scheduled = batch.into_pending();
    assert!(scheduled.next().unwrap().numeric() == 1);
    assert!(scheduled.next().unwrap().numeric() == 2);
    assert!(scheduled.next().is_none());
}
