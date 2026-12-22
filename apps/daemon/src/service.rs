// SPDX-License-Identifier: MPL-2.0
mod notifications;
mod recovery;

mod devices;
mod pairing;
pub(crate) use devices::Session;
use devices::new_route;
pub(crate) use pairing::PairPeer;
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
    time::{Instant, timeout, timeout_at},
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

// Keep M3's durable request namespace across local frontends. Changing it
// would break cross-client receipt lookup and quarantine existing queues.
const LOCAL_CALLER: &str = "local-cli";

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
    desktop: notifications::Desktop,
    dir: PathBuf,
    vault: Arc<dyn Vault>,
    vault_check: Mutex<()>,
    phone: Arc<dyn Phone>,
    history: RwLock<Option<(Store, [u8; 32])>>,
    locked: AtomicBool,
    stopping: AtomicBool,
    // Pairing, route installation, disconnection and dispatch must not interleave.
    // A setup dialog may release only its own paused provider generation.
    session: Mutex<Option<(Scope, u64, String)>>,
    // Queue and immediate intent creation normally run outside the radio
    // lock. Exclude both for the entire empty-outbox setup handshake.
    permission: RwLock<()>,
    pairing: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    discovery: Arc<Mutex<()>>,
    device_names: Mutex<Option<devices::Names>>,
    // Receive-only validation compares committed local IDs, never phone handles.
    observed: Option<Mutex<std::collections::BTreeSet<Uuid>>>,
}

impl Service {
    pub fn new(dir: PathBuf, vault: Arc<dyn Vault>, phone: Arc<dyn Phone>) -> Self {
        Self {
            desktop: notifications::Desktop::new(&dir),
            dir,
            vault,
            vault_check: Mutex::new(()),
            phone,
            history: RwLock::new(None),
            locked: AtomicBool::new(true),
            stopping: AtomicBool::new(false),
            session: Mutex::new(None),
            permission: RwLock::default(),
            pairing: Mutex::default(),
            discovery: Arc::default(),
            device_names: Mutex::default(),
            observed: None,
        }
    }

    pub fn validation(mut self) -> Self {
        self.observed = Some(Mutex::default());
        self
    }

    pub async fn open(&self, mode: Mode, interactive: bool) -> Result<(), Error> {
        self.open_session(mode, interactive, None).await
    }

    async fn open_session(
        &self,
        mode: Mode,
        interactive: bool,
        mut session: Option<&mut Session>,
    ) -> Result<(), Error> {
        let mut history = self.history.write().await;
        if history.is_some() && mode == Mode::Create {
            return Err(Error::Conflict);
        }
        // A stale unlock must not tear down another phone's live session.
        if let Some((store, tag)) = history.as_ref()
            && let Some(session) = session.as_deref_mut()
            && self.check(tag).await.is_ok()
        {
            let registry = store.registry().await.map_err(storage)?;
            session.validate(&registry, &Method::Unlock)?;
            return Ok(());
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
        // A lock can outlive the previous store and the session's selection.
        // Validate before exposing history or allowing recovery to resume.
        if let Some(session) = session {
            let admission = store
                .registry()
                .await
                .map_err(storage)
                .and_then(|registry| session.validate(&registry, &Method::Unlock));
            if let Err(error) = admission {
                store.close().await.map_err(storage)?;
                return Err(error);
            }
        }
        *history = Some((store, expected.await.map_err(|_| Error::Unavailable)?));
        self.locked.store(false, Ordering::Release);
        Ok(())
    }

    async fn check(&self, expected: &[u8; 32]) -> Result<(), Error> {
        // Concurrent clients can otherwise open overlapping Secret Service
        // sessions. Serialize checks, never cache a successful key lookup.
        // Waiting and fetching share one budget, below the 12s pre-PUT guard.
        let deadline = Instant::now() + Duration::from_secs(10);
        let Ok(_guard) = timeout_at(deadline, self.vault_check.lock()).await else {
            self.locked.store(true, Ordering::Release);
            return Err(Error::Locked);
        };
        if self.locked.load(Ordering::Acquire) {
            return Err(Error::Locked);
        }
        let current = timeout_at(deadline, self.vault.fetch(Mode::Existing, false)).await;
        if Instant::now() >= deadline
            || !matches!(current, Ok(Ok(key)) if crate::keys::tag(&key) == *expected)
        {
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
            live,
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
            if !bound || self.check(tag).await.is_err() {
                let _ = self.phone.disconnect().await;
                continue;
            }
            if !self.phone.status().current(generation, observation.scope) {
                continue;
            }
            let scope = observation.scope;
            match (store.apply_new(observation).await, &self.observed) {
                (Ok((id, _)), Some(ids)) => {
                    ids.lock().await.insert(id.0);
                }
                (Ok((id, true)), None)
                    if live
                        && self.phone.status().current(generation, scope)
                        && !self.locked.load(Ordering::Acquire) =>
                {
                    self.desktop.incoming(store, id).await;
                }
                (Err(_), _) => {
                    let _ = self.phone.disconnect().await;
                }
                _ => (),
            }
        }
    }

    pub async fn handle(
        self: &Arc<Self>,
        method: Method,
        policy: &Arc<Policy>,
        session: &mut Session,
    ) -> Reply {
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
                self.open_session(mode, true, Some(session)).await?;
                return Ok(json!({"locked":false}));
            }
            Method::SaveDevice { .. } | Method::SelectDevice { .. } => {
                return self.change_device(method, session, policy).await;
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
        if matches!(method, Method::Status) && available.is_err() {
            return Ok(
                json!({"locked":true,"paired":false,"map":false,"mns":false,"pbap":false,"ancs":false,"gap":false}),
            );
        }
        available?;
        let (store, tag) = history.as_ref().ok_or(Error::Locked)?;
        let registry = store.registry().await.map_err(storage)?;
        session.validate(&registry, &method)?;
        let revision = registry.revision;
        match method {
            Method::Desktop { focus, mode, .. } => {
                self.desktop
                    .sync(store, revision, &session.lifetime, focus, mode)
                    .await
            }
            Method::Status => {
                let mut status = self.phone.status();
                if status.scope != registry.selected {
                    status = Default::default();
                }
                let paused = match registry.selected {
                    Some(scope) => store.paused(scope).await.map_err(storage)?,
                    None => false,
                };
                // After restart the provider has no observations until recovery.
                // A missing session cannot certify an uninterrupted scan.
                let gap = status.gap || (registry.selected.is_some() && !paused && !status.map);
                let mut value = json!({"locked":false,"paused":paused,"permission_required":status.permission_required,"paired":status.paired,
                "map":status.map,"mns":status.mns,"pbap":status.pbap,"ancs":status.ancs,"gap":gap,
                "configured":registry.selected.is_some(),
                "sequence":store.high_water().await.map_err(storage)?});
                if session.version == 2
                    && registry.selected.is_some()
                    && status.permission_required
                    && let Some(stage) = status.denial_stage()
                {
                    value["denial_stage"] = json!(stage);
                }
                if let (Some(observed), Some(scope)) = (&self.observed, registry.selected) {
                    value["generation"] = json!(status.generation());
                    value["polled"] = json!(status.polled);
                    value["denial_stage"] = json!(status.denial_stage());
                    value["unresolved_probe"] = json!(status.unresolved_probe);
                    value["waiting_on_stream"] = json!(status.waiting_on_stream);
                    use sha2::{Digest, Sha256};
                    let snapshot = store
                        .snapshot(scope, String::new(), 256)
                        .await
                        .map_err(storage)?;
                    let ids: std::collections::BTreeSet<_> =
                        snapshot.rows.iter().map(|row| row.id.0).collect();
                    if ids.len() != snapshot.rows.len()
                        || snapshot.rows.len() == 256
                        || snapshot.rows.iter().any(|row| row.outbound.is_some())
                    {
                        return Err(Error::Unavailable);
                    }
                    let mut digest = Sha256::new();
                    for id in &ids {
                        digest.update(id.as_bytes());
                    }
                    let seen = observed.lock().await;
                    value["validation"] = json!({
                        "identity": format!("{:x}",digest.finalize()),
                        "empty": ids.is_empty(),
                        "observed": !seen.is_empty(),
                        "matched": !ids.is_empty() && ids == *seen,
                    });
                }
                Ok(session.response(value, revision))
            }
            Method::Discover { .. } | Method::ScanNext { .. } => {
                let live = matches!(method, Method::ScanNext { .. });
                let found = if let Method::Discover { scan } = method {
                    let _guard = self.discovery.try_lock().map_err(|_| Error::Busy)?;
                    self.phone.discover(scan).await?
                } else {
                    if session.scan.is_none() {
                        let guard = self
                            .discovery
                            .clone()
                            .try_lock_owned()
                            .map_err(|_| Error::Busy)?;
                        let phone = self.phone.clone();
                        let (tx, updates) = mpsc::channel(1);
                        let mut worker = tokio::task::JoinSet::new();
                        worker.spawn(async move {
                            let _guard = guard;
                            timeout(Duration::from_secs(35), phone.scan_live(tx))
                                .await
                                .map_err(|_| Error::Unavailable)?
                        });
                        session.scan = Some(devices::Scan { updates, worker });
                    }
                    let scan = session.scan.as_mut().ok_or(Error::Internal)?;
                    match scan.updates.recv().await {
                        Some(snapshot) => snapshot,
                        None => {
                            let mut scan = session.scan.take().ok_or(Error::Internal)?;
                            scan.worker
                                .join_next()
                                .await
                                .ok_or(Error::Internal)?
                                .map_err(|_| Error::Internal)??;
                            return Ok(json!({"revision":revision,"finished":true}));
                        }
                    }
                };
                self.check(tag).await?;
                let current = store.registry().await.map_err(storage)?;
                session.validate(&current, &method)?;
                let devices = found
                    .devices
                    .into_iter()
                    .map(|device| {
                        let saved = current
                            .routes
                            .iter()
                            .find(|route| route.locator.eq_ignore_ascii_case(&device.locator));
                        json!({
                            "locator": device.locator,
                            "name": device.name,
                            "paired": device.paired,
                            "signal": device.signal,
                            "phone_class": device.phone_class,
                            "device_id": saved.map(|route|route.scope.device.to_string())
                        })
                    })
                    .collect::<Vec<_>>();
                let mut response = json!({"devices":devices,"revision":current.revision,"incomplete":found.incomplete});
                if live {
                    response["finished"] = json!(false);
                }
                Ok(response)
            }
            Method::CancelPair { .. } => {
                let cancel = self.pairing.lock().await.take().ok_or(Error::NotFound)?;
                cancel.send(()).map_err(|_| Error::NotFound)?;
                Ok(json!({"cancellation_requested":true,"revision":revision}))
            }
            Method::Devices => {
                let names = self.saved_names(&registry).await;
                self.check(tag).await?;
                let current = store.registry().await.map_err(storage)?;
                session.validate(&current, &method)?;
                let revision = current.revision;
                let devices = current.routes.iter().map(|route| {
                    let id = route.scope.device;
                    let mut row = json!({"device_id":id.to_string(),"selected":Some(route.scope)==current.selected});
                    if let Some(Some(name)) = names.get(&id) {
                        row["name"] = json!(name);
                    }
                    row
                }).collect::<Vec<_>>();
                Ok(json!({"revision":revision,"devices":devices}))
            }
            Method::Disconnect => {
                let _guard = self.session.lock().await;
                if let Some(Route { scope, .. }) = store.route().await.map_err(storage)? {
                    store.set_paused(scope, true).await.map_err(storage)?;
                }
                self.phone.disconnect().await?;
                Ok(json!({"connected":false}))
            }
            Method::Watch { after } | Method::WatchScoped { after, .. } => {
                let mut live = store.subscribe();
                let event = next(store, after).await?;
                if !event.is_null() {
                    self.check(tag).await?;
                    return Ok(session.response(event, revision));
                }
                drop(history);
                let _ = timeout(Duration::from_secs(10), live.recv()).await;
                let history = self.history.read().await;
                let (store, tag) = history.as_ref().ok_or(Error::Locked)?;
                self.check(tag).await?;
                let current = store.registry().await.map_err(storage)?;
                session.validate(&current, &method)?;
                if current.revision != revision {
                    return Err(Error::Expired);
                }
                let event = next(store, after).await?;
                self.check(tag).await?;
                Ok(session.response(event, revision))
            }
            Method::PairNew { .. }
            | Method::PairInteractive { .. }
            | Method::ConfirmPair { .. } => Err(Error::Expired),
            Method::ReleaseSetup { setup_id, .. } => {
                let mut owner = self.session.lock().await;
                let scope = registry.selected.ok_or(Error::NotFound)?;
                let status = self.phone.status();
                let released = owner.as_ref()
                    == Some(&(scope, status.generation(), request_uuid(&setup_id)?))
                    && status.scope == Some(scope)
                    && !status.map
                    && store.paused(scope).await.map_err(storage)?;
                if released {
                    *owner = None;
                    self.phone.disconnect().await?;
                }
                Ok(json!({"revision":revision, "released":released}))
            }
            Method::ResumePermissionSetup { setup_id, .. } => {
                let id = request_uuid(&setup_id)?;
                let _setup = self.permission.try_write().map_err(|_| Error::Busy)?;
                let mut owner = self.session.try_lock().map_err(|_| Error::Busy)?;
                let route = store
                    .connection_route()
                    .await
                    .map_err(storage)?
                    .ok_or(Error::NotFound)?;
                if registry.selected != Some(route.scope)
                    || !store.paused(route.scope).await.map_err(storage)?
                    || self.phone.status().map
                    || !store
                        .outbox(route.scope, 0, None, 1)
                        .await
                        .map_err(storage)?
                        .rows
                        .is_empty()
                {
                    return Err(Error::Conflict);
                }
                self.check(tag).await?;
                if self.observed.is_some()
                    || !policy.can_admin()
                    || self.stopping.load(Ordering::Acquire)
                {
                    return Err(Error::Forbidden);
                }
                // Keep the persisted pause even on EOF, refusal or shutdown.
                // This path never installs a link or releases queued work.
                self.phone.permission_setup(&route).await?;
                *owner = Some((route.scope, self.phone.status().generation(), id));
                self.check(tag).await?;
                Ok(json!({"revision": revision, "paused": true, "handshake": true}))
            }
            Method::Pair { locator } => self.connect(store, tag, Some(locator)).await,
            Method::Connect => {
                if policy.releases_queue(&method) {
                    self.check_release(store).await?;
                }
                self.connect(store, tag, None).await
            }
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
                let queued = matches!(method, Method::Queue { .. });
                let view = match method {
                    Method::History {
                        address,
                        offset,
                        sequence,
                        ..
                    } => snapshot(
                        store
                            .history_page(scope, address, offset, sequence, 101)
                            .await,
                    ),
                    Method::Drafts { .. } => {
                        let mut recipients =
                            store.draft_recipients(scope).await.map_err(storage)?;
                        let truncated = recipients.len() > 100;
                        recipients.truncate(100);
                        Ok(json!({"recipients":recipients,"truncated":truncated}))
                    }
                    Method::Outbox {
                        offset, sequence, ..
                    } => snapshot(store.outbox(scope, offset, sequence, 101).await),
                    Method::Receipt { request_id, .. } => {
                        let id = request_uuid(&request_id)?;
                        let saved = store
                            .submission_receipt(scope, LOCAL_CALLER.into(), id)
                            .await
                            .map_err(storage)?;
                        self.check(tag).await?;
                        let (record, held) = saved.ok_or(Error::NotFound)?;
                        let mut value = receipt(record);
                        value["held"] = json!(held);
                        return Ok(session.response(value, revision));
                    }
                    Method::Draft { recipient, .. } => {
                        let draft = store.draft(scope, recipient).await.map_err(storage)?;
                        Ok(json!({"draft_revision":draft.revision,"text":draft.body}))
                    }
                    Method::UpdateDraft {
                        recipient,
                        draft_revision,
                        text,
                        ..
                    } => {
                        let draft = store
                            .edit_draft(scope, recipient, draft_revision, text)
                            .await
                            .map_err(storage)?;
                        Ok(json!({"draft_revision":draft.revision,"text":draft.body}))
                    }
                    Method::Queue { consent: false, .. } => Err(Error::Invalid),
                    Method::Contacts { .. } | Method::RefreshContactsWithEmail { .. } => {
                        let email = matches!(method, Method::RefreshContactsWithEmail { .. });
                        if email || matches!(method, Method::Contacts { refresh: true }) {
                            let _guard = self.session.lock().await;
                            if !self.online(scope) {
                                return Err(Error::Offline);
                            }
                            self.check(tag).await?;
                            let contacts = self.phone.contacts(email).await?;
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
                    Method::Queue {
                        recipient,
                        text,
                        request_id,
                        ..
                    }
                    | Method::SendScoped {
                        recipient,
                        text,
                        request_id,
                        ..
                    }
                    | Method::Send {
                        recipient,
                        text,
                        request_id,
                    } => {
                        let _admission = self.permission.try_read().map_err(|_| Error::Busy)?;
                        let request = SendRequest {
                            caller: LOCAL_CALLER.into(),
                            request_id: request_uuid(&request_id)?,
                            scope,
                            recipient,
                            body: text,
                        };
                        if queued {
                            validate_payload(&request)?;
                            if !policy.can_send() {
                                return Err(Error::Forbidden);
                            }
                            let (saved, _) = store
                                .enqueue(request)
                                .await
                                .map_err(|e| self.dispatch_error(e))?;
                            return Ok(receipt(saved));
                        }
                        return self.send(store, tag, request, policy.clone()).await;
                    }
                    _ => Err(Error::Invalid),
                };
                self.check(tag).await?;
                view.map(|value| session.response(value, revision))
            }
        }
    }

    // A plain CLI connect must not release an operator queue before the
    // runner records consent for this exact item. No ordinary mode uses this file.
    async fn check_release(&self, store: &Store) -> Result<(), Error> {
        use std::{
            fs,
            io::Read,
            os::unix::fs::{MetadataExt, OpenOptionsExt},
        };
        let path = self.dir.join("dispatch-once");
        let denied = |_| Error::Forbidden;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(&path)
            .map_err(denied)?;
        let meta = file.metadata().map_err(denied)?;
        if !meta.is_file()
            || meta.mode() & 0o7777 != 0o600
            || meta.nlink() != 1
            || meta.uid() != rustix::process::getuid().as_raw()
        {
            return Err(Error::Forbidden);
        }
        fs::remove_file(path).map_err(denied)?;
        let mut approved = Vec::new();
        file.take(37).read_to_end(&mut approved).map_err(denied)?;
        let registry = store.registry().await.map_err(storage)?;
        let [route] = registry.routes.as_slice() else {
            return Err(Error::Forbidden);
        };
        if registry.revision != 1
            || registry.selected != Some(route.scope)
            || !store.paused(route.scope).await.map_err(storage)?
        {
            return Err(Error::Forbidden);
        }
        let page = store
            .outbox(route.scope, 0, None, 2)
            .await
            .map_err(storage)?;
        let [item] = page.rows.as_slice() else {
            return Err(Error::Forbidden);
        };
        if item.held
            || item.outbound != Some(SendStatus::Queued)
            || approved != item.id.0.to_string().as_bytes()
        {
            return Err(Error::Forbidden);
        }
        Ok(())
    }

    async fn connect(&self, store: &Store, tag: &[u8; 32], locator: Option<String>) -> Reply {
        let _admission = self.permission.try_read().map_err(|_| Error::Busy)?;
        let mut owner = self.session.lock().await;
        // The second validation route is synthetic and must always stay offline.
        if self.observed.is_some()
            && (locator.is_some() || store.registry().await.map_err(storage)?.routes.len() != 1)
        {
            return Err(Error::Forbidden);
        }
        let saved = store.connection_route().await.map_err(storage)?;
        let first = saved.is_none();
        let pair = locator.is_some();
        let route = match (saved, locator) {
            (Some(saved), Some(requested)) if !saved.locator.eq_ignore_ascii_case(&requested) => {
                return Err(Error::Conflict);
            }
            (Some(saved), _) => saved,
            (None, Some(locator)) if !locator.is_empty() && locator.len() <= 64 => {
                new_route(locator)
            }
            (None, None) => return Err(Error::NotFound),
            _ => return Err(Error::Invalid),
        };
        self.check(tag).await?;
        *owner = None;
        let connected = if pair {
            let (cancel, mut cancelled) = tokio::sync::oneshot::channel();
            *self.pairing.lock().await = Some(cancel);
            let result = tokio::select! {
                biased;
                _=&mut cancelled=>Err(Error::Offline),
                result=self.phone.connect(&route,true)=>result,
            };
            // Whichever socket takes the sender first wins. A late cancellation
            // cannot turn a successful binding into an unreported resume.
            if self.pairing.lock().await.take().is_none() {
                let _ = self.phone.disconnect().await;
                if !first {
                    store.set_paused(route.scope, true).await.map_err(storage)?;
                }
                return Err(Error::Offline);
            }
            result
        } else {
            self.phone.connect(&route, false).await
        };
        if let Err(e) = connected {
            if !first && self.phone.status().denied_for(route.scope) {
                store.set_paused(route.scope, true).await.map_err(storage)?;
            }
            return Err(e);
        }
        if let Err(e) = self.check(tag).await {
            let _ = self.phone.disconnect().await;
            return Err(e);
        }
        let scope = route.scope;
        if let Err(e) = store.bind(route).await {
            let _ = self.phone.disconnect().await;
            return Err(storage(e));
        }
        self.finish_open(store, scope).await?;
        Ok(json!({"connected":true}))
    }

    // The caller holds the session lock through the final vault check and
    // this commit. The provider can still lose MAP or refuse the first
    // listing independently. Check again after the write, before releasing
    // the lock to recovery or queue dispatch.
    async fn finish_open(&self, store: &Store, scope: Scope) -> Result<(), Error> {
        if self.online(scope) {
            if let Err(e) = store.set_paused(scope, false).await {
                let _ = self.phone.disconnect().await;
                return Err(storage(e));
            }
            if self.online(scope) {
                return Ok(());
            }
        }
        let paused = store.set_paused(scope, true).await;
        let _ = self.phone.disconnect().await;
        paused.map_err(storage)?;
        Err(Error::Offline)
    }

    fn online(&self, scope: Scope) -> bool {
        let status = self.phone.status();
        status.map && !status.permission_required && status.scope == Some(scope)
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
        validate_payload(&request)?;
        if store.paused(request.scope).await.map_err(storage)? {
            return Err(Error::Offline);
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
        self.submit_claim(store, tag, request, intent.id, generation, policy)
            .await
    }

    // Only explicit delayed intents can reach this path. Reacquire the
    // admission gate between attempts so a pending switch can drain promptly.
    pub(crate) async fn dispatch_queued(self: &Arc<Self>, policy: Arc<Policy>) {
        for _ in 0..16 {
            let history = self.history.read().await;
            let Some((store, tag)) = history.as_ref() else {
                return;
            };
            let _guard = self.session.lock().await;
            let status = self.phone.status();
            let Some(scope) = status.scope else { return };
            if !status.map
                || !policy.can_send()
                || self.stopping.load(Ordering::Acquire)
                || self.check(tag).await.is_err()
                || store.paused(scope).await != Ok(false)
            {
                return;
            }
            let Ok(queue) = store.queued(scope).await else {
                return;
            };
            let Some((id, request)) = queue.into_iter().next() else {
                return;
            };
            if request.caller != LOCAL_CALLER
                || request.scope != scope
                || validate_payload(&request).is_err()
                || !self.phone.status().current(status.generation(), scope)
                || !policy.can_send()
                || self.stopping.load(Ordering::Acquire)
            {
                return;
            }
            match store.claim_queued(id, scope).await {
                Ok(true) => {}
                Ok(false) => continue,
                Err(e) => {
                    self.dispatch_error(e);
                    return;
                }
            }
            if self
                .submit_claim(store, tag, request, id, status.generation(), policy.clone())
                .await
                .is_err()
            {
                return;
            }
        }
    }

    async fn submit_claim(
        self: &Arc<Self>,
        store: &Store,
        tag: &[u8; 32],
        request: SendRequest,
        id: MessageId,
        generation: u64,
        policy: Arc<Policy>,
    ) -> Reply {
        let scope = request.scope;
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
        // A refusal on the way back to Inbox can follow an accepted PUT.
        // Do not wait for a recovery tick to make this pause durable.
        let denied = self.phone.status().denied_for(scope);
        match store.finish_with_pause(id, status, denied).await {
            Ok(result) => Ok(receipt(result)),
            Err(_) => {
                self.locked.store(true, Ordering::Release);
                Err(Error::Uncertain)
            }
        }
    }
}

fn request_uuid(value: &str) -> Result<String, Error> {
    let id = Uuid::parse_str(value).map_err(|_| Error::Invalid)?;
    if id.is_nil() {
        return Err(Error::Invalid);
    }
    Ok(id.to_string())
}

fn validate_payload(request: &SendRequest) -> Result<(), Error> {
    if request.body.len() >= 32768
        || request.body.trim().is_empty()
        || request.recipient.len() > 254
        || !valid_message(&request.recipient, &request.body)
    {
        return Err(Error::Invalid);
    }
    Ok(())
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
        SendStatus::Queued => "queued",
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
        "held":r.held,"suspected_group":r.suspected_group,"read_only":r.suspected_group || r.ambiguous,
        "status":r.outbound.map(status_name).unwrap_or(if r.ambiguous {"ambiguous"} else {"received"})
    }));
    Ok(page("rows", rows, json!(snapshot.sequence)))
}

async fn next(store: &Store, after: i64) -> Reply {
    let change = store.next_change(after).await.map_err(storage)?;
    let Some(change) = change else {
        return Ok(Value::Null);
    };
    if after.checked_add(1) != Some(change.sequence) {
        return Err(Error::Expired);
    }
    Ok(json!({"sequence":change.sequence,"message_id":change.id.0.to_string()}))
}
