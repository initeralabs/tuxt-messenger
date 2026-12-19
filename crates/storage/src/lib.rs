// SPDX-License-Identifier: MPL-2.0

//! One bounded queue and one blocking thread per open store.
mod drafts;
mod history;
mod open;
mod outbox;
mod records;

pub use drafts::Draft;
pub use history::{Contact, Registry, Route, Row, Snapshot};
pub use outbox::{Receipt, SendRequest, SendStatus};

use rusqlite::Connection;
use std::{path::PathBuf, thread};
use tokio::sync::{broadcast, mpsc, oneshot};
use tuxt_core::{Change, Message, MessageId, Observation, Scope};

pub use open::{Key, KeySource, Mode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Locked,
    Unavailable,
    MissingKey,
    UnsafePath,
    Cipher,
    Unreadable,
    Schema,
    Database,
    Stopped,
    Invalid,
    WrongRoute,
    Expired,
    Conflict,
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Database
    }
}

impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Self::UnsafePath
    }
}

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

pub struct Store {
    jobs: mpsc::Sender<Job>,
    events: broadcast::Sender<()>,
    stopped: oneshot::Receiver<()>,
}

impl Store {
    pub async fn open(dir: PathBuf, mode: Mode, source: impl KeySource) -> Result<Self> {
        let (jobs, mut queue) = mpsc::channel::<Job>(32);
        let (ready, opened) = oneshot::channel();
        let (done, stopped) = oneshot::channel();
        thread::Builder::new()
            .name("tuxt-storage".into())
            .spawn(move || {
                let mut db = match open::open(&dir, mode, source) {
                    Ok(db) => db,
                    Err(err) => {
                        let _ = ready.send(Err(err));
                        return;
                    }
                };
                let _ = ready.send(Ok(()));
                while let Some(job) = queue.blocking_recv() {
                    job(&mut db);
                }
                drop(db);
                let _ = done.send(());
            })
            .map_err(|_| Error::Stopped)?;
        opened.await.map_err(|_| Error::Stopped)??;
        Ok(Self {
            jobs,
            events: broadcast::channel(32).0,
            stopped,
        })
    }

    async fn call<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (tx, rx) = oneshot::channel();
        self.jobs
            .send(Box::new(move |db| {
                let _ = tx.send(job(db));
            }))
            .await
            .map_err(|_| Error::Stopped)?;
        rx.await.map_err(|_| Error::Stopped)?
    }

    pub async fn apply(&self, observation: Observation) -> Result<MessageId> {
        Ok(self.apply_new(observation).await?.0)
    }

    /// True only after committing a newly allocated incoming message.
    pub async fn apply_new(&self, observation: Observation) -> Result<(MessageId, bool)> {
        let events = self.events.clone();
        self.call(move |db| {
            let (id, changed, inserted) = records::apply(db, observation)?;
            if changed {
                let _ = events.send(());
            }
            Ok((id, inserted))
        })
        .await
    }

    /// Wakeups carry no IDs. Recheck selection and sequence via next_change.
    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.events.subscribe()
    }

    pub async fn message(&self, id: MessageId) -> Result<Option<Message>> {
        self.call(move |db| {
            if !db
                .prepare(
                    "SELECT 1 FROM external_messages JOIN selection USING(scope)
                WHERE message_id=?",
                )?
                .exists([id.0.as_bytes()])?
            {
                return Ok(None);
            }
            records::message(db, id)
        })
        .await
    }

    pub async fn checkpoint(&self, scope: Scope) -> Result<Option<u64>> {
        self.call(move |db| {
            history::require_route(db, scope)?;
            records::checkpoint(db, scope)
        })
        .await
    }

    /// Read the next committed change, including after restart or subscriber lag.
    pub async fn next_change(&self, after: i64) -> Result<Option<Change>> {
        self.call(move |db| {
            if !db
                .prepare(
                    "SELECT 1 FROM selection
                 WHERE ? BETWEEN replay_floor AND (SELECT IFNULL(MAX(sequence),0) FROM changes)",
                )?
                .exists([after])?
            {
                return Err(Error::Expired);
            }
            let change = records::next_change(db, after)?;
            if let Some(event) = &change {
                // Never skip a foreign event to find a later local one.
                let visible = db.prepare(
                    "SELECT 1 FROM external_messages JOIN selection USING(scope) WHERE message_id=?1
                     UNION ALL
                     SELECT 1 FROM outbox JOIN selection USING(scope) WHERE message_id=?1",
                )?.exists([event.id.0.as_bytes()])?;
                if !visible || after.checked_add(1) != Some(event.sequence) {
                    return Err(Error::Expired);
                }
            }
            Ok(change)
        })
        .await
    }

    pub async fn close(self) -> Result<()> {
        drop(self.jobs);
        self.stopped.await.map_err(|_| Error::Stopped)
    }
}

#[cfg(test)]
mod tests;
