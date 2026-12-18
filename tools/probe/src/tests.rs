// SPDX-License-Identifier: MPL-2.0

use super::*;
use obex::{field, fields, read, write};
use tokio::io::duplex;

#[test]
fn address_and_marker_are_single_destination() {
    for phone in [
        "+12345678901\r\nTEL:+12345678902",
        "+01234567890",
        "555",
        "a",
        "",
        "+12345678901,+12345678902",
    ] {
        assert!(encode(phone, "TUXT-1").is_err());
    }
    for m in ["hi", "TUXT-", "TUXT-a\nEND:MSG", "TUXT-\0"] {
        assert!(encode("+14155550100", m).is_err())
    }
    let text = String::from_utf8(encode("+14155550100", "TUXT-🌱").unwrap()).unwrap();
    let body = "BEGIN:MSG\r\nTUXT-🌱\r\nEND:MSG\r\n";
    assert!(text.contains(&format!("LENGTH:{}\r\n{body}", body.len())));
    assert_eq!(text.matches("TEL:+").count(), 1)
}

#[test]
fn listing_extracts_handles_only() -> Result<()> {
    let xml=br#"<MAP-msg-listing><msg subject="private" handle="AF10"/><msg handle="2"/></MAP-msg-listing>"#;
    assert_eq!(attr(xml, b"msg", b"handle")?, ["AF10", "2"]);
    for h in ["G", "12345678901234567", "\n", ""] {
        assert!(!valid_handle(h))
    }
    Ok(())
}

#[test]
fn reject_truncated_fields() {
    for bytes in [&[1, 0, 0][..], &[1, 0], &[0xcb, 2], &[0x48, 0, 5, 3]] {
        assert!(fields(bytes).is_err())
    }
}

async fn fake_connect(io: &mut tokio::io::DuplexStream) -> Result<()> {
    let (op, hello) = read(io).await?;
    assert_eq!(op, 0x80);
    assert_eq!(fields(&hello[4..])?[0].1, obex::MAP.to_be_bytes());
    write(io, 0xa0, &[16, 0, 4, 0, 0xcb, 0, 0, 0, 7]).await
}
#[tokio::test]
async fn session_navigates_then_collects_continuations() -> Result<()> {
    let (client, mut peer) = duplex(512);
    let server = async {
        fake_connect(&mut peer).await?;
        for part in ["telecom", "msg", "inbox"] {
            let (op, data) = read(&mut peer).await?;
            assert_eq!(op, 0x85);
            assert_eq!(&data[..7], &[2, 0, 0xcb, 0, 0, 0, 7]);
            let expected: Vec<_> = part
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_be_bytes)
                .collect();
            assert_eq!(fields(&data[7..])?[0].1, expected);
            write(&mut peer, 0xa0, &[]).await?;
        }
        assert_eq!(read(&mut peer).await?.0, 0x83);
        let mut first = vec![];
        field(&mut first, 0x48, b"BEGIN:MSG\r\nTUXT-")?;
        write(&mut peer, 0x90, &first).await?;
        assert_eq!(read(&mut peer).await?, (0x83, vec![0xcb, 0, 0, 0, 7]));
        let mut end = vec![];
        field(&mut end, 0x49, b"42\r\nEND:MSG\r\n")?;
        write(&mut peer, 0xa0, &end).await
    };
    let phone = async {
        let mut s = Session::open(client, obex::MAP).await?;
        s.enter("telecom/msg/inbox").await?;
        check(&mut s, "AC", "TUXT-42").await
    };
    tokio::try_join!(server, phone)?;
    Ok(())
}

#[tokio::test]
async fn missing_handle_is_uncertain_and_no_retry() -> Result<()> {
    let (client, mut peer) = duplex(512);
    let server = async {
        fake_connect(&mut peer).await?;
        assert_eq!(read(&mut peer).await?.0, 0x82);
        write(&mut peer, 0xa0, &[]).await?;
        assert!(read(&mut peer).await.is_err());
        Ok::<(), anyhow::Error>(())
    };
    let phone = async {
        let mut s = Session::open(client, obex::MAP).await?;
        assert!(
            s.send(b"test")
                .await
                .unwrap_err()
                .to_string()
                .contains("unknown")
        );
        Ok::<(), anyhow::Error>(())
    };
    timeout(Duration::from_secs(2), async {
        tokio::try_join!(server, phone)
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn oversized_submission_does_not_reach_wire() -> Result<()> {
    let (client, mut peer) = duplex(2048);
    let server = async {
        fake_connect(&mut peer).await?;
        assert!(read(&mut peer).await.is_err());
        Ok::<(), anyhow::Error>(())
    };
    let phone = async {
        let mut s = Session::open(client, obex::MAP).await?;
        let e = s.send(&[0; 1024]).await.unwrap_err();
        assert!(e.to_string().contains("nothing sent"));
        Ok::<(), anyhow::Error>(())
    };
    timeout(Duration::from_secs(2), async {
        tokio::try_join!(server, phone)
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn accept_single_put_with_valid_response_handle() -> Result<()> {
    let (client, mut peer) = duplex(1024);
    let server = async {
        fake_connect(&mut peer).await?;
        let (op, packet) = read(&mut peer).await?;
        assert_eq!(op, 0x82);
        let headers = fields(&packet)?;
        assert!(headers.contains(&(0x49, b"test".as_slice())));
        let mut response = vec![];
        field(&mut response, 1, b"\0A\x001\0\0")?;
        write(&mut peer, 0xa0, &response).await
    };
    let phone = async {
        let mut s = Session::open(client, obex::MAP).await?;
        s.send(b"test").await
    };
    tokio::try_join!(server, phone)?;
    Ok(())
}

#[test]
fn preview_requires_unique_candidate_in_same_element() -> Result<()> {
    let handles = vec![String::from("A1"), String::from("A2")];
    let xml=br#"<list><msg handle="A1"/><msg handle="B3" subject="TUXT-44"/><msg subject="TUXT-44" handle="a2"/></list>"#;
    assert_eq!(match_marker(xml, &handles, "TUXT-44")?, "A2");
    assert!(match_marker(xml, &handles[..1], "TUXT-44").is_err());
    let dup =
        br#"<list><msg handle="A1" subject="TUXT-44"/><msg handle="A2" subject="TUXT-44"/></list>"#;
    assert!(match_marker(dup, &handles, "TUXT-44").is_err());
    Ok(())
}

#[test]
fn email_has_one_destination_and_preserves_map_text_type() -> Result<()> {
    let wire = String::from_utf8(encode_email("alex+test@example.org", "TUXT-52")?)?;
    let (headers, envelope) = wire.split_once("BEGIN:BENV\r\n").unwrap();
    assert!(headers.contains("TYPE:SMS_GSM\r\n"));
    assert_eq!(envelope.matches("EMAIL:").count(), 1);
    assert!(envelope.contains("\r\nEMAIL:alex+test@example.org\r\n"));
    assert!(!envelope.contains("TEL:"));
    assert!(encode("alex@example.org", "TUXT-52").is_err());
    Ok(())
}

#[test]
fn rejects_ambiguous_or_injected_email_recipients() {
    for addr in [
        "x@a.com,y@a.com",
        "x@a.com;y@a.com",
        "x@y@z.com",
        "@example.org",
        "x@a..com",
        "x@y.com\r\nTEL:+14155550100",
        "a b@example.com",
        "+14155550100",
    ] {
        assert!(encode_email(addr, "TUXT-52").is_err());
    }
    assert!(encode_email("x@example.org", "TUXT-52\nEND:MSG").is_err());
}
