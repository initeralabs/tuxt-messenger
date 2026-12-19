// SPDX-License-Identifier: MPL-2.0

use rusqlite::{Connection, OptionalExtension, params};
use tuxt_core::{Change, Evidence, Message, MessageId, Observation, Scope, Service, Uuid};

use crate::{Error, Result};

// Fixed-width components make concatenation unambiguous.
pub(super) fn scope_key(s: Scope) -> [u8; 64] {
    let mut key = [0; 64];
    for (chunk, token) in key
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .zip([s.provider, s.account, s.device, s.store])
    {
        chunk.copy_from_slice(token.as_bytes());
    }
    key
}

fn evidence(db: &Connection, id: MessageId, conflict: bool) -> Result<Option<Evidence>> {
    let row = db
        .query_row(
            "SELECT body,sender,alternate_sender,service,source_ms,observed_ms
         FROM evidence WHERE message_id=? AND conflict=?",
            params![id.0.as_bytes(), conflict],
            |row| {
                let service = match row.get::<_, String>(3)?.as_str() {
                    "unknown" => Service::Unknown,
                    "sms" => Service::Sms,
                    "rcs" => Service::Rcs,
                    "imessage" => Service::IMessage,
                    _ => return Err(rusqlite::Error::InvalidQuery),
                };
                Ok(Evidence {
                    body: row.get(0)?,
                    sender: row.get(1)?,
                    alternate_sender: row.get(2)?,
                    service,
                    source_ms: row.get(4)?,
                    observed_ms: row.get(5)?,
                })
            },
        )
        .optional()?;
    Ok(row.map(Evidence::without_blank_sender))
}

pub(super) fn message(db: &Connection, id: MessageId) -> Result<Option<Message>> {
    let Some(original) = evidence(db, id, false)? else {
        return Ok(None);
    };
    Ok(Some(Message {
        id,
        original,
        conflict: evidence(db, id, true)?,
    }))
}

fn store_evidence(db: &Connection, id: MessageId, conflict: bool, value: &Evidence) -> Result<()> {
    let service = match value.service {
        Service::Unknown => "unknown",
        Service::Sms => "sms",
        Service::Rcs => "rcs",
        Service::IMessage => "imessage",
    };
    db.execute(
        "INSERT INTO evidence
        (message_id, conflict, body, sender, alternate_sender, service, source_ms, observed_ms)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(message_id, conflict) DO UPDATE SET
        sender=excluded.sender, service=excluded.service, source_ms=excluded.source_ms",
        params![
            id.0.as_bytes(),
            conflict,
            value.body,
            value.sender,
            value.alternate_sender,
            service,
            value.source_ms,
            value.observed_ms
        ],
    )?;
    Ok(())
}

pub(super) fn apply(
    db: &mut Connection,
    input: Observation,
) -> Result<(MessageId, Option<Change>)> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let scope = scope_key(input.scope);
    if crate::history::route(&tx)?.is_some_and(|r| r.scope != input.scope) {
        return Err(Error::WrongRoute);
    }
    let mapped = tx
        .query_row(
            "SELECT message_id FROM external_messages WHERE scope=? AND external_id=?",
            params![scope, input.external_id],
            |r| r.get(0),
        )
        .optional()?;
    let (record, changed) = if let Some(bytes) = mapped {
        let mut record = message(&tx, MessageId(Uuid::from_bytes(bytes)))?.ok_or(Error::Schema)?;
        let changed = record.reconcile(input.evidence);
        (record, changed)
    } else {
        let record = Message::received(input.evidence);
        tx.execute(
            "INSERT INTO messages(id) VALUES (?)",
            [record.id.0.as_bytes()],
        )?;
        tx.execute(
            "INSERT INTO external_messages(scope,external_id,message_id) VALUES (?,?,?)",
            params![scope, input.external_id, record.id.0.as_bytes()],
        )?;
        (record, true)
    };
    let id = record.id;
    if changed {
        match &record.conflict {
            Some(value) => store_evidence(&tx, id, true, value)?,
            None => store_evidence(&tx, id, false, &record.original)?,
        }
    }
    // Big-endian bytes sort in unsigned order, including values above i64::MAX.
    tx.execute(
        "INSERT INTO progress(scope,checkpoint) VALUES (?,?)
        ON CONFLICT(scope) DO UPDATE SET checkpoint=excluded.checkpoint
        WHERE excluded.checkpoint > progress.checkpoint",
        params![scope, input.checkpoint.to_be_bytes()],
    )?;
    let change = if changed {
        tx.execute(
            "INSERT INTO changes(message_id) VALUES (?)",
            [id.0.as_bytes()],
        )?;
        Some(Change {
            sequence: tx.last_insert_rowid(),
            id,
        })
    } else {
        None
    };
    tx.commit()?;
    Ok((id, change))
}

pub(super) fn checkpoint(db: &Connection, scope: Scope) -> Result<Option<u64>> {
    Ok(db
        .query_row(
            "SELECT checkpoint FROM progress WHERE scope=?",
            [scope_key(scope)],
            |r| r.get(0),
        )
        .optional()?
        .map(u64::from_be_bytes))
}

pub(super) fn next_change(db: &Connection, after: i64) -> Result<Option<Change>> {
    Ok(db
        .query_row(
            "SELECT sequence,message_id FROM changes WHERE sequence > ? ORDER BY sequence LIMIT 1",
            [after],
            |r| {
                Ok(Change {
                    sequence: r.get(0)?,
                    id: MessageId(Uuid::from_bytes(r.get(1)?)),
                })
            },
        )
        .optional()?)
}
