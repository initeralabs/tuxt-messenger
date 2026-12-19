// SPDX-License-Identifier: MPL-2.0

use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};
use tuxt_obex::{Codec, Error, headers};

#[test]
fn adjacent_headers_preserve_all_four_formats() {
    let bytes = [1, 0, 7, 0, 65, 0, 0, 0x48, 0, 3, 0x80, 7, 0xc0, 1, 2, 3, 4];
    let mut fields = headers(&bytes);
    for (id, value) in [
        (1, &[0, 65, 0, 0][..]),
        (0x48, &[]),
        (0x80, &[7]),
        (0xc0, &[1, 2, 3, 4]),
    ] {
        let field = fields.next().unwrap().unwrap();
        assert_eq!((field.id, field.value), (id, value));
    }
    assert!(fields.next().is_none());
}

#[test]
fn malformed_headers_stop_iteration() {
    for bytes in [
        &[1][..],
        &[1, 0],
        &[0x48, 0, 5, 1],
        &[0x80],
        &[0xc0, 1, 2, 3],
    ] {
        let mut fields = headers(bytes);
        assert!(matches!(fields.next(), Some(Err(Error::TruncatedHeader))));
        assert!(fields.next().is_none());
    }
    for n in 0..3 {
        assert!(matches!(
            headers(&[1, 0, n]).next(),
            Some(Err(Error::InvalidHeaderLength))
        ));
    }
}

#[tokio::test]
async fn fragmented_and_adjacent_packets() {
    for capacity in [1, 8] {
        let (stream, mut peer) = duplex(capacity);
        let mut codec = Codec::new(stream, 5, 3).unwrap();
        let (sent, ()) = tokio::join!(
            async { peer.write_all(&[0x90, 0, 5, 1, 2, 0xa0, 0, 3]).await },
            async {
                let first = codec.read().await.unwrap();
                assert_eq!((first.code, first.payload), (0x90, vec![1, 2]));
                let second = codec.read().await.unwrap();
                assert_eq!(second.code, 0xa0);
                assert!(second.payload.is_empty());
            }
        );
        sent.unwrap();
    }
}

#[tokio::test]
async fn prefix_rejected_before_body_read() {
    for length in [0, 1, 2, 6, u16::MAX] {
        let (stream, mut peer) = duplex(3);
        let mut codec = Codec::new(stream, 5, 10).unwrap();
        peer.write_u8(0xa0).await.unwrap();
        peer.write_u16(length).await.unwrap();
        drop(peer);
        let expected = if length < 3 {
            Error::InvalidLength
        } else {
            Error::ReceiveLimit
        };
        assert_eq!(codec.read().await.err(), Some(expected));
        assert_eq!(codec.write(0, &[]).await, Err(Error::Closed));
    }
}

#[tokio::test]
async fn eof_at_every_response_offset() {
    let response = [0xa0, 0, 5, 1, 2];
    for end in 0..response.len() {
        let (stream, mut peer) = duplex(5);
        let mut codec = Codec::new(stream, 5, 5).unwrap();
        peer.write_all(&response[..end]).await.unwrap();
        drop(peer);
        assert!(matches!(codec.read().await, Err(Error::TruncatedPacket)));
        assert!(matches!(codec.read().await, Err(Error::Closed)));
    }
}

#[tokio::test]
async fn rejected_writes_emit_nothing_and_allow_an_exact_fit() {
    for limit in [3, 5, 256, u16::MAX] {
        let (stream, mut peer) = duplex(65536);
        let mut codec = Codec::new(stream, 3, limit).unwrap();
        let data = vec![9; usize::from(limit) - 2];
        assert_eq!(codec.write(1, &data).await, Err(Error::SendLimit));
        codec.write(2, &data[1..]).await.unwrap();
        drop(codec);
        let mut wire = Vec::new();
        peer.read_to_end(&mut wire).await.unwrap();
        assert_eq!(wire.len(), usize::from(limit));
        assert_eq!(wire[0], 2);
        assert_eq!(&wire[1..3], &limit.to_be_bytes());
        assert_eq!(&wire[3..], &data[1..]);
    }
}

#[tokio::test]
async fn cancelled_partial_response_discards_transport() {
    let (stream, mut peer) = duplex(8);
    let mut codec = Codec::new(stream, 5, 3).unwrap();
    codec.write(1, &[]).await.unwrap();
    let mut request = [0; 3];
    peer.read_exact(&mut request).await.unwrap();
    peer.write_all(&[0xa0, 0, 5, 1]).await.unwrap();
    tokio::select! {
        biased;
        _ = codec.read() => panic!("incomplete response"),
        _ = std::future::ready(()) => {}
    }
    assert_eq!(codec.write(1, &[]).await, Err(Error::Closed));
    assert_eq!(peer.read(&mut request).await.unwrap(), 0);
}

#[tokio::test]
async fn cancelled_partial_write_discards_transport() {
    let (stream, mut peer) = duplex(1);
    let mut codec = Codec::new(stream, 3, 4).unwrap();
    tokio::select! {
        biased;
        _ = codec.write(1,&[2]) => panic!("expected backpressure"),
        _ = std::future::ready(()) => {}
    }
    assert!(matches!(codec.read().await, Err(Error::Closed)));
    let mut wire = Vec::new();
    peer.read_to_end(&mut wire).await.unwrap();
    assert_eq!(wire, [1]);
}

#[test]
fn limits_must_fit_a_prefix() {
    for (rx, tx) in [(2, 3), (3, 2)] {
        assert!(matches!(Codec::new((), rx, tx), Err(Error::InvalidLength)));
    }
}

#[test]
fn transport_details_do_not_leak_into_diagnostics() {
    let error = Error::from(std::io::Error::other("synthetic-private-detail"));
    assert_eq!(error, Error::Io(std::io::ErrorKind::Other));
    assert!(!format!("{error} {error:?}").contains("synthetic-private-detail"));
}
