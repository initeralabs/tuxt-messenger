// SPDX-License-Identifier: MPL-2.0
use std::{fs::Permissions, os::unix::fs::PermissionsExt};
pub fn dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

use crate::{
    keys::Vault,
    paths::Instance,
    phone::Phone,
    server::{self, Policy},
    service::Service,
};
use async_trait::async_trait;
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Notify, mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};
use tuxt_bluetooth::{Event, Outcome, Status};
use tuxt_client::{Client, Error, Method};
use tuxt_core::{Evidence, Observation, Uuid};
use tuxt_storage::{Contact, Key, Mode, Route, SendRequest};
use zeroize::Zeroizing;

#[derive(Default)]
pub(crate) struct Fake {
    key: Mutex<Option<Zeroizing<[u8; 32]>>>,
    checks: AtomicUsize,
    slow_checks: AtomicBool,
    fetching: Notify,
    active_checks: AtomicUsize,
    peak_checks: AtomicUsize,
    locked: AtomicBool,
    status: Mutex<Status>,
    setups: AtomicUsize,
    connects: AtomicUsize,
    refuse_connection: AtomicBool,
    opening_denial: Mutex<Option<tuxt_bluetooth::Denial>>,
    wait_for_agent: AtomicBool,
    hold_after_bond: AtomicBool,
    agent_started: Notify,
    candidate: Option<String>,
    paired_hint: Option<(String, String)>,
    discoveries: AtomicUsize,
    submissions: AtomicUsize,
    attempts: AtomicUsize,
    uncertain: AtomicBool,
    pause: AtomicBool,
    lock_before_write: AtomicBool,
    deny_map_on_fetch: AtomicBool,
    deny_listing_after_connect: AtomicBool,
    listing_pending: AtomicBool,
    deny_put: AtomicBool,
    deny_return_to_inbox: AtomicBool,
    before_guard: Option<Arc<Notify>>,
    written: Notify,
    resume: Notify,
}

#[async_trait]
impl Vault for Fake {
    async fn fetch(&self, mode: Mode, _interactive: bool) -> tuxt_storage::Result<Key> {
        if matches!(mode, Mode::Existing) {
            self.checks.fetch_add(1, Ordering::SeqCst);
            if self.slow_checks.load(Ordering::Acquire) {
                self.fetching.notify_one();
                tokio::time::sleep(Duration::from_secs(7)).await;
            }
            let active = self.active_checks.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak_checks.fetch_max(active, Ordering::SeqCst);
            tokio::task::yield_now().await;
            self.active_checks.fetch_sub(1, Ordering::SeqCst);
        }
        if self.locked.load(Ordering::Acquire) {
            return Err(tuxt_storage::Error::Locked);
        }
        if self.deny_map_on_fetch.swap(false, Ordering::AcqRel) {
            let mut status = self.status.lock().unwrap();
            status.map = false;
            status.permission_required = true;
        }
        if self.listing_pending.swap(false, Ordering::AcqRel) {
            let mut status = self.status.lock().unwrap();
            status.map = false;
            status.deny(tuxt_bluetooth::Denial::Listing);
        }
        let mut key = self.key.lock().unwrap();
        if mode == Mode::Create {
            assert!(key.is_none());
            let mut secret = Zeroizing::new([0; 32]);
            getrandom::fill(secret.as_mut()).unwrap();
            *key = Some(secret);
        }
        key.clone().map(Key).ok_or(tuxt_storage::Error::MissingKey)
    }
}

#[async_trait]
impl Phone for Fake {
    fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }
    async fn scan_live(
        &self,
        updates: tokio::sync::mpsc::Sender<tuxt_bluetooth::Discovery>,
    ) -> Result<(), Error> {
        updates
            .send(self.discover(false).await?)
            .await
            .map_err(|_| Error::Offline)?;
        self.resume.notified().await;
        updates
            .send(self.discover(true).await?)
            .await
            .map_err(|_| Error::Offline)
    }
    async fn discover(&self, scan: bool) -> Result<tuxt_bluetooth::Discovery, Error> {
        self.discoveries.fetch_add(1, Ordering::SeqCst);
        let (locator, name) = self
            .paired_hint
            .clone()
            .unwrap_or_else(|| (token(), token()));
        let mut candidates = vec![tuxt_bluetooth::Candidate {
            locator,
            name,
            paired: true,
            signal: false,
            phone_class: false,
        }];
        if scan && let Some(locator) = self.candidate.clone() {
            candidates.push(tuxt_bluetooth::Candidate {
                locator,
                name: token(),
                paired: false,
                signal: true,
                phone_class: true,
            });
        }
        Ok(tuxt_bluetooth::Discovery {
            devices: candidates,
            incomplete: scan,
        })
    }
    async fn connect(&self, route: &Route, pair: bool) -> Result<(), Error> {
        if pair && self.wait_for_agent.load(Ordering::Acquire) {
            self.agent_started.notify_one();
            self.resume.notified().await;
        }
        self.connects.fetch_add(1, Ordering::SeqCst);
        if self.refuse_connection.load(Ordering::Acquire) {
            return Err(Error::Offline);
        }
        let mut s = self.status.lock().unwrap();
        if pair {
            assert!(!s.map);
        }
        *s = Status::default();
        s.scope = Some(route.scope);
        s.paired = true;
        if let Some(reason) = self.opening_denial.lock().unwrap().take() {
            s.deny(reason);
            return Err(Error::Offline);
        }
        s.map = true;
        if self
            .deny_listing_after_connect
            .swap(false, Ordering::AcqRel)
        {
            // Connect acknowledges MAP before the first inbox scan completes.
            self.listing_pending.store(true, Ordering::Release);
        }
        Ok(())
    }
    async fn interactive(
        &self,
        route: &Route,
        prompt: tuxt_bluetooth::Prompt,
        new_only: bool,
    ) -> Result<tuxt_bluetooth::PairOutcome, Error> {
        if self.wait_for_agent.load(Ordering::Acquire) {
            let (answer, decision) = oneshot::channel();
            prompt
                .send(tuxt_bluetooth::Confirmation { passkey: 7, answer })
                .map_err(|_| Error::Offline)?;
            if decision.await != Ok(true) {
                return Err(Error::Offline);
            }
        }
        if self.hold_after_bond.load(Ordering::Acquire) {
            self.status.lock().unwrap().paired = true;
            self.agent_started.notify_one();
            self.resume.notified().await;
        }
        if self.wait_for_agent.load(Ordering::Acquire) {
            let mut status = self.status.lock().unwrap();
            *status = Status::default();
            status.paired = true;
            status.scope = Some(route.scope);
            return Ok(tuxt_bluetooth::PairOutcome::PairedPaused);
        }
        if new_only {
            return Err(Error::Offline);
        }
        self.connect(route, false).await?;
        Ok(tuxt_bluetooth::PairOutcome::Connected)
    }
    async fn permission_setup(&self, route: &Route) -> Result<(), Error> {
        self.setups.fetch_add(1, Ordering::SeqCst);
        if self.wait_for_agent.load(Ordering::Acquire) {
            self.agent_started.notify_one();
            self.resume.notified().await;
        }
        let mut status = self.status.lock().unwrap();
        assert!(!status.map);
        *status = Status::default();
        status.scope = Some(route.scope);
        status.paired = true;
        if let Some(reason) = self.opening_denial.lock().unwrap().take() {
            status.deny(reason);
            return Err(Error::Offline);
        }
        Ok(())
    }
    async fn recover(&self, route: &Route) -> Result<(), Error> {
        self.connect(route, false).await
    }
    async fn disconnect(&self) -> Result<(), Error> {
        let mut status = self.status.lock().unwrap();
        // Match the provider's scoped denial across link cleanup.
        if status.permission_required {
            status.map = false;
            status.mns = false;
        } else {
            *status = Status::default();
        }
        Ok(())
    }
    async fn contacts(&self, include_email: bool) -> Result<Vec<Contact>, Error> {
        if include_email {
            return Ok(vec![Contact {
                name: token(),
                address: "test@example.invalid".into(),
            }]);
        }
        Ok(vec![Contact {
            name: token(),
            address: token(),
        }])
    }
    async fn submit(&self, request: SendRequest, guard: tuxt_bluetooth::DispatchGuard) -> Outcome {
        self.submissions.fetch_add(1, Ordering::SeqCst);
        assert!(self.status().scope == Some(request.scope));
        if self.lock_before_write.load(Ordering::Acquire) {
            self.locked.store(true, Ordering::Release);
        }
        if let Some(ready) = &self.before_guard {
            ready.notify_one();
            self.resume.notified().await;
        }
        if !guard.await {
            return Outcome::Failed;
        }
        self.attempts.fetch_add(1, Ordering::SeqCst);
        self.written.notify_one();
        if self.pause.load(Ordering::Acquire) {
            self.resume.notified().await;
        }
        let denied_put = self.deny_put.swap(false, Ordering::AcqRel);
        if denied_put || self.deny_return_to_inbox.swap(false, Ordering::AcqRel) {
            let mut status = self.status.lock().unwrap();
            status.map = false;
            status.permission_required = true;
        }
        if denied_put {
            Outcome::Failed
        } else if self.uncertain.load(Ordering::Acquire) {
            Outcome::Unknown
        } else {
            Outcome::Accepted
        }
    }
}

fn token() -> String {
    Uuid::now_v7().to_string()
}

fn send(request_id: &str, body: &str) -> Method {
    Method::Send {
        request_id: request_id.into(),
        recipient: format!("{}@example.invalid", request_id),
        text: body.into(),
    }
}

struct Harness {
    service: Arc<Service>,
    policy: Arc<Policy>,
    stop: oneshot::Sender<()>,
    run: JoinHandle<()>,
}

impl Harness {
    async fn start(base: &Path, fake: Arc<Fake>) -> (Self, Client, Client) {
        let instance = Instance::bind(base, base).unwrap();
        let service = Arc::new(Service::new(instance.data.clone(), fake.clone(), fake));
        let policy = Arc::new(Policy::local(std::env::current_exe().unwrap()));
        let (stop, until) = oneshot::channel();
        let api = service.clone();
        let grants = policy.clone();
        let run = tokio::spawn(async move {
            server::serve(&instance.listener, api.clone(), grants, async move {
                let _ = until.await;
                Ok(())
            })
            .await
            .unwrap();
            api.shutdown().await.unwrap();
        });
        let socket = base.join("tuxt/tuxt.sock");
        let a = Client::connect(&socket).await.unwrap();
        let b = Client::connect(&socket).await.unwrap();
        (
            Self {
                service,
                policy,
                stop,
                run,
            },
            a,
            b,
        )
    }

    async fn stop(self) {
        self.stop.send(()).unwrap();
        timeout(Duration::from_secs(5), self.run)
            .await
            .unwrap()
            .unwrap();
    }
}

async fn setup(client: &mut Client) {
    client.call(Method::Setup).await.unwrap();
    client
        .call(Method::Pair { locator: token() })
        .await
        .unwrap();
}

#[tokio::test]
async fn two_clients_restart_offline_replay_and_cached_search() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut first, mut second) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut first).await;
    let contacts = first
        .call(Method::Contacts { refresh: true })
        .await
        .unwrap();
    let id = token();
    let text = token();
    let (result, watch) = tokio::join!(
        first.call(send(&id, &text)),
        second.call(Method::Watch { after: 0 })
    );
    let sent = result.unwrap();
    assert!(sent["status"] == "accepted" && sent["message_id"] == watch.unwrap()["message_id"]);
    let (a, b) = tokio::join!(
        first.call(Method::Messages { address: None }),
        second.call(Method::Conversations)
    );
    let snapshot = a.unwrap();
    assert!(
        snapshot == b.unwrap()
            && snapshot["sequence"] == 3
            && snapshot["rows"][0]["status"] == "accepted"
    );
    server.stop().await;
    let (server, mut first, mut second) = Harness::start(base.path(), fake.clone()).await;
    server.service.open(Mode::Existing, false).await.unwrap();
    assert!(
        first
            .call(Method::Search {
                query: text.clone()
            })
            .await
            .unwrap()
            == snapshot
    );
    assert!(
        first
            .call(Method::Contacts { refresh: false })
            .await
            .unwrap()
            == contacts
    );
    assert!(second.call(send(&id, &text)).await.unwrap() == sent);
    assert!(matches!(
        second.call(send(&id, &token())).await,
        Err(Error::Conflict)
    ));
    assert!(matches!(
        second.call(send(&token(), &text)).await,
        Err(Error::Offline)
    ));
    assert!(matches!(
        first.call(Method::Watch { after: 4 }).await,
        Err(Error::Expired)
    ));
    assert_eq!(fake.attempts.load(Ordering::SeqCst), 1);
    server.stop().await;
}

#[tokio::test]
async fn overlapping_clients_each_revalidate_the_vault_in_turn() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let before = fake.checks.load(Ordering::SeqCst);
    let read = || async {
        server
            .service
            .handle(
                Method::Status,
                &server.policy,
                &mut crate::service::Session::default(),
            )
            .await
            .unwrap()
    };
    let (a, b) = tokio::join!(read(), read());
    assert!(a["locked"] == false && b["locked"] == false);
    assert_eq!(fake.checks.load(Ordering::SeqCst), before + 2);
    assert_eq!(fake.peak_checks.load(Ordering::SeqCst), 1);
    server.stop().await;
}

#[tokio::test]
async fn queued_vault_deadline_bounds_shutdown_and_pre_put_guard() {
    for dispatch in [false, true] {
        let base = dir();
        let ready = Arc::new(Notify::new());
        let fake = Arc::new(Fake {
            before_guard: Some(ready.clone()),
            ..Fake::default()
        });
        let (server, mut first, mut second) = Harness::start(base.path(), fake.clone()).await;
        setup(&mut first).await;
        let start = Arc::new(Notify::new());
        let gate = start.clone();
        let queued = tokio::spawn(async move {
            if dispatch {
                second.call(send(&token(), &token())).await
            } else {
                gate.notified().await;
                second.call(Method::Status).await
            }
        });
        if dispatch {
            timeout(Duration::from_secs(5), ready.notified())
                .await
                .unwrap();
        }
        fake.slow_checks.store(true, Ordering::Release);
        let leader = tokio::spawn(async move { first.call(Method::Status).await });
        timeout(Duration::from_secs(5), fake.fetching.notified())
            .await
            .unwrap();
        // Both clients have negotiated. Queue the status request or final
        // write guard behind a seven-second lookup, then drain the server.
        tokio::time::pause();
        start.notify_one();
        fake.resume.notify_one();
        timeout(Duration::from_secs(9), fake.fetching.notified())
            .await
            .unwrap();
        let mut stop = Some(server.stop);
        if !dispatch {
            stop.take().unwrap().send(()).unwrap();
        }
        tokio::time::advance(Duration::from_secs(4)).await;
        tokio::time::resume();
        let result = timeout(Duration::from_secs(2), queued)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(leader.await.unwrap().unwrap()["locked"], false);
        if dispatch {
            assert_eq!(result["status"], "failed");
            assert_eq!(fake.attempts.load(Ordering::SeqCst), 0);
            stop.take().unwrap().send(()).unwrap();
        } else {
            assert_eq!(result["locked"], true);
        }
        timeout(Duration::from_secs(2), server.run)
            .await
            .unwrap()
            .unwrap();
    }
}

#[tokio::test]
async fn locked_or_replaced_secret_blocks_reads_and_submission() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    fake.locked.store(true, Ordering::Release);
    assert!(matches!(
        client.call(Method::Setup).await,
        Err(Error::Locked)
    ));
    assert!(!base.path().join("tuxt/history.db").exists());
    fake.locked.store(false, Ordering::Release);
    setup(&mut client).await;
    let mut group = send(&token(), &token());
    if let Method::Send { recipient, .. } = &mut group {
        recipient.push(',');
        recipient.push_str(&token());
    }
    assert!(matches!(client.call(group).await, Err(Error::Invalid)));
    fake.key.lock().unwrap().as_mut().unwrap()[0] ^= 1;
    assert!(matches!(
        client.call(send(&token(), &token())).await,
        Err(Error::Locked)
    ));
    fake.key.lock().unwrap().as_mut().unwrap()[0] ^= 1;
    assert!(matches!(
        client.call(Method::Conversations).await,
        Err(Error::Locked)
    ));
    client.call(Method::Unlock).await.unwrap();
    client.call(Method::Connect).await.unwrap();
    fake.locked.store(true, Ordering::Release);
    assert!(matches!(
        client.call(send(&token(), &token())).await,
        Err(Error::Locked)
    ));
    assert_eq!(fake.attempts.load(Ordering::SeqCst), 0);
    server.stop().await;
}

#[tokio::test]
async fn lost_client_response_and_lost_ack_never_repeat_the_write() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, mut other) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    fake.uncertain.store(true, Ordering::Release);
    fake.pause.store(true, Ordering::Release);
    let id = token();
    let text = token();
    let request = send(&id, &text);
    let caller = tokio::spawn(async move { client.call(request).await });
    timeout(Duration::from_secs(5), fake.written.notified())
        .await
        .unwrap();
    caller.abort();
    let _ = caller.await;
    let claim = other.call(send(&id, &text)).await.unwrap();
    assert!(claim["status"] == "submitting");
    fake.resume.notify_one();
    let event = other.call(Method::Watch { after: 2 }).await.unwrap();
    assert!(event["sequence"] == 3);
    server.stop().await;
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    server.service.open(Mode::Existing, false).await.unwrap();
    let replay = client.call(send(&id, &text)).await.unwrap();
    assert!(replay["status"] == "unknown" && replay["message_id"] == claim["message_id"]);
    assert_eq!(fake.attempts.load(Ordering::SeqCst), 1);
    server.stop().await;
}

pub(crate) fn incoming(fake: &Fake) -> Observation {
    Observation {
        scope: fake.status().scope.unwrap(),
        external_id: token().into_bytes(),
        checkpoint: 1,
        evidence: Evidence {
            suspected_group: false,
            body: token(),
            sender: Some(token()),
            alternate_sender: None,
            service: tuxt_core::Service::Unknown,
            source_ms: None,
            observed_ms: 1,
        },
    }
}

#[tokio::test]
async fn received_message_survives_restart_and_reconnect_scan_without_duplicate_event() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut first, mut second) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut first).await;
    let mut observation = incoming(&fake);
    let inject = |server: Arc<Service>, observation| async move {
        let (tx, rx) = mpsc::channel(1);
        tx.send(Event::Observation {
            live: false,
            generation: 0,
            observation,
        })
        .await
        .unwrap();
        drop(tx);
        server.receive(rx).await;
    };
    let (event, ()) = tokio::join!(
        first.call(Method::Watch { after: 0 }),
        inject(server.service.clone(), observation.clone())
    );
    let event = event.unwrap();
    let (a, b) = tokio::join!(
        first.call(Method::Messages { address: None }),
        second.call(Method::Conversations)
    );
    let snapshot = a.unwrap();
    let row = &snapshot["rows"][0];
    assert!(snapshot == b.unwrap() && snapshot["sequence"] == 1);
    assert!(event["sequence"] == 1 && event["message_id"] == row["message_id"]);
    assert!(row["text"] == observation.evidence.body && row["status"] == "received");
    server.stop().await;

    let (server, mut first, mut second) = Harness::start(base.path(), fake.clone()).await;
    server.service.open(Mode::Existing, false).await.unwrap();
    let cached = first
        .call(Method::Search {
            query: observation.evidence.body.clone(),
        })
        .await
        .unwrap();
    assert!(cached == snapshot);
    second.call(Method::Connect).await.unwrap();
    observation.checkpoint += 1;
    observation.evidence.observed_ms += 1;
    inject(server.service.clone(), observation).await;
    assert!(
        first
            .call(Method::Messages { address: None })
            .await
            .unwrap()
            == snapshot
    );
    assert!(second.call(Method::Status).await.unwrap()["sequence"] == 1);
    assert_eq!(fake.attempts.load(Ordering::SeqCst), 0);
    server.stop().await;
}

#[tokio::test]
async fn stale_observations_and_revoked_watch_access() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, mut watcher) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let (tx, rx) = mpsc::channel(2);
    let observation = incoming(&fake);
    tx.send(Event::Observation {
        live: false,
        generation: 1,
        observation: observation.clone(),
    })
    .await
    .unwrap();
    drop(tx);
    server.service.receive(rx).await;
    assert!(client.call(Method::Status).await.unwrap()["sequence"] == 0);
    let watch = tokio::spawn(async move { watcher.call(Method::Watch { after: 0 }).await });
    tokio::task::yield_now().await;
    server.policy.revoke();
    let (tx, rx) = mpsc::channel(1);
    tx.send(Event::Observation {
        live: false,
        generation: 0,
        observation,
    })
    .await
    .unwrap();
    drop(tx);
    server.service.receive(rx).await;
    assert!(matches!(watch.await.unwrap(), Err(Error::Forbidden)));
    assert!(
        server
            .service
            .handle(
                Method::Status,
                &server.policy,
                &mut crate::service::Session::default()
            )
            .await
            .unwrap()["sequence"]
            == 1
    );
    server.stop().await;
}

#[tokio::test]
async fn lock_after_claim_prevents_external_write() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    fake.lock_before_write.store(true, Ordering::Release);
    let request = token();
    let text = token();
    let result = client.call(send(&request, &text)).await.unwrap();
    assert!(result["status"] == "failed");
    fake.locked.store(false, Ordering::Release);
    client.call(Method::Unlock).await.unwrap();
    assert!(client.call(send(&request, &text)).await.unwrap() == result);
    assert_eq!(fake.attempts.load(Ordering::SeqCst), 0);
    server.stop().await;
}

#[tokio::test]
async fn revocation_after_claim_prevents_the_external_write() {
    let base = dir();
    let ready = Arc::new(Notify::new());
    let fake = Arc::new(Fake {
        before_guard: Some(ready.clone()),
        ..Fake::default()
    });
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let id = token();
    let text = token();
    let request = send(&id, &text);
    let caller = tokio::spawn(async move { client.call(request).await });
    timeout(Duration::from_secs(5), ready.notified())
        .await
        .unwrap();
    server.policy.revoke();
    fake.resume.notify_one();
    assert!(matches!(caller.await.unwrap(), Err(Error::Uncertain)));
    server.stop().await;

    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    server.service.open(Mode::Existing, false).await.unwrap();
    let receipt = client.call(send(&id, &text)).await.unwrap();
    assert!(receipt["status"] == "failed");
    assert_eq!(fake.attempts.load(Ordering::SeqCst), 0);
    server.stop().await;
}

#[tokio::test]
async fn revocation_after_write_withholds_receipt_without_implying_rejection() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let id = token();
    let text = token();
    fake.pause.store(true, Ordering::Release);
    let request = send(&id, &text);
    let caller = tokio::spawn(async move { client.call(request).await });
    timeout(Duration::from_secs(5), fake.written.notified())
        .await
        .unwrap();
    server.policy.revoke();
    fake.pause.store(false, Ordering::Release);
    fake.resume.notify_one();
    assert!(matches!(caller.await.unwrap(), Err(Error::Uncertain)));
    server.stop().await;

    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    server.service.open(Mode::Existing, false).await.unwrap();
    let receipt = client.call(send(&id, &text)).await.unwrap();
    assert!(receipt["status"] == "accepted");
    assert_eq!(fake.attempts.load(Ordering::SeqCst), 1);
    server.stop().await;
}

#[tokio::test]
async fn denial_during_key_check_drops_stale_observation_and_pauses_recovery() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let (tx, rx) = mpsc::channel(1);
    tx.send(Event::Observation {
        live: false,
        generation: fake.status().generation(),
        observation: incoming(&fake),
    })
    .await
    .unwrap();
    drop(tx);
    fake.deny_map_on_fetch.store(true, Ordering::Release);
    server.service.receive(rx).await;
    let status = client.call(Method::Status).await.unwrap();
    assert!(status["sequence"] == 0 && status["map"] == false);
    assert!(status["permission_required"] == true);
    assert!(!server.service.recovery_tick().await);
    assert!(client.call(Method::Status).await.unwrap()["paused"] == true);
    assert_eq!(fake.connects.load(Ordering::SeqCst), 1);
    server.stop().await;
}

#[tokio::test]
async fn cancellation_while_another_send_owns_the_session_wins_before_claim() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut first, mut second) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut first).await;
    let mut observer = Client::connect(base.path().join("tuxt/tuxt.sock"))
        .await
        .unwrap();
    fake.pause.store(true, Ordering::Release);
    let active = tokio::spawn(async move { first.call(send(&token(), &token())).await });
    timeout(Duration::from_secs(5), fake.written.notified())
        .await
        .unwrap();
    let id = token();
    let text = token();
    let request = send(&id, &text);
    let pending = tokio::spawn(async move { second.call(request).await });
    let event = observer.call(Method::Watch { after: 2 }).await.unwrap();
    let cancelled = observer
        .call(Method::Cancel {
            message_id: event["message_id"].as_str().unwrap().to_owned(),
        })
        .await
        .unwrap();
    assert!(cancelled["status"] == "cancelled");
    fake.pause.store(false, Ordering::Release);
    fake.resume.notify_one();
    assert!(active.await.unwrap().unwrap()["status"] == "accepted");
    assert!(pending.await.unwrap().unwrap() == cancelled);
    assert!(observer.call(send(&id, &text)).await.unwrap() == cancelled);
    assert_eq!(fake.attempts.load(Ordering::SeqCst), 1);
    server.stop().await;
}

#[tokio::test]
async fn recovered_intents_never_reach_provider_even_on_connected_replay() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut client).await;
    let scope = fake.status().scope.unwrap();
    server.stop().await;

    // Leave one unclaimed intent and one interrupted claim in the encrypted store.
    let instance = Instance::bind(base.path(), base.path()).unwrap();
    let (tag, _receiver) = oneshot::channel();
    let source = crate::keys::Source {
        vault: fake.clone(),
        runtime: tokio::runtime::Handle::current(),
        interactive: false,
        tag,
    };
    let store = tuxt_storage::Store::open(instance.data.clone(), Mode::Existing, source)
        .await
        .unwrap();
    let mut cases = Vec::new();
    for status in ["failed", "unknown"] {
        let id = token();
        let body = token();
        let (receipt, fresh) = store
            .prepare(SendRequest {
                caller: "local-cli".into(),
                request_id: id.clone(),
                scope,
                recipient: format!("{id}@example.invalid"),
                body: body.clone(),
            })
            .await
            .unwrap();
        assert!(fresh);
        if status == "unknown" {
            assert!(store.claim(receipt.id, scope).await.unwrap());
        }
        cases.push((id, body, status, receipt.id));
    }
    store.close().await.unwrap();
    drop(instance);

    let (server, mut client, _) = Harness::start(base.path(), fake.clone()).await;
    server.service.open(Mode::Existing, false).await.unwrap();
    for connected in [false, true] {
        if connected {
            client.call(Method::Connect).await.unwrap();
        }
        for (id, body, status, message) in &cases {
            let result = client.call(send(id, body)).await.unwrap();
            assert!(result["status"] == *status && result["message_id"] == message.0.to_string());
        }
    }
    server.stop().await;
    assert_eq!(fake.submissions.load(Ordering::SeqCst), 0);
}

mod devices;

#[tokio::test]
async fn unlock_rechecks_the_selection_before_publishing_reopened_history() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake).await;
    setup(&mut client).await;
    let socket = base.path().join("tuxt/tuxt.sock");
    let mut pinned = Client::connect(&socket).await.unwrap();
    let locator = Uuid::now_v7().as_bytes()[10..]
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    let saved = client.call(Method::SaveDevice { locator }).await.unwrap();
    client
        .call(Method::SelectDevice {
            device_id: saved["device_id"].as_str().unwrap().to_owned(),
            revision: 1,
        })
        .await
        .unwrap();

    // Simulate the monitor closing the store while keeping sockets alive.
    server.service.shutdown().await.unwrap();
    let mut fresh = Client::connect(&socket).await.unwrap();
    assert!(matches!(
        pinned.call(Method::Unlock).await,
        Err(Error::Expired)
    ));
    assert!(fresh.call(Method::Status).await.unwrap()["locked"] == true);
    let mut legacy = crate::service::Session::default();
    server.service.hello(&mut legacy, 1).await.unwrap();
    assert!(matches!(
        server
            .service
            .handle(Method::Unlock, &server.policy, &mut legacy)
            .await,
        Err(Error::Version)
    ));
    assert!(fresh.call(Method::Status).await.unwrap()["locked"] == true);
    fresh.call(Method::Unlock).await.unwrap();
    assert!(fresh.call(Method::Devices).await.unwrap()["revision"] == 2);
    fresh.call(Method::Unlock).await.unwrap();
    server.stop().await;
}

#[tokio::test]
async fn validation_compares_observed_ids_across_encrypted_restart() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let policy = Arc::new(Policy::validation(std::env::current_exe().unwrap()));
    let mut prior = None;
    let locator = Uuid::now_v7().as_bytes()[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":");
    for mode in [Mode::Create, Mode::Existing] {
        let service =
            Arc::new(Service::new(base.path().to_owned(), fake.clone(), fake.clone()).validation());
        service.open(mode, false).await.unwrap();
        let mut session = crate::service::Session::default();
        service.hello(&mut session, 2).await.unwrap();
        if mode == Mode::Create {
            let saved = service
                .handle(
                    Method::SaveDevice {
                        locator: locator.clone(),
                    },
                    &policy,
                    &mut session,
                )
                .await
                .unwrap();
            service
                .handle(
                    Method::SelectDevice {
                        device_id: saved["device_id"].as_str().unwrap().into(),
                        revision: 0,
                    },
                    &policy,
                    &mut session,
                )
                .await
                .unwrap();
        }
        let before = service
            .handle(Method::Status, &policy, &mut session)
            .await
            .unwrap();
        assert!(before["paused"] == true && before["validation"]["observed"] == false);
        service
            .handle(Method::Connect, &policy, &mut session)
            .await
            .unwrap();
        service
            .check_recovery_target(locator.as_bytes())
            .await
            .unwrap();
        assert!(service.check_recovery_target(b"wrong").await.is_err());
        let observation = prior
            .as_ref()
            .map(|(_, obs): &(serde_json::Value, Observation)| obs.clone())
            .unwrap_or_else(|| incoming(&fake));
        let (tx, rx) = mpsc::channel(1);
        tx.send(Event::Observation {
            generation: 0,
            live: false,
            observation: observation.clone(),
        })
        .await
        .unwrap();
        drop(tx);
        service.receive(rx).await;
        service
            .handle(Method::Disconnect, &policy, &mut session)
            .await
            .unwrap();
        assert!(
            service
                .check_recovery_target(locator.as_bytes())
                .await
                .is_err()
        );
        let after = service
            .handle(Method::Status, &policy, &mut session)
            .await
            .unwrap();
        assert!(after["validation"]["matched"] == true);
        if let Some((first, _)) = &prior {
            assert!(before["validation"]["identity"] == first["validation"]["identity"]);
            assert!(before["sequence"] == first["sequence"] && after == *first);
        } else {
            assert!(before["validation"]["empty"] == true);
            prior = Some((after, observation));
        }
        service.shutdown().await.unwrap();
    }
    assert_eq!(fake.attempts.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn desktop_disconnect_preserves_background_receive_and_rejects_stale_preferences() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut desktop, mut reader) = Harness::start(base.path(), fake.clone()).await;
    setup(&mut desktop).await;
    let revision = desktop.call(Method::Status).await.unwrap()["revision"]
        .as_i64()
        .unwrap();
    let observation = incoming(&fake);
    let sync = |revision, mode: &str| Method::Desktop {
        revision,
        focus: observation.evidence.sender.clone(),
        mode: Some(mode.into()),
    };
    let saved = desktop.call(sync(revision, "off")).await.unwrap();
    assert!(saved["mode"] == "off" && saved["activation"].is_null());
    assert!(matches!(
        desktop.call(sync(revision + 1, "full")).await,
        Err(Error::Expired)
    ));
    drop(desktop);
    let (tx, rx) = mpsc::channel(1);
    tx.send(Event::Observation {
        live: true,
        generation: 0,
        observation,
    })
    .await
    .unwrap();
    drop(tx);
    server.service.receive(rx).await;
    let snapshot = reader.call(Method::Conversations).await.unwrap();
    assert!(snapshot["rows"][0]["status"] == "received");
    let settings = reader
        .call(Method::Desktop {
            revision,
            focus: None,
            mode: None,
        })
        .await
        .unwrap();
    assert!(settings["mode"] == "off" && settings["activation"].is_null());
    assert_eq!(fake.attempts.load(Ordering::SeqCst), 0);
    server.stop().await;
}

#[tokio::test]
async fn email_refresh_is_scoped_and_phone_only_replaces_it() {
    let base = dir();
    let fake = Arc::new(Fake::default());
    let (server, mut client, _) = Harness::start(base.path(), fake).await;
    setup(&mut client).await;
    let revision = client.call(Method::Status).await.unwrap()["revision"]
        .as_i64()
        .unwrap();
    assert_eq!(
        client
            .call(Method::RefreshContactsWithEmail {
                revision: revision + 1
            })
            .await,
        Err(Error::Expired)
    );
    let page = client
        .call(Method::RefreshContactsWithEmail { revision })
        .await
        .unwrap();
    assert!(page["contacts"][0]["address"] == "test@example.invalid");
    let default = client
        .call(Method::Contacts { refresh: true })
        .await
        .unwrap();
    assert!(default["contacts"][0]["address"] != "test@example.invalid");
    drop(client);
    server.stop().await;
}
