// SPDX-License-Identifier: MPL-2.0

use crate::{Error, Result, Store, history::require_route, records::scope_key};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use tuxt_core::{MessageId, Scope, Uuid, individual_address};

#[derive(Clone)]
pub struct SendRequest {
    pub caller: String,
    pub request_id: String,
    pub scope: Scope,
    pub recipient: String,
    pub body: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendStatus {
    Pending,
    Queued,
    Submitting,
    Accepted,
    Failed,
    Unknown,
    Cancelled,
}

impl SendStatus {
    pub(super) fn parse(s: &str) -> rusqlite::Result<Self> {
        match s {
            "queued" => Ok(Self::Queued),
            "pending" => Ok(Self::Pending),
            "submitting" => Ok(Self::Submitting),
            "accepted" => Ok(Self::Accepted),
            "failed" => Ok(Self::Failed),
            "unknown" => Ok(Self::Unknown),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Receipt {
    pub id: MessageId,
    pub status: SendStatus,
}

fn lookup(db: &Connection, request: &SendRequest, delayed: bool) -> Result<Option<Receipt>> {
    require_route(db, request.scope)?;
    let result = db
        .query_row(
            "SELECT message_id,status,scope=? AND recipient=? AND body=? AND delayed=? FROM outbox
         WHERE caller=? AND request_id=?",
            params![
                scope_key(request.scope),
                request.recipient,
                request.body,
                delayed,
                request.caller,
                request.request_id
            ],
            |r| {
                Ok((
                    Receipt {
                        id: MessageId(Uuid::from_bytes(r.get(0)?)),
                        status: SendStatus::parse(&r.get::<_, String>(1)?)?,
                    },
                    r.get::<_, bool>(2)?,
                ))
            },
        )
        .optional()?;
    match result {
        Some((receipt, true)) => Ok(Some(receipt)),
        Some((_, false)) => Err(Error::Conflict),
        None => Ok(None),
    }
}

/// No dispatch on startup. A committed claim without a committed outcome
/// includes the case where the phone accepted a write before process loss.
pub(super) fn recover(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "INSERT INTO changes(message_id)
           SELECT message_id FROM outbox WHERE status IN ('pending','submitting') ORDER BY rowid;
         UPDATE outbox SET status=CASE status WHEN 'pending' THEN 'failed' ELSE 'unknown' END
           WHERE status IN ('pending','submitting');",
    )?;
    Ok(())
}

impl Store {
    async fn mutate_outbox<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<(T, Option<MessageId>)> + Send + 'static,
    ) -> Result<T> {
        let events = self.events.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (value, changed) = operation(&tx)?;
            if let Some(id) = changed {
                tx.execute(
                    "INSERT INTO changes(message_id) VALUES (?)",
                    [id.0.as_bytes()],
                )?;
            }
            tx.commit()?;
            if changed.is_some() {
                let _ = events.send(());
            }
            Ok(value)
        })
        .await
    }

    /// Read-only reconciliation after losing a response. No payload or
    /// information about requests on a different route leaves the database.
    pub async fn submission_receipt(
        &self,
        scope: Scope,
        caller: String,
        request_id: String,
    ) -> Result<Option<(Receipt, bool)>> {
        self.call(move |db| {
            require_route(db, scope)?;
            Ok(db.query_row(
                "SELECT message_id,status,status='queued' AND revision<>(SELECT revision FROM selection)
                 FROM outbox WHERE scope=? AND caller=? AND request_id=?",
                params![scope_key(scope), caller, request_id],
                |r| Ok((Receipt {
                    id: MessageId(Uuid::from_bytes(r.get(0)?)),
                    status: SendStatus::parse(&r.get::<_, String>(1)?)?,
                }, r.get(2)?)),
            ).optional()?)
        }).await
    }

    /// Resolve an existing request even while the provider is unavailable.
    pub async fn replay(&self, request: SendRequest) -> Result<Option<Receipt>> {
        self.call(move |db| lookup(db, &request, false)).await
    }

    /// Only a newly created request may proceed to a dispatch claim.
    pub async fn prepare(&self, request: SendRequest) -> Result<(Receipt, bool)> {
        self.admit(request, false).await
    }

    /// Only this path records explicit consent to submit after reconnect.
    pub async fn enqueue(&self, request: SendRequest) -> Result<(Receipt, bool)> {
        self.admit(request, true).await
    }

    async fn admit(&self, request: SendRequest, delayed: bool) -> Result<(Receipt, bool)> {
        self.mutate_outbox(move |tx| {
            if let Some(receipt) = lookup(tx, &request, delayed)? {
                return Ok(((receipt, false), None));
            }
            if !individual_address(&request.recipient)
                || [&request.caller, &request.request_id].iter().any(|s| {
                    s.trim().is_empty() || s.len() > 256 || s.chars().any(char::is_control)
                })
                || request.body.trim().is_empty()
                || request.body.len() > u16::MAX as usize
                || request
                    .body
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            {
                return Err(Error::Invalid);
            }
            let id = MessageId(Uuid::now_v7());
            tx.execute("INSERT INTO messages(id) VALUES (?)", [id.0.as_bytes()])?;
            tx.execute(
                "INSERT INTO outbox(
                 message_id,scope,caller,request_id,recipient,body,observed_ms,status,revision,delayed)
                VALUES (?,?,?,?,?,?,CAST(unixepoch('subsec')*1000 AS INTEGER),?,(SELECT revision FROM selection),?)",
                params![
                    id.0.as_bytes(),
                    scope_key(request.scope),
                    request.caller,
                    request.request_id,
                    request.recipient,
                    request.body,
                    if delayed {"queued"} else {"pending"}, delayed
                ],
            )?;
            Ok((
                (
                    Receipt {
                        id,
                        status: if delayed {SendStatus::Queued} else {SendStatus::Pending},
                    },
                    true,
                ),
                Some(id),
            ))
        })
        .await
    }

    /// Candidates are immutable but cancellable. Only a successful
    /// claim_queued after rechecking policy and connectivity permits I/O.
    pub async fn queued(&self, scope: Scope) -> Result<Vec<(MessageId, SendRequest)>> {
        self.call(move |db| {
            require_route(db, scope)?;
            let mut stmt = db.prepare(
                "SELECT message_id,caller,request_id,recipient,body
                FROM outbox JOIN route USING(scope)
                WHERE scope=? AND status='queued' AND paused=0
                AND revision=(SELECT revision FROM selection) ORDER BY outbox.rowid LIMIT 16",
            )?;
            Ok(stmt
                .query_map([scope_key(scope)], |r| {
                    Ok((
                        MessageId(Uuid::from_bytes(r.get(0)?)),
                        SendRequest {
                            caller: r.get(1)?,
                            request_id: r.get(2)?,
                            scope,
                            recipient: r.get(3)?,
                            body: r.get(4)?,
                        },
                    ))
                })?
                .collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    pub async fn claim_queued(&self, id: MessageId, scope: Scope) -> Result<bool> {
        self.claim_from(id, scope, "queued").await
    }

    /// Only a true result authorizes one attempt against this route.
    pub async fn claim(&self, id: MessageId, scope: Scope) -> Result<bool> {
        self.claim_from(id, scope, "pending").await
    }

    async fn claim_from(&self, id: MessageId, scope: Scope, from: &'static str) -> Result<bool> {
        self.mutate_outbox(move |tx| {
            require_route(tx, scope)?;
            let claimed = tx.execute(
                "UPDATE outbox SET status='submitting'
                WHERE message_id=? AND scope=? AND status=?
                AND revision=(SELECT revision FROM selection)
                AND scope IN (SELECT scope FROM route WHERE paused=0)",
                params![id.0.as_bytes(), scope_key(scope), from],
            )? == 1;
            Ok((claimed, claimed.then_some(id)))
        })
        .await
    }

    /// The provider lost capability before the dispatch claim. Never overwrite
    /// a cancellation or an attempt that already crossed the claim boundary.
    pub async fn fail_pending(&self, id: MessageId) -> Result<Receipt> {
        self.transition(id, SendStatus::Failed, "pending", "failed", false)
            .await
    }

    pub async fn cancel(&self, id: MessageId) -> Result<Receipt> {
        self.transition(id, SendStatus::Cancelled, "pending", "cancelled", false)
            .await
    }

    pub async fn finish(&self, id: MessageId, status: SendStatus) -> Result<Receipt> {
        self.finish_with_pause(id, status, false).await
    }

    /// A scoped permission refusal must survive restart along with the outcome.
    pub async fn finish_with_pause(
        &self,
        id: MessageId,
        status: SendStatus,
        pause: bool,
    ) -> Result<Receipt> {
        let target = match status {
            SendStatus::Accepted => "accepted",
            SendStatus::Failed => "failed",
            SendStatus::Unknown => "unknown",
            _ => return Err(Error::Invalid),
        };
        self.transition(id, status, "submitting", target, pause)
            .await
    }

    async fn transition(
        &self,
        id: MessageId,
        status: SendStatus,
        from: &'static str,
        to: &'static str,
        pause: bool,
    ) -> Result<Receipt> {
        self.mutate_outbox(move |tx| {
            if tx.execute(
                "UPDATE outbox SET status=? WHERE message_id=?2
                AND (status=?3 OR (?4 AND status='queued'))
                AND scope=(SELECT scope FROM selection)
                AND (?4 OR revision=(SELECT revision FROM selection))",
                // Only explicit cancellation can act on an intent held across a switch.
                params![to, id.0.as_bytes(), from, status == SendStatus::Cancelled],
            )? != 1
            {
                return Err(Error::Conflict);
            }
            // The transition matched the selected scope inside this transaction.
            if pause
                && tx.execute(
                    "UPDATE route SET paused=1 WHERE scope=(SELECT scope FROM selection)",
                    [],
                )? != 1
            {
                return Err(Error::WrongRoute);
            }
            Ok((Receipt { id, status }, Some(id)))
        })
        .await
    }
}
