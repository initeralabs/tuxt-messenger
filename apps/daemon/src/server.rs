// SPDX-License-Identifier: MPL-2.0

mod integration;
use crate::service::Service;
use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::{UnixListener, UnixStream},
    task::JoinSet,
    time::timeout,
};
use tuxt_client::{Error, Method, VERSION, read_request, write_response};

const STATUS: u8 = 16;
const READ: u8 = 1;
const SEND: u8 = 2;
const ADMIN: u8 = 4;
const WATCH: u8 = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Immediate,
    Offline,
    Delayed,
}

pub struct Policy {
    // A fresh operator process can admit one scoped GUI operation of one kind.
    operator: Option<(Operator, AtomicBool)>,
    cli: PathBuf,
    integration: Option<integration::Grant>,
    grants: AtomicU8,
    contact_refresh_used: Option<(bool, AtomicBool)>,
    validation_connect_used: Option<AtomicBool>,
    permission_only: bool,
    recovery_only: bool,
    gui_check: bool,
}

impl Policy {
    pub fn local(cli: PathBuf) -> Self {
        Self {
            operator: None,
            cli,
            integration: None,
            contact_refresh_used: None,
            validation_connect_used: None,
            permission_only: false,
            recovery_only: false,
            gui_check: false,
            grants: AtomicU8::new(STATUS | READ | SEND | ADMIN | WATCH),
        }
    }

    pub fn validation(cli: PathBuf) -> Self {
        Self {
            operator: None,
            cli,
            integration: None,
            grants: AtomicU8::new(STATUS | READ | ADMIN),
            contact_refresh_used: None,
            validation_connect_used: Some(AtomicBool::new(false)),
            permission_only: false,
            recovery_only: false,
            gui_check: false,
        }
    }

    pub fn gui_validation(cli: PathBuf) -> Self {
        Self {
            gui_check: true,
            grants: AtomicU8::new(STATUS | READ | ADMIN | WATCH),
            ..Self::validation(cli)
        }
    }

    pub fn contact_validation(cli: PathBuf, email: bool) -> Self {
        Self {
            contact_refresh_used: Some((email, AtomicBool::new(false))),
            ..Self::gui_validation(cli)
        }
    }

    pub fn operator_validation(cli: PathBuf, operation: Operator) -> Self {
        Self {
            operator: Some((operation, AtomicBool::new(false))),
            grants: AtomicU8::new(STATUS | READ | ADMIN | WATCH | SEND),
            ..Self::gui_validation(cli)
        }
    }

    pub fn permission_validation(cli: PathBuf) -> Self {
        Self {
            permission_only: true,
            ..Self::validation(cli)
        }
    }

    pub fn recovery_validation(cli: PathBuf) -> Self {
        Self {
            recovery_only: true,
            ..Self::validation(cli)
        }
    }

    // Consume the sole connection attempt even if the handshake fails.
    fn admit_method(&self, method: &Method) -> bool {
        let Some(used) = &self.validation_connect_used else {
            return true;
        };
        if self.permission_only {
            // No GUI, pairing, full connection, mailbox or submission operations.
            return match method {
                Method::Hello { version: 2 }
                | Method::Setup
                | Method::Status
                | Method::Devices
                | Method::Outbox { revision: 1, .. }
                | Method::Disconnect => true,
                Method::SaveDevice { .. } | Method::SelectDevice { revision: 0, .. } => {
                    !used.load(Ordering::Acquire)
                }
                Method::ResumePermissionSetup { revision: 1, .. } => {
                    !used.swap(true, Ordering::AcqRel)
                }
                _ => false,
            };
        }
        if let Some((email, refresh)) = &self.contact_refresh_used
            && matches!(
                (email, method),
                (false, Method::Contacts { refresh: true })
                    | (true, Method::RefreshContactsWithEmail { revision: 1 })
            )
        {
            return !refresh.swap(true, Ordering::AcqRel);
        }
        if let Some((operation, attempted)) = &self.operator {
            match method {
                Method::Draft { .. }
                | Method::UpdateDraft { .. }
                | Method::Receipt { .. }
                | Method::Messages { .. } => return true,
                Method::Connect if *operation == Operator::Offline => return false,
                Method::Connect
                    if *operation == Operator::Delayed && !attempted.load(Ordering::Acquire) =>
                {
                    return false;
                }
                Method::Cancel { .. } if *operation != Operator::Immediate => return true,
                Method::Queue {
                    consent: true,
                    revision: 1,
                    ..
                } if *operation != Operator::Immediate => {
                    return !attempted.swap(true, Ordering::AcqRel);
                }
                Method::SendScoped { revision: 1, .. } if *operation == Operator::Immediate => {
                    return !attempted.swap(true, Ordering::AcqRel);
                }
                _ => {}
            }
        }
        if self.gui_check
            && matches!(
                method,
                Method::History { .. }
                    | Method::WatchScoped { .. }
                    | Method::Contacts { refresh: false }
                    | Method::Drafts { .. }
                    | Method::Search { .. }
            )
        {
            return true;
        }
        if self.recovery_only {
            return matches!(
                method,
                Method::Hello { .. }
                    | Method::Status
                    | Method::Devices
                    | Method::Outbox { .. }
                    | Method::Disconnect
            );
        }
        match method {
            Method::Hello { .. }
            | Method::Setup
            | Method::Status
            | Method::Devices
            | Method::SaveDevice { .. }
            | Method::SelectDevice { .. }
            | Method::Outbox { .. }
            | Method::Disconnect => true,
            Method::Connect => !used.swap(true, Ordering::AcqRel),
            _ => false,
        }
    }

    pub fn with_integration(mut self, path: PathBuf) -> Self {
        self.integration = integration::Grant::load(path);
        self
    }

    #[cfg(test)]
    pub fn revoke(&self) {
        self.grants.store(0, Ordering::Release);
    }

    // A durable intent outlives its originating socket, but not a revoked grant.
    pub fn can_admin(&self) -> bool {
        self.grants.load(Ordering::Acquire) & ADMIN != 0
    }

    pub fn can_send(&self) -> bool {
        self.grants.load(Ordering::Acquire) & SEND != 0
    }

    pub(crate) fn releases_queue(&self, method: &Method) -> bool {
        matches!(self.operator, Some((Operator::Delayed, _))) && matches!(method, Method::Connect)
    }

    pub(crate) fn pairing_allowed(&self, stream: &UnixStream) -> bool {
        self.permits(stream, ADMIN, true, false) && self.validation_connect_used.is_none()
    }

    fn permits(&self, stream: &UnixStream, right: u8, scoped: bool, terminal: bool) -> bool {
        if self.grants.load(Ordering::Acquire) & right != right {
            return false;
        }
        let Ok(cred) = stream.peer_cred() else {
            return false;
        };
        if cred.uid() != rustix::process::getuid().as_raw() {
            return false;
        }
        let Some(pid) = cred.pid() else { return false };
        let Ok(peer) = fs::metadata(format!("/proc/{pid}/exe")) else {
            return false;
        };
        if self
            .integration
            .as_ref()
            .is_some_and(|grant| grant.permits(&peer, right))
        {
            return true;
        }
        self.authorized_sibling(&peer, cred.uid(), right, scoped, terminal)
    }

    #[cfg(test)]
    fn sibling(&self, peer: &fs::Metadata, uid: u32, right: u8, scoped: bool) -> bool {
        self.authorized_sibling(peer, uid, right, scoped, false)
    }

    fn authorized_sibling(
        &self,
        peer: &fs::Metadata,
        uid: u32,
        right: u8,
        scoped: bool,
        terminal: bool,
    ) -> bool {
        let matches = |path: &std::path::Path| {
            path.symlink_metadata().is_ok_and(|file| {
                file.is_file()
                    && (file.uid() == 0 || file.uid() == uid)
                    && file.mode() & 0o022 == 0
                    && file.dev() == peer.dev()
                    && file.ino() == peer.ino()
            })
        };
        (matches(&self.cli) && !(self.operator.is_some() && right == SEND))
            || (self.validation_connect_used.is_none()
                && scoped
                && terminal
                && matches(&self.cli.with_file_name("tuxt-tui")))
            || ((self.validation_connect_used.is_none() || self.gui_check)
                && scoped
                && right & !(STATUS | READ | WATCH | ADMIN | SEND) == 0
                && matches(&self.cli.with_file_name("tuxt-gui")))
    }
}

// Only the CLI needs compatibility with the original unscoped methods.
// The GUI always negotiates v2 and pins submissions and watches to selection.
fn gui_method(method: &Method) -> bool {
    !matches!(
        method,
        Method::Pair { .. }
            | Method::Send { .. }
            | Method::Watch { .. }
            | Method::Hello { version: 1 }
    )
}

// The shared ADMIN | READ mask also covers device management and desktop
// activation. Only grant the terminal the named RPCs it uses.
fn terminal_method(method: &Method) -> bool {
    matches!(
        method,
        Method::Hello { version: VERSION }
            | Method::Status
            | Method::History { .. }
            | Method::Search { .. }
            | Method::WatchScoped { .. }
            | Method::Draft { .. }
            | Method::UpdateDraft { .. }
            | Method::SendScoped { .. }
            | Method::Queue { .. }
            | Method::Receipt { .. }
            | Method::Cancel { .. }
    )
}

fn required(method: &Method) -> u8 {
    match method {
        Method::Desktop { .. } => READ | ADMIN,
        Method::Hello { .. } | Method::Status => STATUS,
        Method::Drafts { .. }
        | Method::Outbox { .. }
        | Method::Receipt { .. }
        | Method::Draft { .. }
        | Method::Devices => ADMIN | READ,
        Method::History { .. }
        | Method::Messages { .. }
        | Method::Conversations
        | Method::Search { .. }
        | Method::Contacts { refresh: false } => READ,
        Method::Contacts { refresh: true } | Method::RefreshContactsWithEmail { .. } => {
            ADMIN | READ
        }
        Method::ScanNext { .. }
        | Method::Discover { .. }
        | Method::ReleaseSetup { .. }
        | Method::ResumePermissionSetup { .. }
        | Method::PairNew { .. }
        | Method::PairInteractive { .. }
        | Method::ConfirmPair { .. }
        | Method::CancelPair { .. }
        | Method::Setup
        | Method::SaveDevice { .. }
        | Method::SelectDevice { .. }
        | Method::Unlock
        | Method::Pair { .. }
        | Method::Connect
        | Method::Disconnect => ADMIN,
        Method::UpdateDraft { .. } => READ | SEND,
        Method::Queue { .. }
        | Method::SendScoped { .. }
        | Method::Send { .. }
        | Method::Cancel { .. } => SEND,
        Method::WatchScoped { .. } | Method::Watch { .. } => READ | WATCH,
    }
}

async fn connection(
    mut stream: UnixStream,
    service: Arc<Service>,
    policy: Arc<Policy>,
    mut stop: tokio::sync::watch::Receiver<()>,
) {
    let mut session = crate::service::Session::default();
    loop {
        let request = tokio::select! {
            biased;
            _=stop.changed()=>break,
            result=timeout(Duration::from_secs(60),read_request(&mut stream))=>match result {
                Ok(Ok(request))=>request,
                _=>break,
            }
        };
        let right = required(&request.method);
        // Only the private runner's sibling CLI can release a delayed check.
        // The GUI may review/cancel the entry but cannot bring the route online.
        let release = policy.releases_queue(&request.method);
        let terminal = terminal_method(&request.method);
        let scoped = !release && gui_method(&request.method);
        let admitted = policy.permits(&stream, right, scoped, terminal)
            && policy.admit_method(&request.method);
        let submission = matches!(
            request.method,
            Method::Send { .. } | Method::SendScoped { .. } | Method::Queue { .. }
        );
        // Integrations can read basic status, but only a trusted admin
        // may learn which operation (including submission) was refused.
        let diagnostics = matches!(request.method, Method::Status)
            && admitted
            && policy.permits(&stream, ADMIN, scoped, false);
        let mut reply_id = Some(request.id);
        let mut result = if !admitted {
            Err(Error::Forbidden)
        } else {
            match request.method {
                Method::Hello { version }
                    if session.version == 0 && matches!(version, 1 | VERSION) =>
                {
                    service.hello(&mut session, version).await
                }
                Method::Hello { .. } => Err(Error::Version),
                _ if session.version == 0 => Err(Error::Version),
                method @ (Method::ScanNext { .. }
                | Method::ResumePermissionSetup { .. }
                | Method::WatchScoped { .. }) => {
                    // Dropping the SDK socket cancels a scan, setup handshake or scoped long poll.
                    let mut byte = [0];
                    tokio::select! {
                        biased;
                        _ = stop.changed() => break,
                        _ = tokio::io::AsyncReadExt::read(&mut stream, &mut byte) => break,
                        reply = service.handle(method, &policy, &mut session) => reply,
                    }
                }
                method @ (Method::PairInteractive { .. } | Method::PairNew { .. }) => {
                    let peer = crate::service::PairPeer {
                        stream: &mut stream,
                        policy: &policy,
                        id: &mut reply_id,
                        stop: &mut stop,
                    };
                    service.interactive(&mut session, method, peer).await
                }
                method => service.handle(method, &policy, &mut session).await,
            }
        };
        let Some(reply_id) = reply_id else { break };
        if release && result.is_ok() && policy.permits(&stream, right, scoped, terminal) {
            service.dispatch_queued(policy.clone()).await;
        }
        // A watch can block between admission and reply.
        if !policy.permits(&stream, right, scoped, terminal) {
            // An admitted submission may already be durable or written to the
            // phone. Withhold the receipt and let the SDK report uncertainty.
            if admitted && submission {
                break;
            }
            result = Err(Error::Forbidden);
        }
        if right == STATUS
            && let Ok(value) = &mut result
            && value.get("denial_stage").is_some()
            && !(diagnostics && policy.permits(&stream, ADMIN, scoped, false))
            && let Some(fields) = value.as_object_mut()
        {
            fields.remove("denial_stage");
        }
        let close = matches!(result, Err(Error::Forbidden | Error::Version));
        if !matches!(
            timeout(
                Duration::from_secs(5),
                write_response(&mut stream, reply_id, result)
            )
            .await,
            Ok(Ok(()))
        ) || close
        {
            break;
        }
    }
}

pub async fn serve(
    listener: &UnixListener,
    service: Arc<Service>,
    policy: Arc<Policy>,
    stop: impl Future<Output = io::Result<()>>,
) -> io::Result<()> {
    tokio::pin!(stop);
    let (shutdown, signal) = tokio::sync::watch::channel(());
    let mut handlers = JoinSet::new();
    let result = loop {
        tokio::select! {
            result=&mut stop => break result,
            Some(_) = handlers.join_next(), if !handlers.is_empty()=>(),
            incoming=listener.accept(), if handlers.len()<32 => {
                match incoming {
                    Ok((stream,_)) if policy.permits(&stream,STATUS,true,true) => {
                        handlers.spawn(connection(stream,service.clone(),policy.clone(),signal.clone()));
                    }
                    Ok(_)=>(),
                    Err(error)=>break Err(error)
                }
            }
        }
    };
    // Stop admitting requests. Let claimed submissions commit their outcomes.
    service.stop_admissions();
    drop(shutdown);
    while handlers.join_next().await.is_some() {}
    result
}

#[test]
fn validation_restricts_methods_and_never_retries() {
    let setup = Policy::permission_validation(PathBuf::new());
    assert!(!setup.can_send());
    assert!(!setup.admit_method(&Method::Connect));
    assert!(!setup.admit_method(&Method::ResumePermissionSetup {
        revision: 2,
        setup_id: String::new()
    }));
    assert!(!setup.admit_method(&Method::Contacts { refresh: false }));
    assert!(!setup.admit_method(&Method::Conversations));
    assert!(setup.admit_method(&Method::ResumePermissionSetup {
        revision: 1,
        setup_id: String::new()
    }));
    assert!(!setup.admit_method(&Method::Connect));
    assert!(setup.admit_method(&Method::Disconnect));
    let contacts = Policy::contact_validation(PathBuf::new(), false);
    let email = Policy::contact_validation(PathBuf::new(), true);
    let opt_in = Method::RefreshContactsWithEmail { revision: 1 };
    assert!(!contacts.admit_method(&opt_in));
    assert!(!email.admit_method(&Method::Contacts { refresh: true }));
    assert!(email.admit_method(&opt_in));
    assert!(!email.admit_method(&opt_in));
    assert!(!contacts.can_send());
    assert!(contacts.admit_method(&Method::Contacts { refresh: true }));
    assert!(!contacts.admit_method(&Method::Contacts { refresh: true }));
    assert!(contacts.admit_method(&Method::Contacts { refresh: false }));
    let immediate = Policy::operator_validation(PathBuf::new(), Operator::Immediate);
    let offline = Policy::operator_validation(PathBuf::new(), Operator::Offline);
    let delayed = Policy::operator_validation(PathBuf::new(), Operator::Delayed);
    assert!(!delayed.admit_method(&Method::Connect));
    assert!(!offline.admit_method(&Method::Connect));
    assert!(immediate.admit_method(&Method::Connect));
    assert!(!immediate.admit_method(&Method::Connect));
    let policy = Policy::validation(PathBuf::new());
    let gui = Policy::gui_validation(PathBuf::new());
    assert!(!gui.can_send());
    assert!(gui.admit_method(&Method::Connect));
    assert!(!gui.admit_method(&Method::Connect));
    assert!(!policy.can_send());
    for method in [
        Method::ScanNext { revision: 0 },
        Method::Discover { scan: true },
        Method::CancelPair { revision: 0 },
        Method::ResumePermissionSetup {
            revision: 1,
            setup_id: String::new(),
        },
        Method::ReleaseSetup {
            revision: 1,
            setup_id: String::new(),
        },
        Method::PairNew {
            setup_id: String::new(),
            locator: String::new(),
            revision: 0,
        },
        Method::PairInteractive {
            locator: String::new(),
            revision: 0,
        },
        Method::ConfirmPair {
            challenge: String::new(),
            revision: 0,
            approve: true,
        },
        Method::Pair {
            locator: String::new(),
        },
        Method::Unlock,
        Method::Contacts { refresh: true },
        Method::RefreshContactsWithEmail { revision: 1 },
        Method::Messages { address: None },
        Method::Queue {
            recipient: String::new(),
            text: String::new(),
            request_id: String::new(),
            revision: 1,
            consent: true,
        },
        Method::Send {
            recipient: String::new(),
            text: String::new(),
            request_id: String::new(),
        },
        Method::SendScoped {
            recipient: String::new(),
            text: String::new(),
            request_id: String::new(),
            revision: 1,
        },
    ] {
        assert!(!setup.admit_method(&method));
        if matches!(method, Method::Messages { .. }) {
            assert!(offline.admit_method(&method) && immediate.admit_method(&method));
            assert!(!policy.admit_method(&method) && !gui.admit_method(&method));
            continue;
        }
        assert_eq!(
            immediate.admit_method(&method),
            matches!(method, Method::SendScoped { .. })
        );
        assert_eq!(
            offline.admit_method(&method),
            matches!(method, Method::Queue { .. })
        );
        assert!(!immediate.admit_method(&method));
        assert!(!offline.admit_method(&method));
        assert_eq!(
            delayed.admit_method(&method),
            matches!(method, Method::Queue { .. })
        );
        assert!(!delayed.admit_method(&method));
        assert!(!policy.admit_method(&method));
        assert!(!gui.admit_method(&method));
    }
    assert!(delayed.admit_method(&Method::Connect));
    assert!(!delayed.admit_method(&Method::Connect));
    assert!(policy.admit_method(&Method::Connect));
    assert!(policy.admit_method(&Method::Disconnect));
    assert!(!policy.admit_method(&Method::Connect));
    let recovery = Policy::recovery_validation(PathBuf::new());
    assert!(!recovery.can_send());
    assert!(!recovery.admit_method(&Method::Connect));
    assert!(recovery.admit_method(&Method::Disconnect));
    assert!(!recovery.admit_method(&Method::SaveDevice {
        locator: String::new()
    }));
    let normal = Policy::local(PathBuf::new());
    assert!(normal.can_send());
    assert!(normal.admit_method(&Method::Connect));
    assert!(normal.admit_method(&Method::Connect));
}

#[test]
fn gui_requires_current_trusted_sibling_and_scoped_requests() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = crate::tests::dir();
    let cli = dir.path().join("tuxt");
    let gui = dir.path().join("tuxt-gui");
    let other = dir.path().join("other");
    fs::write(&cli, []).unwrap();
    fs::write(&other, []).unwrap();
    let peer = fs::metadata(&other).unwrap();
    let uid = peer.uid();
    let policy = Policy::local(cli.clone());
    assert!(policy.sibling(&fs::metadata(&cli).unwrap(), uid, SEND, false));
    assert!(!policy.sibling(&peer, uid, READ, true));
    symlink(&other, &gui).unwrap();
    assert!(!policy.sibling(&peer, uid, READ, true));
    fs::rename(&other, &gui).unwrap();
    fs::set_permissions(&gui, fs::Permissions::from_mode(0o775)).unwrap();
    assert!(!policy.sibling(&fs::metadata(&gui).unwrap(), uid, READ, true));
    fs::set_permissions(&gui, fs::Permissions::from_mode(0o755)).unwrap();
    let gui_peer = fs::metadata(&gui).unwrap();
    for mode in [Operator::Immediate, Operator::Offline, Operator::Delayed] {
        let operator = Policy::operator_validation(cli.clone(), mode);
        let release = operator.releases_queue(&Method::Connect);
        assert_eq!(release, mode == Operator::Delayed);
        assert_eq!(operator.sibling(&gui_peer, uid, ADMIN, !release), !release);
        assert!(operator.sibling(&fs::metadata(&cli).unwrap(), uid, ADMIN, !release));
        assert!(operator.sibling(&gui_peer, uid, SEND, true));
        assert!(!operator.sibling(&gui_peer, uid, SEND, false));
        assert!(!operator.sibling(&fs::metadata(&cli).unwrap(), uid, SEND, true));
        assert!(operator.sibling(&fs::metadata(&cli).unwrap(), uid, READ | SEND, true));
    }
    assert!(policy.sibling(&gui_peer, uid, READ | WATCH, true));
    assert!(policy.sibling(&gui_peer, uid, ADMIN | READ, true));
    assert!(policy.sibling(&gui_peer, uid, SEND, true));
    assert!(!policy.sibling(&gui_peer, uid, SEND, false));
    assert!(!gui_method(&Method::Hello { version: 1 }));
    assert!(!gui_method(&Method::Send {
        recipient: String::new(),
        text: String::new(),
        request_id: String::new()
    }));
    assert!(!gui_method(&Method::Watch { after: 0 }));
    assert!(gui_method(&Method::SendScoped {
        recipient: String::new(),
        text: String::new(),
        request_id: String::new(),
        revision: 1
    }));
    assert!(!policy.sibling(&gui_peer, uid, READ | WATCH, false));
    assert!(!Policy::validation(cli.clone()).sibling(&gui_peer, uid, STATUS, true));
    assert!(!Policy::recovery_validation(cli).sibling(&gui_peer, uid, STATUS, true));
    fs::rename(&gui, &other).unwrap();
    fs::write(&gui, []).unwrap();
    assert!(!policy.sibling(&gui_peer, uid, READ, true));
}

#[test]
fn terminal_sibling_grants_named_methods_only_outside_validation() {
    let dir = crate::tests::dir();
    let cli = dir.path().join("tuxt");
    let tui = dir.path().join("tuxt-tui");
    fs::write(&tui, []).unwrap();
    let peer = fs::metadata(&tui).unwrap();
    let policy = Policy::local(cli.clone());
    for (method, allowed) in [
        (Method::Status, true),
        (
            Method::WatchScoped {
                revision: 1,
                after: 0,
            },
            true,
        ),
        (
            Method::Draft {
                revision: 1,
                recipient: String::new(),
            },
            true,
        ),
        (
            Method::SendScoped {
                revision: 1,
                request_id: String::new(),
                recipient: String::new(),
                text: String::new(),
            },
            true,
        ),
        (Method::Watch { after: 0 }, false),
        (Method::Devices, false),
        (Method::Contacts { refresh: true }, false),
        (
            Method::Desktop {
                revision: 1,
                focus: None,
                mode: None,
            },
            false,
        ),
        (
            Method::Send {
                request_id: String::new(),
                recipient: String::new(),
                text: String::new(),
            },
            false,
        ),
        (Method::Connect, false),
    ] {
        let check = |p: &Policy| {
            p.authorized_sibling(
                &peer,
                peer.uid(),
                required(&method),
                gui_method(&method),
                terminal_method(&method),
            )
        };
        assert_eq!(check(&policy), allowed);
        assert!(!check(&Policy::gui_validation(cli.clone())));
    }
    fs::rename(&tui, dir.path().join("old")).unwrap();
    fs::write(&tui, []).unwrap();
    assert!(!policy.authorized_sibling(&peer, peer.uid(), READ, true, true));
}
