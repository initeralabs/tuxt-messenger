// SPDX-License-Identifier: MPL-2.0

use tokio::{
    io::duplex,
    time::{Duration, timeout},
};
use tuxt_obex::{Codec, session::Limits};
use tuxt_pbap::{Budget, Error, Snapshot, pull};

const ID: [u8; 5] = [0xcb, 0, 0, 0, 1];
const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Family\\;Suffix;Given;;;\r\nFN:Example\\,\r\n  Fixture\r\nitem1.TEL;TYPE=CELL:123\r\n\t4\r\nTEL:5678\r\nEND:VCARD\r\n";

enum Step<'a> {
    Size(u16),
    Params(&'a [u8]),
    Page(u16, u16, &'a [u8]),
    Revoke,
    Disconnect,
}

fn field(id: u8, bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![id];
    out.extend(u16::try_from(bytes.len() + 3).unwrap().to_be_bytes());
    out.extend(bytes);
    out
}

async fn run(steps: &[Step<'_>], budget: Budget) -> Result<Snapshot, Error> {
    run_selected(steps, budget, false).await
}

async fn run_selected(steps: &[Step<'_>], budget: Budget, email: bool) -> Result<Snapshot, Error> {
    let (client, server) = duplex(32);
    let phone = async move {
        let mut peer = Codec::new(server, 1024, 4096).unwrap();
        let hello = peer.read().await.unwrap();
        assert_eq!(hello.code, 0x80);
        assert!(
            hello.payload[4..]
                == field(
                    0x46,
                    &0x796135f0_f0c5_11d8_0966_0800200c9a66_u128.to_be_bytes()
                )
        );
        peer.write(0xa0, &[&[16, 0, 4, 0][..], &ID].concat())
            .await
            .unwrap();
        let name = "telecom/pb.vcf"
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>();
        for step in steps {
            let request = peer.read().await.unwrap();
            let mut params = vec![4, 2, 0, 0];
            let reply = match *step {
                Step::Size(n) => {
                    let [hi, lo] = n.to_be_bytes();
                    field(0x4c, &[9, 1, 0, 8, 2, hi, lo])
                }
                Step::Params(data) => field(0x4c, data),
                Step::Page(offset, limit, data) => {
                    let [a, b] = offset.to_be_bytes();
                    let [c, d] = limit.to_be_bytes();
                    params = vec![
                        4,
                        2,
                        c,
                        d,
                        5,
                        2,
                        a,
                        b,
                        6,
                        8,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        u8::from(email),
                        0x87,
                        7,
                        1,
                        1,
                    ];
                    field(0x49, data)
                }
                Step::Revoke => {
                    assert_eq!(request.code, 0x83);
                    peer.write(0xc3, &[]).await.unwrap();
                    continue;
                }
                Step::Disconnect => {
                    assert_eq!(request.code, 0x81);
                    assert!(request.payload == ID);
                    peer.write(0xa0, &[]).await.unwrap();
                    continue;
                }
            };
            assert_eq!(request.code, 0x83);
            assert!(
                request.payload
                    == [
                        ID.to_vec(),
                        field(0x42, b"x-bt/phonebook\0"),
                        field(1, &name),
                        field(0x4c, &params)
                    ]
                    .concat()
            );
            peer.write(0xa0, &reply).await.unwrap();
        }
        assert!(peer.read().await.is_err());
    };
    timeout(Duration::from_secs(5), async {
        let (result, ()) = tokio::join!(
            tuxt_pbap::pull_selected(client, Limits::default(), budget, email),
            phone
        );
        result
    })
    .await
    .unwrap()
}

use Step::*;

#[tokio::test]
async fn short_page_advances_by_actual_count_and_size_is_rechecked() {
    let budget = Budget {
        page_size: 2,
        max_bytes: CARD.len() * 3,
        ..Budget::default()
    };
    let snapshot = run(
        &[
            Size(3),
            Page(0, 2, CARD.as_bytes()),
            Page(1, 2, CARD.repeat(2).as_bytes()),
            Size(3),
            Disconnect,
        ],
        budget,
    )
    .await
    .unwrap();
    assert_eq!(snapshot.cards.len(), 3);
    let first = &snapshot.cards[0];
    assert!(first.formatted_name.as_deref() == Some("Example, Fixture"));
    assert!(first.family.as_deref() == Some("Family;Suffix"));
    assert!(first.given.as_deref() == Some("Given"));
    assert!(first.phones == ["1234", "5678"]);
}

#[tokio::test]
async fn malformed_metadata_including_trailing_data_is_rejected() {
    for bytes in [
        &[][..],
        &[8, 1, 1],
        &[8, 2, 0],
        &[8, 2, 0, 1, 9],
        &[8, 2, 0, 1, 8, 2, 0, 2],
    ] {
        assert_eq!(
            run(&[Params(bytes)], Budget::default()).await.err(),
            Some(Error::InvalidParameters)
        );
    }
}

#[tokio::test]
async fn malformed_cards_do_not_expose_data_or_partial_results() {
    for bad in [
        &[0xff][..],
        b"END:VCARD",
        b"BEGIN:VCARD\nVERSION:3.0\nFN:private",
        b"BEGIN:VCARD\nBEGIN:VCARD\nEND:VCARD",
        b"BEGIN:VCARD\nVERSION:3.0\nFN:private\nFN:duplicate\nEND:VCARD",
        b"BEGIN:VCARD\nVERSION:3.0\nprivate\nEND:VCARD",
        b"BEGIN:VCARD\nVERSION:3.0\nFN;ENCODING=B:private\nEND:VCARD",
        b"outside",
        b"BEGIN:VCARD\nFN:private\nEND:VCARD",
    ] {
        let error = run(
            &[Size(2), Page(0, 2, CARD.as_bytes()), Page(1, 1, bad)],
            Budget::default(),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error, Error::InvalidCard);
        assert!(!format!("{error} {error:?}").contains("private"));
    }
}

#[tokio::test]
async fn incomplete_oversize_or_unstable_pull_fails() {
    let card = Page(0, 1, CARD.as_bytes());
    assert_eq!(
        run(&[Size(1), card, Size(2)], Budget::default())
            .await
            .err(),
        Some(Error::SizeChanged)
    );
    for data in [&[][..], CARD.repeat(2).as_bytes()] {
        assert_eq!(
            run(&[Size(1), Page(0, 1, data)], Budget::default())
                .await
                .err(),
            Some(Error::InvalidPage)
        );
    }
    assert_eq!(
        run(
            &[Size(2), Page(0, 2, CARD.as_bytes()), Revoke],
            Budget::default()
        )
        .await
        .err(),
        Some(Error::Denied)
    );
}

#[tokio::test]
async fn empty_or_unrelated_fields_cannot_replace_contacts() {
    assert_eq!(
        run(&[Size(0)], Budget::default()).await.err(),
        Some(Error::Empty)
    );
    let split=b"BEGIN:VCARD\nVERSION:3.0\nFN:Fixture\nEND:VCARD\nBEGIN:VCARD\nVERSION:3.0\nTEL:1234\nEND:VCARD";
    assert_eq!(
        run(&[Size(2), Page(0, 2, split), Size(2)], Budget::default())
            .await
            .err(),
        Some(Error::NoUsableContacts)
    );
}

#[tokio::test]
async fn aggregate_limits_enforced() {
    let defaults = Budget::default();
    assert_eq!(
        run(
            &[Size(2)],
            Budget {
                max_cards: 1,
                ..defaults
            }
        )
        .await
        .err(),
        Some(Error::Limit)
    );
    assert_eq!(
        run(
            &[Size(2), Page(0, 2, CARD.as_bytes())],
            Budget {
                max_pages: 1,
                ..defaults
            }
        )
        .await
        .err(),
        Some(Error::Limit)
    );
    assert_eq!(
        run(
            &[
                Size(2),
                Page(0, 2, CARD.as_bytes()),
                Page(1, 1, CARD.as_bytes())
            ],
            Budget {
                max_bytes: CARD.len() * 2 - 1,
                ..defaults
            }
        )
        .await
        .err(),
        Some(Error::Limit)
    );
}

#[tokio::test(start_paused = true)]
async fn whole_pull_deadline_closes_stalled_session() {
    let (stream, mut peer) = duplex(128);
    let budget = Budget {
        deadline: Duration::from_secs(1),
        ..Budget::default()
    };
    assert_eq!(
        pull(stream, Limits::default(), budget).await.err(),
        Some(Error::Timeout)
    );
    use tokio::io::AsyncReadExt;
    let mut wire = Vec::new();
    peer.read_to_end(&mut wire).await.unwrap();
    assert!(!wire.is_empty());
}

#[tokio::test]
async fn email_selector_is_opt_in_even_if_phone_ignores_filter() {
    let data=b"BEGIN:VCARD\nVERSION:3.0\nFN:Fixture\nitem1.EMAIL;TYPE=HOME:user@example.invalid\nEND:VCARD";
    assert!(matches!(
        run(&[Size(1), Page(0, 1, data), Size(1)], Budget::default()).await,
        Err(Error::NoUsableContacts)
    ));
    let book = run_selected(
        &[Size(1), Page(0, 1, data), Size(1), Disconnect],
        Budget::default(),
        true,
    )
    .await
    .unwrap();
    assert_eq!(book.cards[0].emails, ["user@example.invalid"]);
}
