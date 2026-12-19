// SPDX-License-Identifier: MPL-2.0

use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
use tuxt_core::{Evidence, Service};
use tuxt_map::{
    inbox::{Batch, Retrieved},
    listing::Entry,
};

// One default MAS per phone. Never apply another instance's callbacks.
const INSTANCE: u8 = 0;

pub(super) fn current(event: &mns::Event, generation: u64) -> bool {
    event.generation == generation
        && event.instance == INSTANCE
        && event.kind == mns::Kind::NewMessage
        && event.handle.is_some()
        && event.folder.as_deref().is_none_or(|f| {
            f.trim_start_matches('/')
                .eq_ignore_ascii_case("telecom/msg/inbox")
                || f.eq_ignore_ascii_case("inbox")
        })
}

fn observe(scope: Scope, item: Retrieved, listing: &[Entry]) -> Observation {
    let message = item.message;
    let numeric = item.handle.numeric();
    let mut addresses = message
        .originators
        .iter()
        .flat_map(|card| card.phones.iter().chain(&card.emails))
        .chain(
            listing
                .iter()
                .filter(|entry| entry.handle.numeric() == numeric)
                .filter_map(|entry| entry.sender_address.as_ref()),
        )
        .filter(|address| !address.trim().is_empty());
    let sender = addresses.next().cloned();
    let alternate_sender = addresses
        .find(|value| {
            !sender
                .as_ref()
                .is_some_and(|first| first.eq_ignore_ascii_case(value))
        })
        .cloned();
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    Observation {
        scope,
        external_id: numeric.to_be_bytes().to_vec(),
        checkpoint: time as u64,
        evidence: Evidence {
            body: message.text,
            sender,
            alternate_sender,
            service: Service::Unknown,
            source_ms: None,
            observed_ms: time,
        },
    }
}

pub(super) async fn sync<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    link: &mut Link<S>,
    events: &mpsc::Sender<Event>,
    event: Option<mns::Event>,
) -> Result<bool> {
    let client = link.client.as_mut().ok_or(Error)?;
    const CAPACITY: usize = 128;
    let mut batch = Batch::new(link.generation, INSTANCE, CAPACITY);
    let mut gap = if let Some(event) = event {
        batch.notify(event);
        false
    } else {
        batch.scan(client, 32, 8).await.map_err(|_| Error)?.gap
    };
    // Batch stores identifiers only. Supplement it with a bounded listing for
    // sender comparison. Missing rows do not invalidate a full retrieval.
    let rows = client.list(0, 128).await.map_err(|_| Error)?;
    let mut seen = std::collections::BTreeSet::new();
    let mut scheduled = batch.into_pending();
    let mut fallback = rows.iter();
    let mut failed = false;
    while seen.len() < CAPACITY {
        // Always finish the original scan, even if the supplemental page was
        // shorter. After a recoverable failure also try unseen listing rows.
        let handle = match scheduled.next() {
            Some(handle) => handle,
            None if failed => {
                let Some(row) = fallback.find(|r| !seen.contains(&r.handle.numeric())) else {
                    break;
                };
                row.handle.clone()
            }
            None => break,
        };
        seen.insert(handle.numeric());
        match client.retrieve(&handle).await {
            Ok(message) => {
                let item = Retrieved { handle, message };
                let event = Event::Observation {
                    generation: link.generation,
                    observation: observe(link.scope, item, &rows),
                };
                if !matches!(
                    timeout(Duration::from_secs(1), events.send(event)).await,
                    Ok(Ok(()))
                ) {
                    gap = true;
                    break;
                }
            }
            Err(
                tuxt_map::Error::InvalidMessage
                | tuxt_map::Error::Obex(tuxt_obex::Error::Refused(_)),
            ) => {
                gap = true;
                failed = true;
            }
            Err(_) => return Err(Error),
        }
    }
    Ok(gap)
}
