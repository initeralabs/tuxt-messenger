// SPDX-License-Identifier: MPL-2.0

//! Provider-neutral messaging rules. No transport or persistence dependencies.
#![forbid(unsafe_code)]

pub use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MessageId(pub Uuid);

/// Stable opaque tokens. The store token includes the provider's store instance.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    pub provider: Uuid,
    pub account: Uuid,
    pub device: Uuid,
    pub store: Uuid,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Unknown,
    Sms,
    Rcs,
    IMessage,
}

// Deliberately omit Debug for payloads and identifiers.
#[derive(Clone, PartialEq, Eq)]
pub struct Evidence {
    pub body: String,
    pub sender: Option<String>,
    /// Conflicting address evidence supplied with this retrieval.
    pub alternate_sender: Option<String>,
    pub service: Service,
    pub source_ms: Option<i64>,
    pub observed_ms: i64,
}

impl Evidence {
    /// A blank address provides no identity. Preserve nonblank originals verbatim.
    pub fn without_blank_sender(mut self) -> Self {
        self.sender = self.sender.filter(|s| !s.trim().is_empty());
        self
    }
}

#[derive(Clone)]
pub struct Observation {
    pub scope: Scope,
    /// Canonical bytes supplied by the provider, scoped independently of the session.
    pub external_id: Vec<u8>,
    pub evidence: Evidence,
    /// Monotonic per-scope checkpoint, never a listing offset.
    pub checkpoint: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Received,
    Ambiguous,
}

pub struct Message {
    pub id: MessageId,
    pub original: Evidence,
    pub conflict: Option<Evidence>,
}

fn disagrees<T: PartialEq>(a: Option<T>, b: Option<T>) -> bool {
    matches!((a, b), (Some(x), Some(y)) if x != y)
}

impl Message {
    pub fn received(original: Evidence) -> Self {
        Self {
            id: MessageId(Uuid::now_v7()),
            original: original.without_blank_sender(),
            conflict: None,
        }
    }

    pub fn status(&self) -> Status {
        if self.original.sender.is_none()
            || self.conflict.is_some()
            || self.original.alternate_sender.is_some()
        {
            Status::Ambiguous
        } else {
            Status::Received
        }
    }

    /// Apply evidence for the same scoped identity. Freeze the first conflict
    /// for later review. Observation time alone is never a material change.
    pub fn reconcile(&mut self, next: Evidence) -> bool {
        if self.conflict.is_some() {
            return false;
        }
        let next = next.without_blank_sender();
        let old = &mut self.original;
        if old.body != next.body
            || disagrees(old.sender.as_ref(), next.sender.as_ref())
            || disagrees(old.source_ms, next.source_ms)
            || (next.alternate_sender.is_some() && old.alternate_sender != next.alternate_sender)
            || (old.service != Service::Unknown
                && next.service != Service::Unknown
                && old.service != next.service)
        {
            self.conflict = Some(next);
            return true;
        }
        let changed = (old.sender.is_none() && next.sender.is_some())
            || (old.source_ms.is_none() && next.source_ms.is_some())
            || (old.service == Service::Unknown && next.service != Service::Unknown);
        old.sender = old.sender.take().or(next.sender);
        old.source_ms = old.source_ms.or(next.source_ms);
        if old.service == Service::Unknown {
            old.service = next.service;
        }
        changed
    }
}

/// A durable invalidation. Consumers reload the message by local ID.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub sequence: i64,
    pub id: MessageId,
}

/// Conservative direct destination policy. Accept one international number or simple ASCII email.
pub fn individual_address(address: &str) -> bool {
    if let Some(number) = address.strip_prefix('+')
        && (8..=15).contains(&number.len())
        && !number.starts_with('0')
        && number.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    if address.len() <= 254
        && let Some((local, domain)) = address.split_once('@')
        && local.len() <= 64
        && local.split('.').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
        })
        && domain.contains('.')
        && domain.split('.').all(|s| {
            (1..=63).contains(&s.len())
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_enrich_without_downgrade_or_retimestamping() {
        let initial = Evidence {
            body: Uuid::now_v7().to_string(),
            sender: None,
            alternate_sender: None,
            source_ms: None,
            observed_ms: 3,
            service: Service::Unknown,
        };
        let mut message = Message::received(initial.clone());
        assert!(message.status() == Status::Ambiguous);
        let mut blank = initial.clone();
        blank.sender = Some("\t \u{a0}".to_owned());
        assert!(Message::received(blank.clone()).status() == Status::Ambiguous);
        assert!(!message.reconcile(blank.clone()));
        let mut richer = initial.clone();
        richer.sender = Some(Uuid::now_v7().to_string());
        richer.source_ms = Some(1);
        richer.service = Service::Rcs;
        richer.observed_ms = 4;
        assert!(message.reconcile(richer.clone()));
        assert!(!message.reconcile(initial));
        assert!(!message.reconcile(blank));
        assert!(message.status() == Status::Received);
        assert!(message.original.observed_ms == 3 && message.original.service == Service::Rcs);
        let sender = richer.sender.clone();
        richer.sender = Some(Uuid::now_v7().to_string());
        assert!(message.reconcile(richer.clone()));
        assert!(!message.reconcile(richer));
        assert!(message.status() == Status::Ambiguous && message.original.sender == sender);
    }
}
