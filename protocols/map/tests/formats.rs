// SPDX-License-Identifier: MPL-2.0

use tuxt_map::{
    Error,
    bmessage::{decode, encode},
    listing::{SenderEvidence, parse},
};

const EMAIL: &str = "fixture@example.invalid";
const PHONE: &str = "+12025550123";

#[test]
fn byte_length_and_multiline_round_trip() {
    let text = "α\n🌱\r\nβ\n";
    let bytes = encode(EMAIL, text).unwrap();
    let wire = std::str::from_utf8(&bytes).unwrap();
    let block = "BEGIN:MSG\r\nα\r\n🌱\r\nβ\r\n\r\nEND:MSG\r\n";
    assert!(wire.contains(&format!("LENGTH:{}\r\n{block}", block.len())));
    let message = decode(&bytes).unwrap();
    assert_eq!(message.text, "α\r\n🌱\r\nβ\r\n");
    assert_eq!(message.envelope_type, "SMS_GSM");
    assert_eq!(message.recipients.len(), 1);
    assert_eq!(message.recipients[0].emails, [EMAIL]);
    assert!(message.originators[0].phones.is_empty());
    let phone = decode(&encode(PHONE, "x").unwrap()).unwrap();
    assert_eq!(phone.recipients[0].phones, [PHONE]);
    assert!(phone.recipients[0].emails.is_empty());
}

#[test]
fn invalid_or_multiple_destinations_rejected() {
    for address in [
        "",
        "123",
        "+012345678",
        "+1234567",
        "+1234567890123456",
        "+12345678,123",
        "a@x.invalid,b@y.invalid",
        "a@b.invalid;z",
        "a@b.invalid\r\nTEL:1",
        "a..b@x.invalid",
        "a@-x.invalid",
        "a@b@c.invalid",
        "a@x",
        "a b@x.invalid",
    ] {
        assert_eq!(encode(address, "x").err(), Some(Error::InvalidAddress));
    }
    for text in ["", "x\0", "x\rEND:MSG\nBEGIN:VCARD", "BEGIN:MSG"] {
        assert_eq!(encode(EMAIL, text).err(), Some(Error::InvalidMessage));
    }
    assert_eq!(
        encode(EMAIL, &"x".repeat(65536)).err(),
        Some(Error::TooLarge)
    );
}

#[test]
fn malformed_messages_fail_without_echoing_data() {
    let wire = String::from_utf8(encode(EMAIL, "x").unwrap()).unwrap();
    for bad in [
        wire.replace("LENGTH:", "LENGTH:9"),
        wire.replace("VERSION:2.1", ""),
        wire.replace("CHARSET:UTF-8", "CHARSET:UTF-16"),
        wire.replace("END:VCARD", "END:OTHER"),
        wire.replace("END:BMSG", ""),
        wire.replace("BEGIN:BENV", "BEGIN:BENV\r\nBEGIN:BENV"),
    ] {
        let error = decode(bad.as_bytes()).err().unwrap();
        assert_eq!(error, Error::InvalidMessage);
        assert!(!format!("{error:?}{error}").contains(EMAIL));
    }
    assert!(decode(&[255]).is_err());
}

#[test]
fn listing_and_originator_are_independent() {
    let xml = br#"<?xml version="1.0"?><MAP-msg-listing version="1.0">
    <msg handle="A" sender_name="A &amp; B" sender_addressing="FIXTURE@example.invalid" subject="x &lt; y" type="SMS_GSM" datetime="20000101T000000"/>
    <msg handle="B" sender_addressing="other@example.invalid"></msg>
    <msg handle="C"/>
    </MAP-msg-listing>"#;
    let rows = parse(xml, 3).unwrap();
    assert_eq!(rows[0].sender_name.as_deref(), Some("A & B"));
    assert_eq!(rows[0].subject.as_deref(), Some("x < y"));
    assert_eq!(rows[0].message_type.as_deref(), Some("SMS_GSM"));
    let wire = String::from_utf8(encode(PHONE, "x").unwrap()).unwrap();
    let empty = decode(wire.as_bytes()).unwrap();
    assert_eq!(rows[0].sender_evidence(&empty), SenderEvidence::ListingOnly);
    assert_eq!(rows[2].sender_evidence(&empty), SenderEvidence::Missing);
    let incoming = wire.replacen(
        "TEL:",
        &format!("FN:Fixture\r\nitem1.EMAIL;TYPE=HOME:{EMAIL}"),
        1,
    );
    let message = decode(incoming.as_bytes()).unwrap();
    assert_eq!(message.originators[0].name.as_deref(), Some("Fixture"));
    assert_eq!(rows[0].sender_evidence(&message), SenderEvidence::Agreement);
    assert_eq!(rows[1].sender_evidence(&message), SenderEvidence::Uncertain);
    assert_eq!(
        rows[2].sender_evidence(&message),
        SenderEvidence::OriginatorOnly
    );
    let multiple = incoming.replacen("END:VCARD", &format!("TEL:{PHONE}\r\nEND:VCARD"), 1);
    assert_eq!(
        rows[0].sender_evidence(&decode(multiple.as_bytes()).unwrap()),
        SenderEvidence::Uncertain
    );
}

#[test]
fn malformed_and_excess_rows_are_rejected() {
    assert!(parse(b"<MAP-msg-listing/>", 1).unwrap().is_empty());
    for row in [
        r#"<msg/>"#,
        r#"<msg handle="G"/>"#,
        r#"<msg handle="1234567890abcdef0"/>"#,
        r#"<msg handle="1" handle="2"/>"#,
        r#"<msg handle="1"/><msg handle="2"/>"#,
        r#"<msg handle="1">"#,
        r#"<msg handle="1" sender_name="&bad;"/>"#,
    ] {
        assert!(
            parse(
                format!("<MAP-msg-listing>{row}</MAP-msg-listing>").as_bytes(),
                1
            )
            .is_err()
        );
    }
    assert!(parse(b"<MAP-msg-listing>", 1).is_err());
}

#[test]
fn independent_inbound_fixture_uses_byte_offsets_and_separate_cards() {
    let wire = concat!(
        "BEGIN:BMSG\r\nVERSION:1.0\r\nSTATUS:UNREAD\r\nTYPE:SMS_GSM\r\nFOLDER:telecom/msg/inbox\r\n",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nTEL;TYPE=CELL:+12025550123\r\nEND:VCARD\r\n",
        "BEGIN:BENV\r\nBEGIN:VCARD\r\nVERSION:2.1\r\nEMAIL:fixture@example.invalid\r\nEND:VCARD\r\n",
        "BEGIN:BBODY\r\nCHARSET:UTF-8\r\nLENGTH:26\r\nBEGIN:MSG\r\n🌱\r\nEND:MSG\r\n",
        "END:BBODY\r\nEND:BENV\r\nEND:BMSG\r\n"
    );
    let message = decode(wire.as_bytes()).unwrap();
    assert_eq!(message.originators[0].phones, [PHONE]);
    assert_eq!(message.recipients[0].emails, [EMAIL]);
    assert_eq!(message.text, "🌱");
    for len in ["23", "25", "27", "18446744073709551616"] {
        assert!(
            decode(
                wire.replace("LENGTH:26", &format!("LENGTH:{len}"))
                    .as_bytes()
            )
            .is_err()
        );
    }
}

#[test]
fn extra_envelope_metadata_before_originator_is_scoped_and_bounded() {
    let wire = String::from_utf8(encode(EMAIL, "fixture").unwrap()).unwrap();
    let insert =
        |property: &str| wire.replacen("BEGIN:VCARD", &format!("{property}\r\nBEGIN:VCARD"), 1);
    let synthetic = insert("X-TEST:opaque").replace("LENGTH:", "LANGUAGE:ENGLISH\r\nLENGTH:");
    let message = decode(synthetic.as_bytes()).unwrap();
    assert!(
        message.text == "fixture"
            && message.originators.len() == 1
            && message.recipients.len() == 1
    );
    for invalid in [
        "FOLDER:duplicate",
        "type:other",
        "BEGIN:BENV",
        "END:BMSG",
        "TEL:123",
        "missing separator",
        "bad key:value",
        &format!("X-TEST:{}", "x".repeat(4096)),
    ] {
        assert!(decode(insert(invalid).as_bytes()).is_err());
    }
    assert!(decode(synthetic.replace("LENGTH:", "LENGTH:9").as_bytes()).is_err());
}

#[test]
fn unsupported_cards_and_multiple_msg_blocks_are_not_direct_text() {
    let wire = String::from_utf8(encode(EMAIL, "x").unwrap()).unwrap();
    for property in [
        "item.begin:VCARD",
        "VERSION:3.0",
        "TEL;encoding=B:AA==",
        " item.EMAIL:folded",
    ] {
        let bad = wire.replacen("TEL:", property, 1);
        assert!(decode(bad.as_bytes()).is_err());
    }
    let double = wire
        .replace("LENGTH:23", "LENGTH:46")
        .replace("END:BBODY", "BEGIN:MSG\r\ny\r\nEND:MSG\r\nEND:BBODY");
    assert!(decode(double.as_bytes()).is_err());
}
