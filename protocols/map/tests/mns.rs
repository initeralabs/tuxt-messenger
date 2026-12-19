// SPDX-License-Identifier: MPL-2.0

use tokio::{
    io::{DuplexStream, duplex},
    time::{Duration, sleep},
};
use tuxt_map::{
    Error,
    inbox::Batch,
    mns::{Kind, serve},
};
use tuxt_obex::{Codec, Error as Obex, session::Limits};

const TARGET: [u8; 16] = 0xbb582b41_420c_11db_b0de_0800200c9a66_u128.to_be_bytes();
const ID: [u8; 5] = [0xcb, 0, 0, 0, 1];
const XML:&[u8]=b"<MAP-event-report version='1.0'><event type='NewMessage' handle='A' folder='telecom/msg/inbox'/></MAP-event-report>";

fn field(id: u8, bytes: &[u8]) -> Vec<u8> {
    let mut value = vec![id];
    value.extend(u16::try_from(bytes.len() + 3).unwrap().to_be_bytes());
    value.extend(bytes);
    value
}
fn begin() -> Vec<u8> {
    [
        ID.to_vec(),
        field(0x42, b"x-bt/MAP-event-report\0"),
        field(0x4c, &[15, 1, 7]),
    ]
    .concat()
}
fn report(xml: &[u8]) -> Vec<u8> {
    [begin(), field(0x49, xml)].concat()
}

fn pair() -> (DuplexStream, Codec<DuplexStream>) {
    let (server, peer) = duplex(1024);
    (server, Codec::new(peer, 1024, 1024).unwrap())
}
async fn connect(peer: &mut Codec<DuplexStream>) {
    peer.write(0x80, &[vec![16, 0, 4, 0], field(0x46, &TARGET)].concat())
        .await
        .unwrap();
    let reply = peer.read().await.unwrap();
    assert_eq!(reply.code, 0xa0);
    assert!(reply.payload[4..] == [ID.to_vec(), field(0x4a, &TARGET)].concat());
}

#[tokio::test]
async fn wrong_target_refused_before_dispatch() {
    let (server, mut peer) = pair();
    let phone = async {
        peer.write(0x80, &[vec![16, 0, 4, 0], field(0x46, &[0; 16])].concat())
            .await
            .unwrap();
        assert_eq!(peer.read().await.unwrap().code, 0xc0);
    };
    let (result, ()) = tokio::join!(serve(server, Limits::default(), 1, |_| panic!()), phone);
    assert_eq!(result, Err(Error::InvalidEvent));
}

#[tokio::test]
async fn invalid_reports_never_dispatch() {
    let mut wrong = report(XML);
    wrong[4] = 2;
    for fields in [
        wrong,report(b"<MAP-event-report/>"),
        report(b"<MAP-event-report><event type='NewMessage'/></MAP-event-report>"),
        report(b"<MAP-event-report><event type='NewMessage' handle='Z'/></MAP-event-report>"),
        report(b"<MAP-event-report><event type='MemoryFull'/><event type='MemoryAvailable'/></MAP-event-report>"),
        report(b"<MAP-event-report><event type='MemoryFull'/>"),
        [begin(),field(0x48,XML)].concat(),
        [begin(),field(0x49,XML),field(0x49,&[])].concat(),
        [begin(),field(0x4c,&[15,1,2]),field(0x49,XML)].concat(),
        [begin(),field(0x4c,&[15,2,2]),field(0x49,XML)].concat(),
        [ID.to_vec(),field(0x49,XML)].concat(),
    ] {
        let (server,mut peer)=pair();
        let phone=async {
            connect(&mut peer).await;
            peer.write(0x82,&fields).await.unwrap();
            assert_eq!(peer.read().await.unwrap().code,0xc0);
        };
        let (result,())=tokio::join!(serve(server,Limits::default(),1,|_|panic!()),phone);
        assert!(matches!(result,Err(Error::InvalidEvent|Error::InvalidHandle)));
    }
}

#[tokio::test]
async fn aggregate_bytes_and_continuations_are_bounded() {
    for (op, expected) in [(2, Obex::ContinuationLimit), (0x82, Obex::ResponseLimit)] {
        let (server, mut peer) = pair();
        let limits = Limits {
            continuations: 1,
            response_bytes: begin().len() + 3,
            ..Limits::default()
        };
        let phone = async {
            connect(&mut peer).await;
            peer.write(2, &begin()).await.unwrap();
            assert_eq!(peer.read().await.unwrap().code, 0x90);
            peer.write(op, if op == 2 { &[] } else { &[0x49, 0, 4, 1] })
                .await
                .unwrap();
            assert_eq!(peer.read().await.unwrap().code, 0xcd);
        };
        let (result, ()) = tokio::join!(serve(server, limits, 1, |_| panic!()), phone);
        assert_eq!(result, Err(Error::Obex(expected)));
    }
}

#[tokio::test(start_paused = true)]
async fn idle_is_allowed_but_an_unfinished_report_times_out() {
    let (server, mut peer) = pair();
    let phone = async {
        connect(&mut peer).await;
        sleep(Duration::from_secs(120)).await;
        peer.write(2, &begin()).await.unwrap();
        assert_eq!(peer.read().await.unwrap().code, 0x90);
        assert!(peer.read().await.is_err());
    };
    let (result, ()) = tokio::join!(serve(server, Limits::default(), 1, |_| panic!()), phone);
    assert_eq!(result, Err(Error::Obex(Obex::Timeout)));
}

#[tokio::test]
async fn reports_reset_and_batch_overflow_requests_rescan() {
    let (server, mut peer) = pair();
    let phone = async {
        connect(&mut peer).await;
        for id in ["A", "000a", "B", "C"] {
            let xml = std::str::from_utf8(XML)
                .unwrap()
                .replace("'A'", &format!("'{id}'"));
            peer.write(0x82, &report(xml.as_bytes())).await.unwrap();
            assert_eq!(peer.read().await.unwrap().code, 0xa0);
        }
        peer.write(0x81, &ID).await.unwrap();
        assert_eq!(peer.read().await.unwrap().code, 0xa0);
    };
    let mut batch = Batch::new(5, 7, 1);
    let mut count = 0;
    let listener = serve(server, Limits::default(), 5, |e| {
        assert_eq!(e.kind, Kind::NewMessage);
        assert!(e.folder.as_deref() == Some("telecom/msg/inbox"));
        batch.notify(e);
        count += 1;
        assert_eq!(batch.needs_rescan(), count > 2);
    });
    let (result, ()) = tokio::join!(listener, phone);
    result.unwrap();
    assert_eq!(count, 4);
}

#[tokio::test]
async fn declared_event_length_must_match_across_fragments() {
    for valid in [true, false] {
        let (server, mut peer) = pair();
        let mut calls = 0;
        let phone = async {
            connect(&mut peer).await;
            let mut start = begin();
            start.push(0xc3);
            start.extend((XML.len() as u32 + u32::from(!valid)).to_be_bytes());
            start.extend(field(0x48, &XML[..8]));
            peer.write(2, &start).await.unwrap();
            assert_eq!(peer.read().await.unwrap().code, 0x90);
            peer.write(0x82, &field(0x49, &XML[8..])).await.unwrap();
            assert_eq!(
                peer.read().await.unwrap().code,
                if valid { 0xa0 } else { 0xc0 }
            );
            if valid {
                peer.write(0x81, &ID).await.unwrap();
                assert_eq!(peer.read().await.unwrap().code, 0xa0);
            }
        };
        let (result, ()) = tokio::join!(serve(server, Limits::default(), 1, |_| calls += 1), phone);
        assert_eq!(result.is_ok(), valid);
        assert_eq!(calls, usize::from(valid));
    }
}
