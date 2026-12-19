// SPDX-License-Identifier: MPL-2.0

use super::{Result, hidden};
use bluer::rfcomm::Stream;
use std::{fs::File, io::Read};
use tokio::{
    sync::mpsc::Receiver,
    time::{Duration, sleep, timeout},
};
use tuxt_map::{Attempt, Client, Handle, Submission, listing::Entry, mns::Event};

fn marker() -> Result<String> {
    let mut bytes = [0; 4];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| "marker generation")?;
    Ok(format!("TUXT-M1-{:08X}", u32::from_be_bytes(bytes)))
}

fn confirmed(value: &str, marker: &str) -> bool {
    value == format!("SEND {marker}")
}

pub fn prepare() -> Result<(Attempt, String)> {
    let recipient =
        hidden("One controlled destination (+international number or simple email), hidden")?;
    let repeat = hidden("Check against the controlled device and re-enter the exact destination")?;
    if recipient != repeat {
        return Err("destination mismatch, nothing sent");
    }
    let text = marker()?;
    let attempt =
        Attempt::new(&recipient, &text).map_err(|_| "invalid destination, nothing sent")?;
    Ok((attempt, text))
}

pub async fn send(
    client: &mut Client<Stream>,
    mut attempt: Attempt,
    text: String,
    events: &Receiver<Result<Event>>,
) -> Result<()> {
    println!(
        "Local test marker {text}. Carrier charges possible. Type SEND {text} to authorize this one send."
    );
    let approval = hidden("Single-send approval (hidden)")?;
    if !confirmed(&approval, &text) {
        return Err("not approved, nothing sent");
    }
    if events.is_closed() {
        return Err("MNS lost, nothing sent");
    }
    println!(
        "Submitting once. If interrupted, treat as UNKNOWN and check both devices. Do not repeat."
    );
    match attempt.submit(client).await {
        Ok(Submission::Accepted(_)) => {
            println!("SUBMISSION ACCEPTED. Check the controlled recipient device.")
        }
        Ok(Submission::Rejected(_)) => return Err("submission rejected, no retry"),
        Ok(Submission::Unknown) => return Err("submission UNKNOWN, inspect devices, no retry"),
        Err(_) => return Err("submission preflight, nothing sent"),
    }
    if hidden("Only if exactly one matching copy reached the intended conversation, type ONCE")?
        != "ONCE"
    {
        return Err("receipt unconfirmed, do not retry");
    }
    println!("RECEIPT CONFIRMED");
    Ok(())
}

fn unique_preview(rows: &[Entry], expected: &str) -> Result<Option<Handle>> {
    let mut matches = rows
        .iter()
        .filter(|row| row.subject.as_deref() == Some(expected));
    let Some(row) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some()
        || rows
            .iter()
            .filter(|r| r.handle.numeric() == row.handle.numeric())
            .count()
            != 1
    {
        return Err("ambiguous preview, no retrieval");
    }
    Ok(Some(row.handle.clone()))
}

fn candidate(rows: &[Entry], ids: &[u64], expected: &str) -> Result<Option<Handle>> {
    Ok(unique_preview(rows, expected)?.filter(|handle| ids.contains(&handle.numeric())))
}

pub async fn verify(
    client: &mut Client<Stream>,
    events: &mut Receiver<Result<Event>>,
) -> Result<()> {
    let expected = marker()?;
    if events.is_closed() {
        return Err("callback unavailable");
    }
    println!(
        "One approved manual reply only. On the recipient device reply in the same conversation with exactly {expected}"
    );
    let mut ids = Vec::new();
    let mut instance = None;
    timeout(Duration::from_secs(180), async {
        while ids.len() < 16 {
            let event = events.recv().await.ok_or("MNS callback ended")??;
            if instance
                .replace(event.instance)
                .is_some_and(|id| id != event.instance)
            {
                return Err("multiple notification stores, no retrieval");
            }
            let Some(handle) = event.handle else {
                continue;
            };
            if ids.contains(&handle.numeric()) {
                continue;
            }
            ids.push(handle.numeric());
            for delay in [1, 2] {
                sleep(Duration::from_secs(delay)).await;
                let rows = client
                    .previews(10, expected.len() as u8 + 1)
                    .await
                    .map_err(|_| "reply listing")?;
                if let Some(handle) = candidate(&rows, &ids, &expected)? {
                    verify_body(client, &handle, &expected).await?;
                    println!("REPLY MATCH (MNS, preview and full MAP body)");
                    return Ok(());
                }
            }
            println!("Waiting for a matching preview. Do not resend.");
        }
        Err("event limit, use read-only recovery")
    })
    .await
    .map_err(|_| {
        if ids.is_empty() {
            "reply event timeout"
        } else {
            "no matching preview"
        }
    })?
}

async fn verify_body(client: &mut Client<Stream>, handle: &Handle, expected: &str) -> Result<()> {
    let msg = client.retrieve(handle).await.map_err(|e| match e {
        tuxt_map::Error::InvalidMessage => "bMessage format",
        _ => "reply GET",
    })?;
    if msg.text != expected {
        return Err("reply mismatch");
    }
    Ok(())
}

pub async fn recover(client: &mut Client<Stream>) -> Result<()> {
    let expected = hidden("Existing inbound reply marker only (hidden, no new send)")?;
    if !expected
        .strip_prefix("TUXT-M1-")
        .is_some_and(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("invalid test marker");
    }
    let rows = client
        .previews(10, expected.len() as u8 + 1)
        .await
        .map_err(|_| "recovery listing")?;
    let handle = unique_preview(&rows, &expected)?.ok_or("no reply preview")?;
    verify_body(client, &handle, &expected).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approval_is_exact_and_specific() {
        assert!(confirmed("SEND fixture", "fixture"));
        for input in ["", "SEND", "SEND previous", "SEND fixture extra"] {
            assert!(!confirmed(input, "fixture"));
        }
    }
    #[test]
    fn conflicting_previews_for_same_numeric_handle_block_recovery_and_live_reads() {
        let rows=tuxt_map::listing::parse(br#"<MAP-msg-listing><msg handle="0A" subject="fixture"/><msg handle="a" subject="different"/></MAP-msg-listing>"#,2).unwrap();
        assert!(unique_preview(&rows, "fixture").is_err());
        assert!(candidate(&rows, &[10], "fixture").is_err());
    }

    #[test]
    fn require_one_matching_event_and_preview() {
        let rows=tuxt_map::listing::parse(br#"<MAP-msg-listing><msg handle="A" subject="fixture"/><msg handle="B" subject="other"/></MAP-msg-listing>"#,2).unwrap();
        assert!(candidate(&rows, &[11], "fixture").unwrap().is_none());
        assert!(candidate(&rows, &[10], "fixture").unwrap().is_some());
        let duplicate=tuxt_map::listing::parse(br#"<MAP-msg-listing><msg handle="A" subject="fixture"/><msg handle="B" subject="fixture"/></MAP-msg-listing>"#,2).unwrap();
        assert!(candidate(&duplicate, &[10, 11], "fixture").is_err());
    }
}
