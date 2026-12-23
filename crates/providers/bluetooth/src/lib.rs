// SPDX-License-Identifier: MPL-2.0

//! Single phone, one MAP actor, independently acknowledged notifications.
#![forbid(unsafe_code)]
mod agent;
pub use agent::{Confirmation, Prompt};
mod discovery;
pub use discovery::{Candidate, Discovery, candidates, saved_devices, scan_live};
mod inbox;
#[cfg(debug_assertions)]
mod pair_trace;
mod permission;
mod publication;
pub use publication::check_local_mns;
mod sdp;
#[cfg(test)]
mod tests;
mod transport;
pub use transport::{
    InboxCheckError, check_folder_round_trip, check_inbox, check_inbox_listing,
    check_inbox_overlap, check_inbox_sessions, check_inbox_size, check_notifications,
};

use bluer::{Address, rfcomm::Stream};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{MissedTickBehavior, interval, timeout},
};
use tuxt_core::{Observation, Scope};
use tuxt_map::{Attempt, Client, Mailbox, Submission, mns};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error;
type Result<T> = std::result::Result<T, Error>;

#[derive(Default, Clone, Copy)]
pub struct Status {
    pub permission_required: bool,
    denial: Option<Denial>,
    pub paired: bool,
    pub map: bool,
    pub mns: bool,
    pub pbap: bool,
    pub ancs: bool,
    pub gap: bool,
    /// A timer-driven scan finished without a gap on this connection.
    pub polled: bool,
    /// This connection attempt started direct SDP after the discovery grace.
    pub unresolved_probe: bool,
    /// A previously disconnected bond came up during the secure open.
    pub waiting_on_stream: bool,
    pub scope: Option<Scope>,
    generation: u64,
    suspend_time: Duration,
    resolving_since: Option<tokio::time::Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Accepted,
    Failed,
    Unknown,
}

// BOOTTIME advances during suspend, MONOTONIC does not. Read monotonic
// last so a descheduled sampler underestimates, never inflates, sleep.
fn suspend_time() -> Duration {
    use rustix::time::{ClockId, clock_gettime};
    let boot = clock_gettime(ClockId::Boottime);
    let active = clock_gettime(ClockId::Monotonic);
    Duration::try_from(boot - active).unwrap_or_default()
}

#[derive(Clone, Copy)]
pub enum Denial {
    Blocked,
    Handshake,
    Navigation,
    Submission,
    Notifications,
    Listing,
}

impl Status {
    pub fn deny(&mut self, reason: Denial) {
        self.permission_required = true;
        self.denial = Some(reason);
    }

    pub fn denied_for(&self, scope: Scope) -> bool {
        self.scope == Some(scope) && self.permission_required
    }

    /// Fixed categories only. No remote error text or device identifiers.
    pub fn denial_stage(&self) -> Option<&'static str> {
        self.denial.map(|reason| match reason {
            Denial::Blocked => "blocked",
            Denial::Handshake => "handshake",
            Denial::Navigation => "navigation",
            Denial::Submission => "submission",
            Denial::Notifications => "notifications",
            Denial::Listing => "listing",
        })
    }

    // Before the callback listener starts, an explicit opening can leave
    // the authenticated MNS advertisement available for phone setup. This
    // alone cannot accept a callback, clear a denial or restart MAP.
    fn retain_advertisement(&self, mode: ConnectMode, resumed: bool) -> bool {
        !resumed
            && (!self.permission_required
                || (mode != ConnectMode::Recovery
                    && self.paired
                    && matches!(self.denial, Some(Denial::Handshake))))
    }

    fn opening(self, scope: Scope, generation: u64, mode: ConnectMode, sleep: Duration) -> Self {
        let continuing = mode == ConnectMode::Recovery
            && self.scope == Some(scope)
            && !self.permission_required
            && !self.slept_since_open(sleep);
        Self {
            generation,
            scope: Some(scope),
            suspend_time: sleep,
            gap: true,
            resolving_since: if continuing {
                self.resolving_since
            } else {
                None
            },
            ..Self::default()
        }
    }

    fn can_resume_hold(&self, scope: Scope, now: Duration) -> bool {
        self.scope == Some(scope)
            && self.paired
            && !self.permission_required
            && !self.slept_since_open(now)
    }

    fn slept_since_open(&self, now: Duration) -> bool {
        now.saturating_sub(self.suspend_time) > Duration::from_millis(50)
    }

    fn after_sleep(mut self, now: Duration) -> Self {
        // Tolerate small differences in sampling time. Never carry an old
        // link's readiness across resume, even while a command is queued.
        if (self.map || self.pbap || self.mns) && self.slept_since_open(now) {
            self.map = false;
            self.pbap = false;
            self.mns = false;
            self.gap = true;
        }
        self
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn current(&self, generation: u64, scope: Scope) -> bool {
        self.generation == generation && self.scope == Some(scope) && self.map
    }
}
pub enum Event {
    Observation {
        live: bool,
        generation: u64,
        observation: Observation,
    },
}

pub fn valid_locator(locator: &str) -> bool {
    locator
        .parse::<Address>()
        .is_ok_and(|addr| addr != Address::any() && addr.to_string().eq_ignore_ascii_case(locator))
}

pub fn valid_recipient(recipient: &str) -> bool {
    tuxt_core::individual_address(recipient)
}

pub fn valid_message(recipient: &str, body: &str) -> bool {
    valid_recipient(recipient) && !body.trim().is_empty() && Attempt::new(recipient, body).is_ok()
}

/// Final authorization and storage check, evaluated after MAP navigation.
/// Must be cancellation-safe and perform no external submission.
pub type DispatchGuard = std::pin::Pin<Box<dyn Future<Output = bool> + Send>>;

type Reply<T> = oneshot::Sender<Result<T>>;
#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnectMode {
    Pair,
    PairNew,
    Explicit,
    Recovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairOutcome {
    PairedPaused,
    Connected,
}

enum Command {
    Connect(
        String,
        Scope,
        ConnectMode,
        Option<Prompt>,
        Reply<PairOutcome>,
    ),
    PermissionSetup(String, Scope, Reply<()>),
    Sync(Reply<()>),
    Contacts(bool, Reply<Vec<(String, String)>>),
    Submit(Scope, u64, Attempt, oneshot::Sender<Outcome>, DispatchGuard),
    Disconnect(Reply<()>),
}

#[derive(Clone)]
pub struct Provider {
    commands: mpsc::Sender<Command>,
    status: watch::Receiver<Status>,
}

impl Provider {
    pub fn start() -> (Self, mpsc::Receiver<Event>) {
        let (commands, queue) = mpsc::channel(16);
        let (updates, status) = watch::channel(Status::default());
        let (events, rx) = mpsc::channel(32);
        tokio::spawn(run(queue, updates, events));
        (Self { commands, status }, rx)
    }

    pub fn status(&self) -> Status {
        self.status.borrow().after_sleep(suspend_time())
    }

    async fn request<T>(&self, command: impl FnOnce(Reply<T>) -> Command) -> Result<T> {
        let (tx, rx) = oneshot::channel();
        self.commands.try_send(command(tx)).map_err(|_| Error)?;
        rx.await.map_err(|_| Error)?
    }

    pub async fn connect(&self, locator: String, scope: Scope, pair: bool) -> Result<()> {
        let mode = if pair {
            ConnectMode::Pair
        } else {
            ConnectMode::Explicit
        };
        self.request(|tx| Command::Connect(locator, scope, mode, None, tx))
            .await
            .map(|_| ())
    }

    pub async fn interactive(
        &self,
        locator: String,
        scope: Scope,
        prompt: Prompt,
        new_only: bool,
    ) -> Result<PairOutcome> {
        let mode = if new_only {
            ConnectMode::PairNew
        } else {
            ConnectMode::Pair
        };
        self.request(|tx| Command::Connect(locator, scope, mode, Some(prompt), tx))
            .await
    }

    pub async fn permission_setup(&self, locator: String, scope: Scope) -> Result<()> {
        self.request(|tx| Command::PermissionSetup(locator, scope, tx))
            .await
    }

    pub async fn recover(&self, locator: String, scope: Scope) -> Result<()> {
        self.request(|tx| Command::Connect(locator, scope, ConnectMode::Recovery, None, tx))
            .await
            .map(|_| ())
    }

    pub async fn sync(&self) -> Result<()> {
        self.request(Command::Sync).await
    }
    pub async fn disconnect(&self) -> Result<()> {
        self.request(Command::Disconnect).await
    }
    pub async fn refresh_contacts(&self) -> Result<Vec<(String, String)>> {
        self.refresh_selected_contacts(false).await
    }
    pub async fn refresh_selected_contacts(
        &self,
        include_email: bool,
    ) -> Result<Vec<(String, String)>> {
        self.request(|tx| Command::Contacts(include_email, tx))
            .await
    }

    pub async fn submit(
        &self,
        scope: Scope,
        recipient: String,
        body: String,
        guard: DispatchGuard,
    ) -> Outcome {
        let status = self.status();
        if !status.map
            || status.scope != Some(scope)
            || !valid_recipient(&recipient)
            || body.trim().is_empty()
        {
            return Outcome::Failed;
        }
        let Ok(attempt) = Attempt::new(&recipient, &body) else {
            return Outcome::Failed;
        };
        let (tx, rx) = oneshot::channel();
        if self
            .commands
            .try_send(Command::Submit(
                scope,
                status.generation,
                attempt,
                tx,
                guard,
            ))
            .is_err()
        {
            return Outcome::Failed;
        }
        rx.await.unwrap_or(Outcome::Unknown)
    }
}

struct Link<S = Stream> {
    phone: Address,
    scope: Scope,
    generation: u64,
    client: Option<Client<S>>,
    listener: tokio::task::JoinHandle<()>,
    lost: Arc<AtomicBool>,
}
impl<S> Drop for Link<S> {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

impl<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin> Link<S> {
    async fn navigate(
        client: Client<S>,
        mailbox: Mailbox,
        updates: &watch::Sender<Status>,
    ) -> Option<Client<S>> {
        timeout(Duration::from_secs(30), client.select(mailbox))
            .await
            .ok()?
            .map_err(|error| transport::classify_access(updates, error, Denial::Navigation))
            .ok()
    }

    async fn submit(
        &mut self,
        mut attempt: Attempt,
        guard: DispatchGuard,
        updates: &watch::Sender<Status>,
    ) -> Outcome {
        let Some(client) = self.client.take() else {
            return Outcome::Failed;
        };
        let Some(mut outbox) = Self::navigate(client, Mailbox::Outbox, updates).await else {
            return Outcome::Failed;
        };
        // A queued command may have waited through a scan and navigation.
        // Discard the stream on denial or timeout, before the first PUT.
        if !matches!(timeout(Duration::from_secs(12), guard).await, Ok(true)) {
            return Outcome::Failed;
        }
        let outcome = match attempt.submit(&mut outbox).await {
            Ok(Submission::Accepted(_)) => Outcome::Accepted,
            Ok(Submission::Unknown) => return Outcome::Unknown,
            Ok(Submission::Rejected(0xc1 | 0xc3)) => {
                // Leave the link closed. The daemon commits this scoped pause
                // with the failed receipt before claiming another queued item.
                updates.send_modify(|s| s.deny(Denial::Submission));
                return Outcome::Failed;
            }
            Ok(Submission::Rejected(_)) | Err(_) => Outcome::Failed,
        };
        // A failed return to Inbox must not erase an acknowledgement.
        self.client = Self::navigate(outbox, Mailbox::Inbox, updates).await;
        outcome
    }
}

// Serialize loss and scan completion through the status lock. A loss during
// a scan must remain visible until a subsequent full pass succeeds.
fn callback_loss(
    updates: &watch::Sender<Status>,
    generation: u64,
    lost: &AtomicBool,
    disconnected: bool,
) {
    updates.send_modify(|s| {
        if s.generation == generation {
            lost.store(true, Ordering::Relaxed);
            s.gap = true;
            if disconnected {
                s.mns = false;
            }
        }
    });
}

fn finish_scan(updates: &watch::Sender<Status>, lost: &AtomicBool, full: bool, gap: bool) {
    updates.send_modify(|s| {
        s.gap = gap || (!full && s.gap) || lost.load(Ordering::Relaxed);
    });
}

enum Work {
    Command(Option<Command>),
    Callback(mns::Event),
    Poll,
}

async fn run(
    mut queue: mpsc::Receiver<Command>,
    updates: watch::Sender<Status>,
    events: mpsc::Sender<Event>,
) {
    let (callbacks, mut incoming) = mpsc::channel::<mns::Event>(32);
    let mut link: Option<Link> = None;
    let mut poll = interval(Duration::from_secs(60));
    poll.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut generation = 0;
    let mut pending: Option<transport::Pending> = None;
    loop {
        let mut event = None;
        let mut reply = None;
        let work = tokio::select! {
            _ = transport::permission_ended(pending.as_ref()) => {
                pending.take();
                continue;
            }
            command = queue.recv() => Work::Command(command),
            Some(callback) = incoming.recv() => Work::Callback(callback),
            _ = poll.tick(), if link.is_some() => Work::Poll,
        };
        if link.is_some() && !updates.borrow().after_sleep(suspend_time()).map {
            offline(&mut link, &updates);
        }
        let scheduled = matches!(&work, Work::Poll);
        match work {
            Work::Command(command) => match command {
                None => break,
                Some(Command::Connect(locator, scope, mode, prompt, mut tx)) => {
                    // A listing may have been refused while recovery was queued.
                    // Only an explicit action can clear the same route's denial.
                    if mode == ConnectMode::Recovery && updates.borrow().denied_for(scope) {
                        let _ = tx.send(Err(Error));
                        continue;
                    }
                    let previous = *updates.borrow();
                    if mode == ConnectMode::Explicit
                        && pending.as_ref().is_some_and(|p| p.hold.is_some())
                        && !previous.can_resume_hold(scope, suspend_time())
                    {
                        pending.take();
                        let _ = tx.send(Err(Error));
                        continue;
                    }
                    generation += 1;
                    link.take();
                    updates.send_replace(previous.opening(scope, generation, mode, suspend_time()));
                    let opening = transport::connect(
                        locator,
                        scope,
                        (mode, prompt),
                        generation,
                        callbacks.clone(),
                        updates.clone(),
                        &mut pending,
                    );
                    // A successful handshake may have straddled suspend.
                    // Never announce readiness or start a scan on that link.
                    let opened = tokio::select! {
                        biased;
                        _ = tx.closed(), if matches!(mode, ConnectMode::Pair | ConnectMode::PairNew) => {
                            // Dropping bluer's pair future requests CancelPairing.
                            pending.take();
                            offline(&mut link,&updates);
                            continue;
                        }
                        result=timeout(Duration::from_secs(90),opening)=>result,
                    };
                    let resumed = updates.borrow().slept_since_open(suspend_time());
                    match opened {
                        Ok(Ok(Some(new))) if !resumed => link = Some(new),
                        Ok(Ok(None)) if !resumed => {
                            if tx.send(Ok(PairOutcome::PairedPaused)).is_err() {
                                pending.take();
                            }
                            continue;
                        }
                        _ => {
                            if !updates.borrow().retain_advertisement(mode, resumed) {
                                pending.take();
                            }
                            offline(&mut link, &updates);
                            let _ = tx.send(Err(Error));
                            continue;
                        }
                    }
                    updates.send_modify(|s| {
                        s.resolving_since = None;
                        s.map = true;
                        s.scope = Some(scope)
                    });
                    let _ = tx.send(Ok(PairOutcome::Connected));
                    poll.reset();
                }
                Some(Command::PermissionSetup(locator, scope, mut tx)) => {
                    let previous = *updates.borrow();
                    if link.is_some()
                        || (pending.as_ref().is_some_and(|p| p.hold.is_some())
                            && !previous.can_resume_hold(scope, suspend_time()))
                    {
                        pending.take();
                        let _ = tx.send(Err(Error));
                        continue;
                    }
                    generation += 1;
                    updates.send_replace(previous.opening(
                        scope,
                        generation,
                        ConnectMode::Explicit,
                        suspend_time(),
                    ));
                    let result = tokio::select! {
                        biased;
                        _ = tx.closed() => Err(Error),
                        result = timeout(Duration::from_secs(20), transport::permission_setup(locator, &mut pending, &updates)) =>
                            result.unwrap_or(Err(Error)),
                    };
                    let ok = result.is_ok() && !updates.borrow().slept_since_open(suspend_time());
                    if tx.send(ok.then_some(()).ok_or(Error)).is_err() || !ok {
                        pending.take();
                    }
                    // Never publish readiness or fall through to the initial scan.
                    continue;
                }
                Some(Command::Disconnect(tx)) => {
                    pending.take();
                    generation += 1;
                    link.take();
                    let previous = *updates.borrow();
                    updates.send_replace(Status {
                        generation,
                        // Cleanup may race a forbidden listing. Recovery needs
                        // the denial until a new connection resets this scope.
                        permission_required: previous.permission_required,
                        denial: previous.denial,
                        paired: previous.paired,
                        scope: previous.scope,
                        gap: previous.gap,
                        ..Status::default()
                    });
                    let _ = tx.send(Ok(()));
                    continue;
                }
                Some(Command::Submit(scope, gen_id, attempt, tx, guard)) => {
                    let result = match link.as_mut() {
                        Some(active) if scope == active.scope && gen_id == active.generation => {
                            active.submit(attempt, guard, &updates).await
                        }
                        _ => Outcome::Failed,
                    };
                    if link.as_ref().is_some_and(|active| active.client.is_none()) {
                        offline(&mut link, &updates);
                    }
                    let _ = tx.send(result);
                    continue;
                }
                Some(Command::Contacts(include_email, tx)) => {
                    let result = match &link {
                        Some(active) => timeout(
                            Duration::from_secs(45),
                            transport::contacts(active.phone, include_email),
                        )
                        .await
                        .unwrap_or(Err(Error)),
                        None => Err(Error),
                    };
                    updates.send_modify(|s| s.pbap = result.is_ok());
                    let _ = tx.send(result);
                    continue;
                }
                Some(Command::Sync(tx)) => reply = Some(tx),
            },
            Work::Callback(callback) => {
                if !inbox::current(&callback, generation) || link.is_none() {
                    continue;
                }
                event = Some(callback);
            }
            Work::Poll => (),
        }
        let result = if let Some(active) = link.as_mut() {
            if active.lost.swap(false, Ordering::Relaxed) {
                updates.send_modify(|s| s.gap = true);
                event = None;
            }
            let full = event.is_none();
            match timeout(Duration::from_secs(45), inbox::sync(active, &events, event)).await {
                Ok(Ok(gap)) => {
                    finish_scan(&updates, &active.lost, full, gap);
                    if scheduled {
                        updates.send_modify(|s| s.polled = !s.gap);
                    }
                    Ok(())
                }
                failure => {
                    if let Ok(Err(e)) = failure {
                        transport::classify_access(&updates, e, Denial::Listing);
                    }
                    offline(&mut link, &updates);
                    Err(Error)
                }
            }
        } else {
            Err(Error)
        };
        if let Some(tx) = reply {
            let _ = tx.send(result);
        }
    }
}

fn offline(link: &mut Option<Link>, updates: &watch::Sender<Status>) {
    link.take();
    updates.send_modify(|s| {
        s.generation = s.generation.wrapping_add(1);
        s.map = false;
        s.pbap = false;
        s.mns = false;
        s.gap = true;
    });
}
