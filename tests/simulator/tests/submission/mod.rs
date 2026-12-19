// SPDX-License-Identifier: MPL-2.0

use super::{
    Client, Duration, ID, Limits, Mailbox, Peer, field, headers, link, name, open_folder, timeout,
};
use tuxt_map::{Attempt, Submission, bmessage};

fn prepared() -> Attempt {
    Attempt::new("fixture@example.invalid", "synthetic").unwrap()
}

#[derive(Default)]
struct Phone {
    puts: usize,
    sent_reads: usize,
}

impl Phone {
    // Count the actual opcodes on every connection, including unexpected
    // retransmissions before or after the Sent listing.
    async fn serve(&mut self, mut peer: Peer, folder: &str, reply: Option<(u8, Vec<u8>)>) {
        open_folder(&mut peer, folder).await;
        loop {
            let packet = peer.read().await.unwrap();
            match packet.code {
                0x82 => {
                    self.puts += 1;
                    assert_eq!(self.puts, 1, "unexpected duplicate PUT");
                    assert_eq!(folder, "outbox");
                    let fields = headers(&packet.payload)
                        .collect::<Result<Vec<_>, _>>()
                        .unwrap();
                    assert!(
                        fields
                            .iter()
                            .any(|h| h.id == 0x42 && h.value == b"x-bt/message\0")
                    );
                    let body = fields.iter().find(|h| h.id == 0x49).unwrap();
                    let message = bmessage::decode(body.value).unwrap();
                    assert!(message.text == "synthetic" && message.recipients.len() == 1);
                    let Some((code, data)) = &reply else {
                        // The whole PUT was consumed. Drop the link without a response.
                        return;
                    };
                    peer.write(*code, data).await.unwrap();
                }
                0x83 => {
                    assert_eq!(folder, "sent");
                    assert!(
                        headers(&packet.payload)
                            .map(Result::unwrap)
                            .any(|h| h.id == 0x42 && h.value == b"x-bt/MAP-msg-listing\0")
                    );
                    self.sent_reads += 1;
                    peer.write(0xa0, &field(0x49, b"<MAP-msg-listing version='1.0'/>"))
                        .await
                        .unwrap();
                }
                0x81 => {
                    assert!(packet.payload == ID);
                    peer.write(0xa0, &[]).await.unwrap();
                    return;
                }
                _ => panic!("unexpected request"),
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn lost_reply_then_empty_sent_and_fresh_outbox_never_replays() {
    let (original, first) = link();
    let (sent, second) = link();
    let (outbox, third) = link();
    let mut phone = Phone::default();
    let server = async {
        phone.serve(first, "outbox", None).await;
        phone.serve(second, "sent", None).await;
        phone.serve(third, "outbox", None).await;
    };
    let desktop = async {
        let mut attempt = prepared();
        let mut client = Client::connect(original, Limits::default(), Mailbox::Outbox)
            .await
            .unwrap();
        assert!(matches!(
            attempt.submit(&mut client).await.unwrap(),
            Submission::Unknown
        ));
        drop(client);

        let mut client = Client::connect(sent, Limits::default(), Mailbox::Sent)
            .await
            .unwrap();
        assert!(client.list(0, 8).await.unwrap().is_empty());
        client.disconnect().await.unwrap();
        assert!(matches!(attempt.outcome(), Some(Submission::Unknown)));

        // Re-enter dispatch with a healthy, writable outbox. A stale stream
        // or wrong-folder check cannot be what prevents the second send.
        let mut client = Client::connect(outbox, Limits::default(), Mailbox::Outbox)
            .await
            .unwrap();
        assert!(matches!(
            attempt.submit(&mut client).await.unwrap(),
            Submission::Unknown
        ));
        client.disconnect().await.unwrap();
    };
    timeout(Duration::from_secs(5), async {
        tokio::join!(server, desktop);
    })
    .await
    .unwrap();
    assert_eq!(phone.sent_reads, 1);
    assert_eq!(phone.puts, 1);
}

async fn response_case(code: u8, reply: Vec<u8>, check: impl Fn(&Submission)) {
    let (stream, peer) = link();
    let mut phone = Phone::default();
    let server = phone.serve(peer, "outbox", Some((code, reply)));
    let desktop = async {
        let mut client = Client::connect(stream, Limits::default(), Mailbox::Outbox)
            .await
            .unwrap();
        let mut attempt = prepared();
        for _ in 0..2 {
            check(&attempt.submit(&mut client).await.unwrap());
        }
        client.disconnect().await.unwrap();
    };
    timeout(Duration::from_secs(5), async {
        tokio::join!(server, desktop);
    })
    .await
    .unwrap();
    assert_eq!(phone.puts, 1);
}

#[tokio::test(start_paused = true)]
async fn valid_name_means_accepted() {
    response_case(0xa0, name("A"), |s| {
        assert!(matches!(s,Submission::Accepted(h) if h.as_str()=="A"))
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn explicit_refusal_means_rejected() {
    response_case(0xc3, vec![], |s| {
        assert!(matches!(s, Submission::Rejected(0xc3)))
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn success_without_name_stays_unknown() {
    response_case(0xa0, vec![], |s| assert!(matches!(s, Submission::Unknown))).await;
}
