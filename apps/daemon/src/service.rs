// SPDX-License-Identifier: MPL-2.0

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    runtime::Handle,
    sync::{Mutex, RwLock, mpsc},
    time::timeout,
};
use tuxt_bluetooth::{Event, Outcome, valid_message};
use tuxt_client::{Error, Method};
use tuxt_core::{MessageId, Scope, Uuid};
use tuxt_storage::{
    Error as StorageError, Mode, Receipt, Route, SendRequest, SendStatus, Snapshot, Store,
};

use crate::{
    keys::{Source, Vault},
    phone::Phone,
    server::Policy,
};

type Reply = Result<Value, Error>;

fn storage(e: StorageError) -> Error {
    match e {
        StorageError::MissingKey | StorageError::Locked | StorageError::Unreadable => Error::Locked,
        StorageError::Conflict | StorageError::WrongRoute => Error::Conflict,
        StorageError::Expired => Error::Expired,
        StorageError::Invalid => Error::Invalid,
        _ => Error::Unavailable,
    }
}

pub struct Service {
    dir: PathBuf,
    vault: Arc<dyn Vault>,
    phone: Arc<dyn Phone>,
    history: RwLock<Option<(Store, [u8; 32])>>,
    locked: AtomicBool,
    stopping: AtomicBool,
    // Pairing, route installation, disconnection and dispatch must not interleave.
    session: Mutex<()>,
}

impl Service {
    pub fn new(dir: PathBuf, vault: Arc<dyn Vault>, phone: Arc<dyn Phone>) -> Self {
        Self {
            dir,
            vault,
            phone,
            history: RwLock::new(None),
            locked: AtomicBool::new(true),
            stopping: AtomicBool::new(false),
            session: Mutex::new(()),
        }
    }

    pub async fn open(&self, mode: Mode, interactive: bool) -> Result<(), Error> {
        let mut history = self.history.write().await;
        if history.is_some() && mode == Mode::Create {
            return Err(Error::Conflict);
        }
        self.locked.store(true, Ordering::Release);
        if let Some((old, _)) = history.take() {
            let _ = self.phone.disconnect().await;
            old.close().await.map_err(storage)?;
        }
        let (tag, expected) = tokio::sync::oneshot::channel();
        let source = Source {
            vault: self.vault.clone(),
            runtime: Handle::current(),
            interactive,
            tag,
        };
        let store = Store::open(self.dir.clone(), mode, source)
            .await
            .map_err(storage)?;
        *history = Some((store, expected.await.map_err(|_| Error::Unavailable)?));
        self.locked.store(false, Ordering::Release);
        Ok(())
    }

    async fn check(&self, expected: &[u8; 32]) -> Result<(), Error> {
        if self.locked.load(Ordering::Acquire) {
            return Err(Error::Locked);
        }
        let current = timeout(
            Duration::from_secs(10),
            self.vault.fetch(Mode::Existing, false),
        )
        .await;
        if !matches!(current,Ok(Ok(key)) if crate::keys::tag(&key)==*expected) {
            self.locked.store(true, Ordering::Release);
        }
        if self.locked.load(Ordering::Acquire) {
            Err(Error::Locked)
        } else {
            Ok(())
        }
    }

    pub fn stop_admissions(&self) {
        self.stopping.store(true, Ordering::Release);
    }

    fn dispatch_error(&self, e: StorageError) -> Error {
        if !matches!(
            e,
            StorageError::Invalid | StorageError::WrongRoute | StorageError::Conflict
        ) {
            self.locked.store(true, Ordering::Release);
        }
        storage(e)
    }

    pub async fn shutdown(&self) -> Result<(), Error> {
        let mut history = self.history.write().await;
        self.locked.store(true, Ordering::Release);
        let _ = self.phone.disconnect().await;
        if let Some((store, _)) = history.take() {
            store.close().await.map_err(storage)?;
        }
        Ok(())
    }

    pub async fn monitor(&self) {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            {
                let history = self.history.read().await;
                if let Some((_, tag)) = history.as_ref() {
                    let _ = self.check(tag).await;
                }
            }
            if self.locked.load(Ordering::Acquire) {
                let mut history = self.history.write().await;
                if self.locked.load(Ordering::Acquire)
                    && let Some((store, _)) = history.take()
                {
                    let _ = self.phone.disconnect().await;
                    let _ = store.close().await;
                }
            }
        }
    }

    pub async fn receive(&self, mut events: mpsc::Receiver<Event>) {
        while let Some(Event::Observation {
            generation,
            observation,
        }) = events.recv().await
        {
            let history = self.history.read().await;
            let _session = self.session.lock().await;
            let Some((store, tag)) = history.as_ref() else {
                continue;
            };
            if !self.phone.status().current(generation, observation.scope) {
                continue;
            }
            let bound = store
                .route()
                .await
                .is_ok_and(|r| r.is_some_and(|r| r.scope == observation.scope));
            // The actor can lose MAP independently while storage or the keyring
            // is busy. Revalidate the session after both asynchronous checks.
            if !bound
                || self.check(tag).await.is_err()
                || !self.phone.status().current(generation, observation.scope)
                || store.apply(observation).await.is_err()
            {
                // Drop this generation. The next connection scans overlapping pages.
                let _ = self.phone.disconnect().await;
            }
        }
    }

    pub async fn handle(self: &Arc<Self>, method: Method, policy: &Arc<Policy>) -> Reply {
        if self.stopping.load(Ordering::Acquire) {
            return Err(Error::Unavailable);
        }
        match method {
            Method::Setup | Method::Unlock => {
                let mode = if matches!(method, Method::Setup) {
                    Mode::Create
                } else {
                    Mode::Existing
                };
                self.open(mode, true).await?;
                return Ok(json!({"locked":false}));
            }
            Method::Disconnect => {
                let _guard = self.session.lock().await;
                self.phone.disconnect().await?;
                return Ok(json!({"connected":false}));
            }
            Method::Hello { .. } => return Err(Error::Version),
            _ => {}
        }
        let history = self.history.read().await;
        let available = if let Some((_, tag)) = history.as_ref() {
            self.check(tag).await
        } else {
            Err(Error::Locked)
        };
        if matches!(method, Method::Status) {
            let status = self.phone.status();
            let mut value = json!({"locked":available.is_err(), "paired":status.paired,
                "map":status.map,"mns":status.mns,"pbap":status.pbap,"ancs":status.ancs,"gap":status.gap});
            if let Some((store, _)) = history.as_ref().filter(|_| available.is_ok()) {
                value["configured"] = json!(store.route().await.map_err(storage)?.is_some());
                value["sequence"] = json!(store.high_water().await.map_err(storage)?);
            }
            return Ok(value);
        }
        available?;
        let (store, tag) = history.as_ref().ok_or(Error::Locked)?;
        match method {
            Method::Watch { after } => {
                let event = next(store, after).await?;
                self.check(tag).await?;
                Ok(event)
            }
            Method::Pair { locator } => self.connect(store, tag, Some(locator)).await,
            Method::Connect => self.connect(store, tag, None).await,
            Method::Cancel { message_id } => {
                let id = Uuid::parse_str(&message_id).map_err(|_| Error::Invalid)?;
                Ok(receipt(store.cancel(MessageId(id)).await.map_err(storage)?))
            }
            _ => {
                let route = store
                    .route()
                    .await
                    .map_err(storage)?
                    .ok_or(Error::NotFound)?;
                let scope = route.scope;
                let view = match method {
                    Method::Contacts { refresh } => {
                        if refresh {
                            let _guard = self.session.lock().await;
                            if !self.online(scope) {
                                return Err(Error::Offline);
                            }
                            self.check(tag).await?;
                            let contacts = self.phone.contacts().await?;
                            self.check(tag).await?;
                            store
                                .replace_contacts(scope, contacts)
                                .await
                                .map_err(storage)?;
                        }
                        let contacts = store.contacts(scope).await.map_err(storage)?;
                        let rows = contacts
                            .into_iter()
                            .map(|c| json!({"name":c.name,"address":c.address}));
                        Ok(page("contacts", rows, Value::Null))
                    }
                    Method::Messages {
                        address: Some(address),
                    } => snapshot(store.messages(scope, address, 101).await),
                    Method::Messages { address: None } => {
                        snapshot(store.snapshot(scope, String::new(), 101).await)
                    }
                    Method::Conversations => snapshot(store.conversations(scope, 101).await),
                    Method::Search { query } if !query.trim().is_empty() && query.len() <= 4096 => {
                        snapshot(store.snapshot(scope, query, 101).await)
                    }
                    Method::Send {
                        recipient,
                        text,
                        request_id,
                    } => {
                        let id = Uuid::parse_str(&request_id).map_err(|_| Error::Invalid)?;
                        if id.is_nil() {
                            return Err(Error::Invalid);
                        }
                        let request = SendRequest {
                            caller: "local-cli".into(),
                            request_id: id.to_string(),
                            scope,
                            recipient,
                            body: text,
                        };
                        return self.send(store, tag, request, policy.clone()).await;
                    }
                    _ => Err(Error::Invalid),
                };
                self.check(tag).await?;
                view
            }
        }
    }

    async fn connect(&self, store: &Store, tag: &[u8; 32], locator: Option<String>) -> Reply {
        let _guard = self.session.lock().await;
        let saved = store.connection_route().await.map_err(storage)?;
        let pair = saved.is_none();
        let route = match (saved, locator) {
            (Some(saved), Some(requested)) if !saved.locator.eq_ignore_ascii_case(&requested) => {
                return Err(Error::Conflict);
            }
            (Some(saved), _) => saved,
            (None, Some(locator)) if !locator.is_empty() && locator.len() <= 64 => Route {
                locator,
                scope: Scope {
                    provider: Uuid::now_v7(),
                    account: Uuid::now_v7(),
                    device: Uuid::now_v7(),
                    store: Uuid::now_v7(),
                },
            },
            (None, None) => return Err(Error::NotFound),
            _ => return Err(Error::Invalid),
        };
        self.check(tag).await?;
        self.phone.connect(&route, pair).await?;
        if let Err(e) = self.check(tag).await {
            let _ = self.phone.disconnect().await;
            return Err(e);
        }
        if let Err(e) = store.bind(route).await {
            let _ = self.phone.disconnect().await;
            return Err(storage(e));
        }
        Ok(json!({"connected":true}))
    }

    fn online(&self, scope: Scope) -> bool {
        let status = self.phone.status();
        status.map && status.scope == Some(scope)
    }

    async fn send(
        self: &Arc<Self>,
        store: &Store,
        tag: &[u8; 32],
        request: SendRequest,
        policy: Arc<Policy>,
    ) -> Reply {
        if let Some(old) = store.replay(request.clone()).await.map_err(storage)? {
            return Ok(receipt(old));
        }
        if request.body.len() >= 32768
            || request.body.trim().is_empty()
            || request.recipient.len() > 254
            || !valid_message(&request.recipient, &request.body)
        {
            return Err(Error::Invalid);
        }
        let admitted = self.phone.status();
        if !admitted.map || admitted.scope != Some(request.scope) {
            return Err(Error::Offline);
        }
        let (intent, fresh) = store
            .prepare(request.clone())
            .await
            .map_err(|e| self.dispatch_error(e))?;
        if !fresh {
            return Ok(receipt(intent));
        }
        let _guard = self.session.lock().await;
        let generation = admitted.generation();
        let scope = request.scope;
        if self.stopping.load(Ordering::Acquire)
            || self.check(tag).await.is_err()
            || !policy.can_send()
            || !self.phone.status().current(generation, scope)
        {
            match store.fail_pending(intent.id).await {
                Ok(result) => return Ok(receipt(result)),
                Err(StorageError::Conflict) => return replay(store, request).await,
                Err(e) => return Err(self.dispatch_error(e)),
            }
        }
        if !store
            .claim(intent.id, scope)
            .await
            .map_err(|e| self.dispatch_error(e))?
        {
            return replay(store, request).await;
        }
        // Session ownership cannot change while we hold the mutex. The actor
        // checks the key again after waiting for scans and outbox navigation.
        let service = self.clone();
        let tag = *tag;
        let guard = Box::pin(async move {
            service.check(&tag).await.is_ok()
                && policy.can_send()
                && !service.stopping.load(Ordering::Acquire)
                && service.phone.status().current(generation, scope)
        });
        let status = match self.phone.submit(request, guard).await {
            Outcome::Accepted => SendStatus::Accepted,
            Outcome::Failed => SendStatus::Failed,
            Outcome::Unknown => SendStatus::Unknown,
        };
        match store.finish(intent.id, status).await {
            Ok(result) => Ok(receipt(result)),
            Err(_) => {
                self.locked.store(true, Ordering::Release);
                Err(Error::Uncertain)
            }
        }
    }
}

async fn replay(store: &Store, request: SendRequest) -> Reply {
    let current = store
        .replay(request)
        .await
        .map_err(storage)?
        .ok_or(Error::Internal)?;
    Ok(receipt(current))
}

fn receipt(value: Receipt) -> Value {
    json!({"message_id":value.id.0.to_string(),"status":status_name(value.status)})
}

fn status_name(value: SendStatus) -> &'static str {
    match value {
        SendStatus::Pending => "pending",
        SendStatus::Submitting => "submitting",
        SendStatus::Accepted => "accepted",
        SendStatus::Failed => "failed",
        SendStatus::Unknown => "unknown",
        SendStatus::Cancelled => "cancelled",
    }
}

fn page(name: &str, rows: impl Iterator<Item = Value>, sequence: Value) -> Value {
    let mut values = Vec::new();
    let mut remaining = tuxt_client::MAX_FRAME - 512;
    let mut truncated = false;
    for mut row in rows {
        let mut size = row.to_string().len() + 1;
        if name == "rows" && size > tuxt_client::MAX_FRAME - 512 {
            row["text"] = Value::Null;
            row["address"] = Value::Null;
            row["content_omitted"] = json!(true);
            size = row.to_string().len() + 1;
            truncated = true;
        }
        if size > remaining || (name == "rows" && values.len() >= 100) {
            truncated = true;
            break;
        }
        values.push(row);
        remaining -= size;
    }
    json!({(name):values,"sequence":sequence,"truncated":truncated})
}

fn snapshot(result: tuxt_storage::Result<Snapshot>) -> Reply {
    let snapshot = result.map_err(storage)?;
    let rows = snapshot.rows.into_iter().map(|r|json!({
        "message_id":r.id.0.to_string(),"address":r.address,"text":r.body,
        "observed_ms":r.observed_ms,"ambiguous":r.ambiguous,
        "status":r.outbound.map(status_name).unwrap_or(if r.ambiguous {"ambiguous"} else {"received"})
    }));
    Ok(page("rows", rows, json!(snapshot.sequence)))
}

async fn next(store: &Store, after: i64) -> Reply {
    // Subscribe first. A commit racing the durable lookup cannot be missed.
    let mut live = store.subscribe();
    if after < 0 || after > store.high_water().await.map_err(storage)? {
        return Err(Error::Expired);
    }
    let mut change = store.next_change(after).await.map_err(storage)?;
    if change.is_none() {
        if timeout(Duration::from_secs(10), live.recv()).await.is_err() {
            return Ok(Value::Null);
        }
        change = store.next_change(after).await.map_err(storage)?;
    }
    let Some(change) = change else {
        return Ok(Value::Null);
    };
    if after.checked_add(1) != Some(change.sequence) {
        return Err(Error::Expired);
    }
    Ok(json!({"sequence":change.sequence,"message_id":change.id.0.to_string()}))
}
