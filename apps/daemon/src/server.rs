// SPDX-License-Identifier: MPL-2.0

mod integration;
use crate::service::Service;
use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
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
}

impl Policy {
    pub fn local(cli: PathBuf) -> Self {
        Self {
            cli,
            integration: None,
            grants: AtomicU8::new(STATUS | READ | SEND | ADMIN | WATCH),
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

    fn permits(&self, stream: &UnixStream, right: u8) -> bool {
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
        let Ok(cli) = self.cli.symlink_metadata() else {
            return false;
        };
        cli.is_file()
            && (cli.uid() == 0 || cli.uid() == cred.uid())
            && cli.mode() & 0o022 == 0
            && cli.dev() == peer.dev()
            && cli.ino() == peer.ino()
    }
}

fn required(method: &Method) -> u8 {
    match method {
        Method::Hello { .. } | Method::Status => STATUS,
        Method::Outbox { .. } | Method::Receipt { .. } | Method::Draft { .. } | Method::Devices => {
            ADMIN | READ
        }
        Method::Messages { .. }
        | Method::Conversations
        | Method::Search { .. }
        | Method::Contacts { refresh: false } => READ,
        Method::Contacts { refresh: true } => ADMIN | READ,
        Method::Setup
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
        let admitted = policy.permits(&stream, right);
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
        if !policy.permits(&stream, right) {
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
                    Ok((stream,_)) if policy.permits(&stream,STATUS) => {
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
