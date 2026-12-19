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

pub struct Policy {
    cli: PathBuf,
    integration: Option<integration::Grant>,
    grants: AtomicU8,
    validation_connect_used: Option<AtomicBool>,
    recovery_only: bool,
    gui_check: bool,
}

impl Policy {
    pub fn local(cli: PathBuf) -> Self {
        Self {
            cli,
            integration: None,
            validation_connect_used: None,
            recovery_only: false,
            gui_check: false,
            grants: AtomicU8::new(STATUS | READ | SEND | ADMIN | WATCH),
        }
    }

    pub fn validation(cli: PathBuf) -> Self {
        Self {
            cli,
            integration: None,
            grants: AtomicU8::new(STATUS | READ | ADMIN),
            validation_connect_used: Some(AtomicBool::new(false)),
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

    fn permits(&self, stream: &UnixStream, right: u8, scoped: bool) -> bool {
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
        self.sibling(&peer, cred.uid(), right, scoped)
    }

    fn sibling(&self, peer: &fs::Metadata, uid: u32, right: u8, scoped: bool) -> bool {
        let matches = |path: &std::path::Path| {
            path.symlink_metadata().is_ok_and(|file| {
                file.is_file()
                    && (file.uid() == 0 || file.uid() == uid)
                    && file.mode() & 0o022 == 0
                    && file.dev() == peer.dev()
                    && file.ino() == peer.ino()
            })
        };
        matches(&self.cli)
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
        Method::Send { .. } | Method::Watch { .. } | Method::Hello { version: 1 }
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
        Method::Contacts { refresh: true } => ADMIN | READ,
        Method::Discover { .. }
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
        let scoped = gui_method(&request.method);
        let admitted =
            policy.permits(&stream, right, scoped) && policy.admit_method(&request.method);
        let submission = matches!(
            request.method,
            Method::Send { .. } | Method::SendScoped { .. } | Method::Queue { .. }
        );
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
                method => service.handle(method, &policy, &mut session).await,
            }
        };
        // A watch can block between admission and reply.
        if !policy.permits(&stream, right, scoped) {
            // An admitted submission may already be durable or written to the
            // phone. Withhold the receipt and let the SDK report uncertainty.
            if admitted && submission {
                break;
            }
            result = Err(Error::Forbidden);
        }
        let close = matches!(result, Err(Error::Forbidden | Error::Version));
        if !matches!(
            timeout(
                Duration::from_secs(5),
                write_response(&mut stream, request.id, result)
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
                    Ok((stream,_)) if policy.permits(&stream,STATUS,true) => {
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
    let policy = Policy::validation(PathBuf::new());
    let gui = Policy::gui_validation(PathBuf::new());
    assert!(!gui.can_send());
    assert!(gui.admit_method(&Method::Connect));
    assert!(!gui.admit_method(&Method::Connect));
    assert!(!policy.can_send());
    for method in [
        Method::Discover { scan: true },
        Method::CancelPair { revision: 0 },
        Method::Pair {
            locator: String::new(),
        },
        Method::Unlock,
        Method::Contacts { refresh: true },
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
        assert!(!policy.admit_method(&method));
        assert!(!gui.admit_method(&method));
    }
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
