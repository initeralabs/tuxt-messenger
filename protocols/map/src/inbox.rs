// SPDX-License-Identifier: MPL-2.0

//! One bounded batch of inbox work for a single device, MAS and generation.
//! This is transient retrieval scheduling, not durable message identity.

use crate::{
    Client, Error, Handle, Mailbox,
    bmessage::Message,
    mns::{Event, Kind},
};
use std::collections::{BTreeSet, VecDeque};
use tokio::io::{AsyncRead, AsyncWrite};

pub struct Batch {
    generation: u64,
    instance: u8,
    capacity: usize,
    seen: BTreeSet<u64>,
    pending: VecDeque<Handle>,
    overflow: bool,
}

pub struct Retrieved {
    pub handle: Handle,
    pub message: Message,
}

#[derive(Default)]
pub struct Scan {
    pub moved: bool,
    /// The work budget, unstable pages or a repeated page prevented progress.
    /// Even a stable scan covers only the phone's visible window.
    pub gap: bool,
    multiple_addresses: BTreeSet<u64>,
}

impl Scan {
    /// Retain only a flag for scheduled handles across overlapping pages.
    pub fn multiple_addresses(&self, handle: &Handle) -> bool {
        self.multiple_addresses.contains(&handle.numeric())
    }
}

impl Batch {
    pub fn new(generation: u64, instance: u8, capacity: usize) -> Self {
        Self {
            generation,
            instance,
            capacity,
            seen: BTreeSet::new(),
            pending: VecDeque::new(),
            overflow: false,
        }
    }

    /// Accept a callback only for the current session and message store.
    pub fn notify(&mut self, event: Event) {
        if event.generation == self.generation
            && event.instance == self.instance
            && event.kind == Kind::NewMessage
            && let Some(handle) = event.handle
        {
            self.schedule(handle);
        }
    }

    fn schedule(&mut self, handle: Handle) {
        let id = handle.numeric();
        if self.seen.contains(&id) {
            return;
        }
        if self.seen.len() >= self.capacity {
            self.overflow = true;
            return;
        }
        self.seen.insert(id);
        self.pending.push_back(handle);
    }

    fn schedule_row(&mut self, row: crate::listing::Entry, scan: &mut Scan) {
        let id = row.handle.numeric();
        self.schedule(row.handle);
        if row.multiple_addresses && self.seen.contains(&id) {
            scan.multiple_addresses.insert(id);
        }
    }

    /// Coalesce overflow into one follow-up scan in a fresh batch.
    pub fn needs_rescan(&self) -> bool {
        self.overflow
    }

    /// Consume the batch for callers that handle individual retrieval failures.
    /// Handles retain their original wire spelling and scheduling order.
    pub fn into_pending(self) -> impl Iterator<Item = Handle> {
        self.pending.into_iter()
    }

    /// Retain the queued handle on failure. Discard the batch on link loss.
    pub async fn retrieve_next<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        client: &mut Client<S>,
    ) -> Result<Option<Retrieved>, Error> {
        if client.mailbox != Mailbox::Inbox {
            return Err(Error::WrongFolder);
        }
        let Some(handle) = self.pending.front() else {
            return Ok(None);
        };
        let message = client.retrieve(handle).await?;
        Ok(Some(Retrieved {
            handle: self.pending.pop_front().expect("pending retrieval"),
            message,
        }))
    }

    /// Scan overlapping pages, advancing by actual results. Reserve a final
    /// leading-page check on each pass and allow one restart on movement.
    pub async fn scan<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        client: &mut Client<S>,
        count: u16,
        pages: u16,
    ) -> Result<Scan, Error> {
        if client.mailbox != Mailbox::Inbox {
            return Err(Error::WrongFolder);
        }
        if count == 0 || pages == 0 {
            return Err(Error::InvalidListing);
        }
        let mut scan = Scan::default();
        for pass in 0..2 {
            let mut offset = 0u16;
            let mut leading = Vec::new();
            let mut visited = BTreeSet::new();
            let mut exhausted = false;
            let mut boundary = None;
            let mut shifted = false;
            for page in 0..pages {
                let rows = client.list(offset, count).await?;
                if page == 0 {
                    leading = rows.iter().map(|r| r.handle.numeric()).collect();
                }
                let missing_boundary =
                    boundary.is_some() && rows.first().map(|r| r.handle.numeric()) != boundary;
                if rows.is_empty() {
                    shifted |= missing_boundary;
                    exhausted = true;
                    break;
                }
                // A single shared boundary row can be the entire last page.
                // Advance past it once to distinguish exhaustion from a stuck peer.
                let boundary_only = boundary.is_some() && !missing_boundary && rows.len() == 1;
                boundary = if rows.len() > 1 {
                    rows.last().map(|r| r.handle.numeric())
                } else {
                    None
                };
                let step = (rows.len() as u16).saturating_sub(1).max(1);
                let before = visited.len();
                for row in rows {
                    let id = row.handle.numeric();
                    self.schedule_row(row, &mut scan);
                    // Finish this page even on overflow. A later duplicate
                    // can still provide evidence for a scheduled retrieval.
                    if !self.overflow {
                        visited.insert(id);
                    }
                }
                if self.overflow || (!boundary_only && before == visited.len()) {
                    break;
                }
                shifted |= missing_boundary;
                let Some(next) = offset.checked_add(step) else {
                    break;
                };
                offset = next;
            }
            let head = client.list(0, count).await?;
            let changed = shifted || head.iter().map(|r| r.handle.numeric()).ne(leading);
            for row in head {
                self.schedule_row(row, &mut scan);
            }
            scan.moved |= changed;
            scan.gap = !exhausted || self.overflow || changed;
            if !changed || pass == 1 || self.overflow {
                break;
            }
        }
        Ok(scan)
    }
}
