// SPDX-License-Identifier: MPL-2.0

use std::time::Duration;
use tokio::io::{DuplexStream, duplex};
use tuxt_obex::{
    Codec, Error,
    session::{Folder, Limits, Session},
};

type Peer = Codec<DuplexStream>;
type Client = Session<DuplexStream>;
const ID: [u8; 5] = [0xcb, 1, 2, 3, 4];
const HELLO: [u8; 4] = [0x10, 0, 0, 255];

fn limits() -> Limits {
    Limits {
        receive_packet: 512,
        operation_timeout: Duration::from_secs(5),
        ..Limits::default()
    }
}

async fn expect(peer: &mut Peer, code: u8, bytes: &[u8]) {
    let packet = peer.read().await.unwrap();
    assert_eq!(packet.code, code);
    assert_eq!(packet.payload, bytes);
}

async fn connected(config: Limits) -> (Client, Peer) {
    let (stream, other) = duplex(1024);
    let mut peer = Codec::new(other, 255, 512).unwrap();
    peer.write(0xa0, &[HELLO.as_slice(), &ID].concat())
        .await
        .unwrap();
    let client = Session::connect(stream, Some(&[7, 8]), config)
        .await
        .unwrap();
    expect(&mut peer, 0x80, &[0x10, 0, 2, 0, 0x46, 0, 5, 7, 8]).await;
    assert_eq!(client.send_limit(), 255);
    (client, peer)
}

#[tokio::test]
async fn navigate_collect_and_disconnect() {
    let (mut client, mut peer) = connected(limits()).await;
    for (folder, flags, name) in [
        (Folder::Root, 2, &[1, 0, 3][..]),
        (
            Folder::Child("🌱"),
            2,
            &[1, 0, 9, 0xd8, 0x3c, 0xdf, 0x31, 0, 0],
        ),
        (Folder::Parent, 3, &[]),
    ] {
        peer.write(0xa0, &[]).await.unwrap();
        client.set_path(folder).await.unwrap();
        expect(&mut peer, 0x85, &[&[flags, 0][..], &ID, name].concat()).await;
    }
    peer.write(0x90, &[0x80, 7, 0x48, 0, 4, 1]).await.unwrap();
    peer.write(0xa0, &[0x49, 0, 5, 2, 3, 0x4c, 0, 4, 9])
        .await
        .unwrap();
    let fields = [0x42, 0, 5, 88, 0];
    let object = client.get(&fields).await.unwrap();
    assert_eq!(object.body, [1, 2, 3]);
    assert_eq!(object.metadata, [0x80, 7, 0x4c, 0, 4, 9]);
    expect(&mut peer, 0x83, &[ID, fields].concat()).await;
    expect(&mut peer, 0x83, &ID).await;
    peer.write(0xa0, &[]).await.unwrap();
    client.disconnect().await.unwrap();
    expect(&mut peer, 0x81, &ID).await;
    assert!(matches!(peer.read().await, Err(Error::TruncatedPacket)));
}

#[tokio::test]
async fn no_id_and_terminal_refusal_keep_framing() {
    let (stream, other) = duplex(64);
    let mut peer = Codec::new(other, 255, 255).unwrap();
    peer.write(0xa0, &HELLO).await.unwrap();
    let mut client = Session::connect(stream, None, limits()).await.unwrap();
    expect(&mut peer, 0x80, &[0x10, 0, 2, 0]).await;
    peer.write(0xc3, &[]).await.unwrap();
    assert_eq!(client.get(&[]).await.err(), Some(Error::Refused(0xc3)));
    expect(&mut peer, 0x83, &[]).await;
    peer.write(0xc0, &[]).await.unwrap();
    assert_eq!(client.disconnect().await, Err(Error::Refused(0xc0)));
    expect(&mut peer, 0x81, &[]).await;
}

#[tokio::test]
async fn connect_rejects_bad_negotiation() {
    for (code, reply, error) in [
        (0xc3, vec![], Error::Refused(0xc3)),
        (0x90, vec![], Error::InvalidResponse),
        (0xa0, vec![16, 0, 1], Error::InvalidResponse),
        (0xa0, vec![16, 0, 0, 254], Error::InvalidResponse),
        (
            0xa0,
            [HELLO.as_slice(), &ID, &ID].concat(),
            Error::InvalidResponse,
        ),
        (
            0xa0,
            [HELLO.as_slice(), &[0xcb]].concat(),
            Error::TruncatedHeader,
        ),
    ] {
        let (stream, other) = duplex(64);
        let mut peer = Codec::new(other, 255, 255).unwrap();
        peer.write(code, &reply).await.unwrap();
        assert_eq!(
            Session::connect(stream, None, limits()).await.err(),
            Some(error)
        );
    }
}

#[tokio::test]
async fn preflight_rejections_emit_nothing_then_exact_fit_succeeds() {
    let (mut client, mut peer) = connected(limits()).await;
    assert_eq!(client.get(&[0; 248]).await.err(), Some(Error::SendLimit));
    assert_eq!(client.get(&ID).await.err(), Some(Error::ConflictingHeader));
    assert_eq!(client.get(&[1]).await.err(), Some(Error::TruncatedHeader));
    assert_eq!(
        client.set_path(Folder::Child("a/b")).await,
        Err(Error::InvalidFolder)
    );
    assert_eq!(
        client.set_path(Folder::Child(&"a".repeat(121))).await,
        Err(Error::SendLimit)
    );
    let mut fields = [0; 247];
    fields[..3].copy_from_slice(&[0x42, 0, 247]);
    peer.write(0xa0, &[]).await.unwrap();
    client.get(&fields).await.unwrap();
    expect(&mut peer, 0x83, &[ID.as_slice(), &fields].concat()).await;
}

#[tokio::test]
async fn aggregate_limit_includes_metadata_and_continuations() {
    for budget in [7, 8] {
        let (mut client, mut peer) = connected(Limits {
            response_bytes: budget,
            continuations: 1,
            ..limits()
        })
        .await;
        peer.write(0x90, &[0x4c, 0, 4, 1]).await.unwrap();
        peer.write(0xa0, &[0x49, 0, 4, 2]).await.unwrap();
        let result = client.get(&[]).await;
        if budget == 8 {
            assert_eq!(result.unwrap().body, [2]);
        } else {
            assert_eq!(result.err(), Some(Error::ResponseLimit));
            assert_eq!(client.get(&[]).await.err(), Some(Error::Closed));
        }
    }
}

#[tokio::test]
async fn endless_continues_stop_without_an_extra_request() {
    let (mut client, mut peer) = connected(Limits {
        continuations: 1,
        ..limits()
    })
    .await;
    for _ in 0..2 {
        peer.write(0x90, &[]).await.unwrap();
    }
    assert_eq!(client.get(&[]).await.err(), Some(Error::ContinuationLimit));
    for _ in 0..2 {
        expect(&mut peer, 0x83, &ID).await;
    }
    assert!(matches!(peer.read().await, Err(Error::TruncatedPacket)));
}

#[tokio::test]
async fn malformed_tail_discards_session() {
    let (mut client, mut peer) = connected(limits()).await;
    peer.write(0xa0, &[0x49, 0, 3, 0x80]).await.unwrap();
    assert_eq!(client.get(&[]).await.err(), Some(Error::TruncatedHeader));
    assert_eq!(client.disconnect().await, Err(Error::Closed));
}

#[tokio::test(start_paused = true)]
async fn one_deadline_spans_all_rounds() {
    let (mut client, mut peer) = connected(limits()).await;
    let start = tokio::time::Instant::now();
    let server = async {
        expect(&mut peer, 0x83, &ID).await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        peer.write(0x90, &[]).await.unwrap();
        expect(&mut peer, 0x83, &ID).await;
        assert!(matches!(peer.read().await, Err(Error::TruncatedPacket)));
    };
    let (result, ()) = tokio::join!(client.get(&[]), server);
    assert_eq!(result.err(), Some(Error::Timeout));
    assert_eq!(start.elapsed(), limits().operation_timeout);
    assert_eq!(client.get(&[]).await.err(), Some(Error::Closed));
}

#[tokio::test]
async fn cancelling_after_continuation_closes_both_ends() {
    let (mut client, mut peer) = connected(limits()).await;
    tokio::select! {
        _ = client.get(&[]) => panic!("expected pending response"),
        _ = async {
            expect(&mut peer,0x83,&ID).await;
            peer.write(0x90,&[]).await.unwrap();
            expect(&mut peer,0x83,&ID).await;
        } => {}
    }
    assert_eq!(client.set_path(Folder::Root).await, Err(Error::Closed));
    assert!(matches!(peer.read().await, Err(Error::TruncatedPacket)));
}

#[tokio::test]
async fn body_requires_a_final_end_marker() {
    for code in [0x90, 0xa0] {
        let (mut client, mut peer) = connected(limits()).await;
        peer.write(code, &[0x48, 0, 4, 1]).await.unwrap();
        if code == 0x90 {
            peer.write(0xa0, &[]).await.unwrap();
        }
        assert_eq!(client.get(&[]).await.err(), Some(Error::InvalidResponse));
        assert_eq!(client.get(&[]).await.err(), Some(Error::Closed));
    }
}

#[tokio::test(start_paused = true)]
async fn connect_deadline_covers_blocked_write_and_missing_reply() {
    for size in [1, 64] {
        let (stream, _peer) = duplex(size);
        assert_eq!(
            Session::connect(stream, None, limits()).await.err(),
            Some(Error::Timeout)
        );
    }
}

#[tokio::test]
async fn advertised_receive_cap_applies_after_connect() {
    let (stream, other) = duplex(1024);
    let mut peer = Codec::new(other, 255, 513).unwrap();
    peer.write(0xa0, &HELLO).await.unwrap();
    let mut client = Session::connect(stream, None, limits()).await.unwrap();
    peer.write(0xa0, &[0; 510]).await.unwrap();
    assert_eq!(client.get(&[]).await.err(), Some(Error::ReceiveLimit));
    assert_eq!(client.disconnect().await, Err(Error::Closed));
}

#[tokio::test]
async fn connect_validates_returned_who_when_present() {
    let who = [0x4a, 0, 5, 7, 8];
    for (fields, valid) in [
        (who.to_vec(), true),
        ([who, who].concat(), false),
        (vec![0x4a, 0, 4, 9], false),
    ] {
        let (stream, other) = duplex(64);
        let mut peer = Codec::new(other, 255, 255).unwrap();
        peer.write(0xa0, &[HELLO.as_slice(), &fields].concat())
            .await
            .unwrap();
        let result = Session::connect(stream, Some(&[7, 8]), limits()).await;
        if valid {
            assert!(result.is_ok());
        } else {
            assert!(matches!(result, Err(Error::InvalidResponse)));
        }
    }
}

#[tokio::test]
async fn malformed_refusal_discards_session() {
    for get in [true, false] {
        let (mut client, mut peer) = connected(limits()).await;
        peer.write(0xc3, &[0x48, 0]).await.unwrap();
        let error = if get {
            client.get(&[]).await.err()
        } else {
            client.set_path(Folder::Root).await.err()
        };
        assert_eq!(error, Some(Error::TruncatedHeader));
        assert_eq!(client.disconnect().await, Err(Error::Closed));
    }
}
