// SPDX-License-Identifier: MPL-2.0

//! One bounded queue and one blocking thread per open store.
mod history;
mod open;
mod outbox;
mod records;

pub use history::{Contact, Route, Row, Snapshot};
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
    events: broadcast::Sender<Change>,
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
        let events = self.events.clone();
        self.call(move |db| {
            let (id, change) = records::apply(db, observation)?;
            if let Some(change) = change {
                let _ = events.send(change);
            }
            Ok(id)
        })
        .await
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Change> {
        self.events.subscribe()
    }

    pub async fn message(&self, id: MessageId) -> Result<Option<Message>> {
        self.call(move |db| records::message(db, id)).await
    }

    pub async fn checkpoint(&self, scope: Scope) -> Result<Option<u64>> {
        self.call(move |db| records::checkpoint(db, scope)).await
    }

    /// Read the next committed change, including after restart or subscriber lag.
    pub async fn next_change(&self, after: i64) -> Result<Option<Change>> {
        self.call(move |db| records::next_change(db, after)).await
    }

    pub async fn close(self) -> Result<()> {
        drop(self.jobs);
        self.stopped.await.map_err(|_| Error::Stopped)
    }
}

#[cfg(test)]
mod tests;
