// SPDX-License-Identifier: MPL-2.0

//! In-memory M1 reconciliation model for a single active phone.
//! Local IDs and scope tokens are opaque and live only for this simulation.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use tuxt_map::{
    Handle,
    bmessage::Message,
    inbox::{Batch, Retrieved},
};

/// The caller identifies the store independently of the session and folder.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Scope {
    pub provider: u64,
    pub account: u64,
    pub device: u64,
    pub store: u64,
    pub instance: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Link {
    scope: Scope,
    generation: u64,
}

impl Link {
    pub fn generation(self) -> u64 {
        self.generation
    }

    pub fn batch(self, capacity: usize) -> Batch {
        Batch::new(self.generation, self.scope.instance, capacity)
    }
}

/// Stable within this model even after a store reset.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct LocalId(usize);

pub struct Record {
    pub text: String,
    pub sender: Option<String>,
    pub ambiguous: bool,
}

/// Only these transitions should produce a change notification.
#[derive(PartialEq, Eq)]
pub enum Change {
    Inserted(LocalId),
    Enriched(LocalId),
    Ambiguous(LocalId),
}

#[derive(Default)]
pub struct Index {
    generation: u64,
    active: Option<Link>,
    mapped: BTreeMap<(Scope, u64), LocalId>,
    records: Vec<Record>,
}

fn sender(message: &Message) -> Option<&str> {
    let [card] = message.originators.as_slice() else {
        return None;
    };
    let mut addresses = card.phones.iter().chain(&card.emails);
    let first = addresses.next()?;
    addresses.next().is_none().then_some(first)
}

impl Index {
    pub fn connect(&mut self, scope: Scope) -> Link {
        self.generation += 1;
        let link = Link {
            scope,
            generation: self.generation,
        };
        self.active = Some(link);
        link
    }

    pub fn disconnect(&mut self, link: Link) {
        if self.active == Some(link) {
            self.active = None;
        }
    }

    pub fn records(&self) -> &[Record] {
        &self.records
    }

    /// Resolve a current mapping without creating a record for a preview.
    pub fn lookup(&self, scope: Scope, handle: &Handle) -> Option<LocalId> {
        self.mapped.get(&(scope, handle.numeric())).copied()
    }

    pub fn get(&self, id: LocalId) -> Option<&Record> {
        self.records.get(id.0)
    }

    /// Apply a complete retrieval using the link that started it. Events and
    /// listing previews schedule retrievals but cannot create records alone.
    pub fn apply(&mut self, link: Link, retrieved: Retrieved) -> Option<Change> {
        if self.active != Some(link) {
            return None;
        }
        let Retrieved { handle, message } = retrieved;
        let key = (link.scope, handle.numeric());
        let sender = sender(&message);
        let Some(&id) = self.mapped.get(&key) else {
            let id = LocalId(self.records.len());
            let sender = sender.map(str::to_owned);
            self.records.push(Record {
                text: message.text,
                sender,
                ambiguous: false,
            });
            self.mapped.insert(key, id);
            return Some(Change::Inserted(id));
        };
        let record = &mut self.records[id.0];
        if record.ambiguous {
            return None;
        }
        // A change in full text or conflicting originators may indicate handle
        // reuse. Preserve the original until stronger evidence is available.
        if record.text != message.text
            || record
                .sender
                .as_deref()
                .zip(sender)
                .is_some_and(|(old, new)| !old.eq_ignore_ascii_case(new))
        {
            record.ambiguous = true;
            return Some(Change::Ambiguous(id));
        }
        if record.sender.is_none()
            && let Some(value) = sender
        {
            record.sender = Some(value.to_owned());
            return Some(Change::Enriched(id));
        }
        None
    }

    /// Explicit store reset only. An empty listing or reconnect is insufficient.
    /// Retire old mappings and invalidate outstanding work for this store.
    pub fn reset_store(&mut self, scope: Scope) -> Vec<Change> {
        if self.active.is_some_and(|link| link.scope == scope) {
            self.active = None;
        }
        let mut changes = Vec::new();
        self.mapped.retain(|(source, _), id| {
            if *source != scope {
                return true;
            }
            let record = &mut self.records[id.0];
            if !record.ambiguous {
                record.ambiguous = true;
                changes.push(Change::Ambiguous(*id));
            }
            false
        });
        changes
    }
}
