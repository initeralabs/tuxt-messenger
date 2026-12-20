// SPDX-License-Identifier: MPL-2.0

//! BlueZ transport and MNS advertisement adapted from the MPL-2.0 M1 runner.
use super::*;
use crate::sdp::Service;
use bluer::{
    AdapterEvent,
    rfcomm::{Profile, ProfileHandle, ReqError, Role, Security, SecurityLevel, Socket, SocketAddr},
};
use futures::StreamExt;
use std::collections::HashSet;
use tuxt_obex::session::Limits;

async fn discover(addr: Address, service: Service, budget: Duration) -> Result<Option<u8>> {
    use bluer::{AddressType, l2cap};
    timeout(budget, async {
        let peer = l2cap::SocketAddr::new(addr, AddressType::BrEdr, 1);
        let socket = l2cap::SeqPacket::connect(peer).await.map_err(|_| Error)?;
        query_channel(&socket, service).await
    })
    .await
    .map_err(|_| Error)?
}

async fn query_channel(socket: &bluer::l2cap::SeqPacket, service: Service) -> Result<Option<u8>> {
    sdp::query(service, |packet| async move {
        if socket.send(&packet).await.map_err(|_| Error)? != packet.len() {
            return Err(Error);
        }
        // One extra byte makes oversized, truncated packets detectable.
        let mut reply = vec![0; sdp::MAX_PACKET + 1];
        let size = socket.recv(&mut reply).await.map_err(|_| Error)?;
        reply.truncate(size);
        Ok(reply)
    })
    .await
}

async fn open(addr: Address, profile: Service) -> Result<Stream> {
    let mut channel = None;
    for _ in 0..4 {
        if let Ok(Some(n)) = discover(addr, profile, Duration::from_secs(5)).await {
            channel = Some(n);
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    open_channel(addr, channel.ok_or(Error)?, SocketAddr::any()).await
}

async fn open_channel(addr: Address, channel: u8, local: SocketAddr) -> Result<Stream> {
    let sock = Socket::new().map_err(|_| Error)?;
    sock.bind(local).map_err(|_| Error)?;
    sock.set_security(Security {
        level: SecurityLevel::Medium,
        key_size: 0,
    })
    .map_err(|_| Error)?;
    sock.connect(SocketAddr::new(addr, channel))
        .await
        .map_err(|_| Error)
}

fn trusted_stream(stream: &Stream, expected: Address) -> bool {
    stream.peer_addr().is_ok_and(|peer| peer.addr == expected)
        && stream
            .as_ref()
            .security()
            .is_ok_and(|s| s.level >= SecurityLevel::Medium)
}

async fn open_secure(
    addr: Address,
    profile: Service,
) -> std::result::Result<Stream, InboxCheckError> {
    let stream = open(addr, profile)
        .await
        .map_err(|_| InboxCheckError::Transport)?;
    if !trusted_stream(&stream, addr) {
        return Err(InboxCheckError::Peer);
    }
    Ok(stream)
}

pub(super) const MNS_UUID: bluer::Uuid =
    bluer::Uuid::from_u128(0x00001133_0000_1000_8000_00805f9b34fb);

// RegisterProfile returning is not an observation of the selected adapter.
// Bound both the property reads and the wait. Never retry Pair here.
pub(super) async fn await_mns_publication<
    F: Future<Output = Result<Option<HashSet<bluer::Uuid>>>>,
>(
    mut read: impl FnMut() -> F,
) -> Result<()> {
    timeout(Duration::from_secs(5), async {
        loop {
            if read().await?.is_some_and(|ids| ids.contains(&MNS_UUID)) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .map_err(|_| Error)?
}

pub(super) fn mns_profile() -> Profile {
    // RFCOMM only. MAP 1.2 would require a real GOEP L2CAP PSM.
    const SDP: &str = include_str!("mns.xml");
    Profile {
        name: Some("Tuxt Messenger".into()),
        uuid: MNS_UUID,
        channel: Some(17),
        version: Some(0x0101),
        role: Some(Role::Server),
        require_authentication: Some(true),
        service_record: Some(SDP.into()),
        ..Default::default()
    }
}

pub(super) async fn register(session: &bluer::Session) -> Result<ProfileHandle> {
    session
        .register_profile(mns_profile())
        .await
        .map_err(|_| Error)
}

// The diagnostic subscription cannot outlive the pending advertisement.
// Dropping it on resume, cancellation or disconnect aborts the watcher.
pub(super) struct Pending {
    pub(super) hold: Option<permission::Hold>,
    profile: ProfileHandle,
    #[cfg(debug_assertions)]
    trace: pair_trace::Trace,
}

pub(super) async fn permission_ended(pending: Option<&Pending>) {
    let Some(Pending {
        hold: Some(hold),
        #[cfg(debug_assertions)]
        trace,
        ..
    }) = pending
    else {
        return std::future::pending().await;
    };
    hold.finished().await;
    #[cfg(debug_assertions)]
    trace.ended();
}

async fn pair_or_reuse(
    session: &bluer::Session,
    phone: Address,
    pair: bool,
    prompt: Option<Prompt>,
    #[cfg(debug_assertions)] trace: &mut pair_trace::Trace,
    status: &watch::Sender<Status>,
) -> Result<(bluer::Device, bool)> {
    let adapter = session.default_adapter().await.map_err(|_| Error)?;
    if !adapter.is_powered().await.map_err(|_| Error)? {
        return Err(Error);
    }
    let device = adapter.device(phone).map_err(|_| Error)?;
    if device.is_paired().await.unwrap_or(false) {
        return if device.is_blocked().await.map_err(|_| Error)? {
            status.send_modify(|s| s.deny(Denial::Blocked));
            Err(Error)
        } else {
            Ok((device, false))
        };
    }
    if !pair {
        return Err(Error);
    }
    let interactive = prompt.is_some();
    let services = || async { adapter.uuids().await.map_err(|_| Error) };
    if interactive {
        await_mns_publication(services).await?;
    }
    let discovery = adapter.discover_devices().await.map_err(|_| Error)?;
    tokio::pin!(discovery);
    while let Some(event) = discovery.next().await {
        if matches!(event,AdapterEvent::DeviceAdded(addr) if addr==phone) {
            if interactive {
                // Recheck after inquiry, before the final device policy checks.
                await_mns_publication(services).await?;
                #[cfg(debug_assertions)]
                trace.start(&device).await;
            }
            if device.is_blocked().await.map_err(|_| Error)? {
                status.send_modify(|s| s.deny(Denial::Blocked));
                return Err(Error);
            }
            if !device.is_paired().await.map_err(|_| Error)? {
                agent::pair(
                    adapter.name(),
                    phone,
                    prompt,
                    async |agent| session.register_agent(agent).await.map_err(|_| Error),
                    async { device.pair().await.map_err(|_| Error) },
                )
                .await?;
            } else if prompt.is_some() {
                // The bond appeared after the initial check, outside this
                // comparison. Require the user to review it before reuse.
                return Err(Error);
            }
            if device.is_paired().await.map_err(|_| Error)? {
                if interactive {
                    // Do not present the permission step after publication loss.
                    await_mns_publication(services).await?;
                }
                return Ok((device, true));
            }
            break;
        }
    }
    Err(Error)
}

pub(super) fn classify_access(
    status: &watch::Sender<Status>,
    error: tuxt_map::Error,
    stage: Denial,
) -> Error {
    use tuxt_obex::Error::Refused;
    let reason = match error {
        tuxt_map::Error::Obex(Refused(0xc1 | 0xc3)) => stage,
        tuxt_map::Error::Navigation(_, Refused(0xc1 | 0xc3)) => Denial::Navigation,
        _ => return Error,
    };
    status.send_modify(|s| s.deny(reason));
    Error
}

// Keep the advertisement alive after a failed pairing or MAP handshake,
// but never reuse it on retry. BlueZ may have restarted without closing
// the local request stream. Release the fixed channel before registering.
pub(super) async fn renew_profile<S, P>(
    pending: &mut Option<P>,
    register: impl Future<Output = Result<(S, P)>>,
) -> Result<S> {
    pending.take();
    let (session, profile) = register.await?;
    *pending = Some(profile);
    Ok(session)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Readiness {
    Disconnected,
    Resolving,
    Ready,
}

// Give BlueZ a head start after a reboot without sleeping in the actor.
// The direct MAP SDP query does not depend on BlueZ's discovery cache.
const DISCOVERY_GRACE: Duration = Duration::from_secs(30);

fn sample(status: &watch::Sender<Status>, result: Result<Readiness>) -> Result<Readiness> {
    if result != Ok(Readiness::Resolving) {
        status.send_modify(|s| s.resolving_since = None);
        return result;
    }
    let now = tokio::time::Instant::now();
    let since = status.borrow().resolving_since;
    match since {
        None => {
            status.send_modify(|s| s.resolving_since = Some(now));
            Err(Error)
        }
        Some(start) if now.duration_since(start) < DISCOVERY_GRACE => Err(Error),
        Some(_) => Ok(Readiness::Resolving),
    }
}

pub(super) async fn recovery_transport<S, F: Future<Output = Result<Readiness>>>(
    mode: ConnectMode,
    status: &watch::Sender<Status>,
    mut readiness: impl FnMut() -> F,
    open_secure_map: impl Future<Output = Result<S>>,
) -> Result<S> {
    if mode != ConnectMode::Recovery {
        return open_secure_map.await;
    }
    // A disconnected bond may come up during SDP. Require a connected,
    // paired, unblocked device again after the peer-verified secure open.
    let before = sample(status, readiness().await)?;
    if before == Readiness::Resolving {
        status.send_modify(|s| s.unresolved_probe = true);
    }
    let stream = open_secure_map.await?;
    // SDP/RFCOMM may be keeping the newly restored link alive. Dropping
    // this stream on the first unresolved sample can reset discovery on
    // every attempt. Keep it within the existing opening timeout, without
    // sending OBEX until resolution or expiry of the grace period.
    let mut after = readiness().await;
    if before == Readiness::Disconnected && after == Ok(Readiness::Resolving) {
        let start = tokio::time::Instant::now();
        status.send_modify(|s| {
            s.resolving_since = Some(start);
            s.waiting_on_stream = true;
        });
        while after == Ok(Readiness::Resolving) && start.elapsed() < DISCOVERY_GRACE {
            tokio::time::sleep(Duration::from_secs(1)).await;
            after = readiness().await;
        }
    }
    if sample(status, after)? == Readiness::Disconnected
        || status.borrow().slept_since_open(suspend_time())
    {
        return Err(Error);
    }
    Ok(stream)
}

async fn advertise(pending: &mut Option<Pending>) -> Result<bluer::Session> {
    renew_profile(pending, async {
        let session = bluer::Session::new().await.map_err(|_| Error)?;
        let profile = register(&session).await?;
        Ok((
            session,
            Pending {
                hold: None,
                profile,
                #[cfg(debug_assertions)]
                trace: pair_trace::Trace::default(),
            },
        ))
    })
    .await
}

// One explicit setup action. Reuse a current pairing's authenticated
// SDP channel, or establish one for the explicitly selected existing bond.
// Never enter the ordinary connection, retry, listener or scan paths.
pub(super) async fn permission_setup(
    locator: String,
    pending: &mut Option<Pending>,
    status: &watch::Sender<Status>,
) -> Result<()> {
    let phone: Address = locator.parse().map_err(|_| Error)?;
    if phone == Address::any() || !phone.to_string().eq_ignore_ascii_case(&locator) {
        return Err(Error);
    }
    let stream = permission_stream(phone, pending, status).await?;
    let until = pending
        .as_ref()
        .and_then(|p| p.hold.as_ref())
        .ok_or(Error)?
        .until;
    tokio::time::timeout_at(until, permission_handshake(stream, status))
        .await
        .map_err(|_| Error)?
}

// Preserve a verified, still-held advertisement across Resume. Re-registering
// it here would briefly remove MNS while iOS may still be querying the record.
async fn permission_stream(
    phone: Address,
    pending: &mut Option<Pending>,
    status: &watch::Sender<Status>,
) -> Result<Stream> {
    let session = if pending.as_ref().is_some_and(|p| p.hold.is_some()) {
        bluer::Session::new().await.map_err(|_| Error)?
    } else {
        advertise(pending).await?
    };
    let adapter = session.default_adapter().await.map_err(|_| Error)?;
    if !adapter.is_powered().await.map_err(|_| Error)? {
        return Err(Error);
    }
    let local = adapter.address().await.map_err(|_| Error)?;
    let device = adapter.device(phone).map_err(|_| Error)?;
    if device.is_blocked().await.map_err(|_| Error)? {
        status.send_modify(|s| s.deny(Denial::Blocked));
        return Err(Error);
    }
    if !device.is_paired().await.map_err(|_| Error)? {
        return Err(Error);
    }
    status.send_modify(|s| s.paired = true);
    await_mns_publication(|| async { adapter.uuids().await.map_err(|_| Error) }).await?;
    let pending = pending.as_mut().ok_or(Error)?;
    if pending.hold.is_none() {
        pending.hold = Some(permission::open(&device, local, false).await?);
    }
    let hold = pending.hold.as_ref().ok_or(Error)?;
    if hold.socket.peer_addr().map_err(|_| Error)?.addr != phone
        || hold.socket.as_ref().local_addr().map_err(|_| Error)?.addr != local
        || tokio::time::Instant::now() >= hold.until
    {
        return Err(Error);
    }
    tokio::time::timeout_at(hold.until, async {
        let channel = query_channel(&hold.socket, Service::Map)
            .await?
            .ok_or(Error)?;
        let stream = open_channel(phone, channel, SocketAddr::new(local, 0)).await?;
        if !trusted_stream(&stream, phone)
            || device.is_blocked().await.map_err(|_| Error)?
            || !device.is_paired().await.map_err(|_| Error)?
            || !device.is_connected().await.map_err(|_| Error)?
            || status.borrow().slept_since_open(suspend_time())
        {
            return Err(Error);
        }
        Ok(stream)
    })
    .await
    .map_err(|_| Error)?
}

pub(super) async fn permission_handshake<
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
>(
    stream: S,
    status: &watch::Sender<Status>,
) -> Result<()> {
    open_mas(stream, status)
        .await?
        .disconnect()
        .await
        .map_err(|_| Error)
}

pub(super) async fn connect(
    locator: String,
    scope: Scope,
    (mode, prompt): (ConnectMode, Option<Prompt>),
    generation: u64,
    events: mpsc::Sender<mns::Event>,
    status: watch::Sender<Status>,
    pending: &mut Option<Pending>,
) -> Result<Option<Link>> {
    let phone: Address = locator.parse().map_err(|_| Error)?;
    if phone == Address::any() || !phone.to_string().eq_ignore_ascii_case(&locator) {
        return Err(Error);
    }
    if mode == ConnectMode::PairNew && prompt.is_none() {
        return Err(Error);
    }
    let stream =
        if mode == ConnectMode::Explicit && pending.as_ref().is_some_and(|p| p.hold.is_some()) {
            // Consume the hold even on error. Failed attempts are never reused.
            let mut held = pending.take();
            let stream = permission_stream(phone, &mut held, &status).await?;
            let mut active = held.ok_or(Error)?;
            active.hold.take();
            #[cfg(debug_assertions)]
            {
                active.trace = pair_trace::Trace::default();
            }
            *pending = Some(active);
            stream
        } else {
            let Some(stream) = fresh_stream(phone, mode, prompt, &status, pending).await? else {
                return Ok(None);
            };
            stream
        };
    let client = open_mas(stream, &status).await?;
    let lost = Arc::new(AtomicBool::new(false));
    let listener = tokio::spawn(listen(
        pending.take().ok_or(Error)?.profile,
        phone,
        generation,
        events,
        status.clone(),
        lost.clone(),
    ));
    // The guard also aborts the listener if notification registration times out.
    let mut link = Link {
        phone,
        scope,
        generation,
        client: None,
        listener,
        lost,
    };
    link.client = Some(register_notifications(client, &status).await?);
    Ok(Some(link))
}

async fn fresh_stream(
    phone: Address,
    mode: ConnectMode,
    prompt: Option<Prompt>,
    status: &watch::Sender<Status>,
    pending: &mut Option<Pending>,
) -> Result<Option<Stream>> {
    let session = advertise(pending).await?;
    let interactive = prompt.is_some();
    // Failed or cancelled pairing may retain an advertisement but must
    // never keep observing the selected device.
    #[cfg(debug_assertions)]
    let mut trace = pair_trace::Trace::default();
    let (device, new_bond) = pair_or_reuse(
        &session,
        phone,
        matches!(mode, ConnectMode::Pair | ConnectMode::PairNew),
        prompt,
        #[cfg(debug_assertions)]
        &mut trace,
        status,
    )
    .await?;
    status.send_modify(|s| s.paired = true);
    // Keep the MNS advertisement available while the user grants access.
    // Only a subsequent explicit connection may open MAP on a new GUI bond.
    if interactive && new_bond {
        let adapter = session.adapter(device.adapter_name()).map_err(|_| Error)?;
        let local = adapter.address().await.map_err(|_| Error)?;
        let hold = permission::open(&device, local, true).await;
        #[cfg(debug_assertions)]
        trace.paused(&device, hold.is_ok()).await;
        let pending = pending.as_mut().ok_or(Error)?;
        pending.hold = Some(hold?);
        #[cfg(debug_assertions)]
        {
            pending.trace = trace;
        }
        return Ok(None);
    }
    // A stale unpaired scan row must never become an implicit Resume.
    if mode == ConnectMode::PairNew {
        pending.take();
        return Err(Error);
    }
    let stream = recovery_transport(
        mode,
        status,
        || async {
            if device.is_blocked().await.map_err(|_| Error)? {
                status.send_modify(|s| s.deny(Denial::Blocked));
                return Err(Error);
            }
            if !device.is_paired().await.map_err(|_| Error)? {
                return Err(Error);
            }
            if !device.is_connected().await.map_err(|_| Error)? {
                return Ok(Readiness::Disconnected);
            }
            if device.is_services_resolved().await.map_err(|_| Error)? {
                Ok(Readiness::Ready)
            } else {
                Ok(Readiness::Resolving)
            }
        },
        async { open_secure(phone, Service::Map).await.map_err(|_| Error) },
    )
    .await?;
    Ok(Some(stream))
}

pub(super) async fn open_mas<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: S,
    status: &watch::Sender<Status>,
) -> Result<tuxt_map::MasSession<S>> {
    tuxt_map::MasSession::connect(stream, Limits::default())
        .await
        .map_err(|e| classify_access(status, e, Denial::Handshake))
}

// Registration is an outbound MAP request. Only the independently verified
// incoming callback can mark MNS ready.
pub(super) async fn register_notifications<
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
>(
    mut client: tuxt_map::MasSession<S>,
    status: &watch::Sender<Status>,
) -> Result<Client<S>> {
    client
        .register_notifications()
        .await
        .map_err(|e| classify_access(status, e, Denial::Notifications))?;
    client
        .open(Mailbox::Inbox)
        .await
        .map_err(|e| classify_access(status, e, Denial::Navigation))
}

async fn listen(
    profile: ProfileHandle,
    phone: Address,
    generation: u64,
    events: mpsc::Sender<mns::Event>,
    status: watch::Sender<Status>,
    lost: Arc<AtomicBool>,
) {
    let mut profile = Box::pin(profile);
    while let Some(req) = profile.next().await {
        if req.device() != phone {
            req.reject(ReqError::Rejected);
            continue;
        }
        let Ok(io) = req.accept() else { continue };
        if !trusted_stream(&io, phone) {
            continue;
        }
        let _ = mns::serve_with_ready(
            io,
            Limits::default(),
            generation,
            || {
                status.send_modify(|s| {
                    if s.generation == generation {
                        s.mns = true;
                    }
                });
            },
            |e| {
                if inbox::current(&e, generation) && events.try_send(e).is_err() {
                    callback_loss(&status, generation, &lost, false);
                }
            },
        )
        .await;
        callback_loss(&status, generation, &lost, true);
    }
}

pub(super) async fn contacts(phone: Address, include_email: bool) -> Result<Vec<(String, String)>> {
    let stream = open_secure(phone, Service::Pbap).await.map_err(|_| Error)?;
    let snapshot =
        tuxt_pbap::pull_selected(stream, Limits::default(), Default::default(), include_email)
            .await
            .map_err(|_| Error)?;
    expand(snapshot)
}

// Normalize visual separators only on explicit international contact numbers.
// Never infer a country, strip extensions or rewrite MAP message destinations.
fn contact_number(address: String) -> String {
    let text = address.trim();
    if !text.starts_with('+') || text.contains("(0)") {
        return address;
    }
    let compact: String = text
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '(' | ')' | '.' | '\u{a0}' | '\u{202f}'))
        .collect();
    if tuxt_core::individual_address(&compact) {
        compact
    } else {
        address
    }
}

pub(super) fn expand(snapshot: tuxt_pbap::Snapshot) -> Result<Vec<(String, String)>> {
    let mut remaining = 8 * 1024 * 1024usize;
    let mut rows = Vec::new();
    for card in snapshot.cards {
        if !card.usable() {
            continue;
        }
        let name = card
            .formatted_name
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| {
                [card.given, card.family]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ")
            });
        for address in card
            .phones
            .into_iter()
            .filter(|a| a.bytes().any(|b| b.is_ascii_digit()))
            .map(contact_number)
            .chain(
                card.emails
                    .into_iter()
                    .filter(|a| a.contains('@') && tuxt_core::individual_address(a)),
            )
        {
            if name.len() > 2048
                || address.len() > 512
                || rows.len() >= 65536
                || name.chars().chain(address.chars()).any(char::is_control)
            {
                return Err(Error);
            }
            remaining = remaining
                .checked_sub(name.len() + address.len())
                .ok_or(Error)?;
            rows.push((name.clone(), address));
        }
    }
    if rows.is_empty() {
        return Err(Error);
    }
    // Multiple cards may share an address, including after removing
    // international dialing separators. Never choose an arbitrary name.
    let mut labels = std::collections::HashMap::new();
    for (name, address) in &rows {
        labels
            .entry(address.as_str())
            .and_modify(|label| {
                if *label != Some(name.as_str()) {
                    *label = None;
                }
            })
            .or_insert(Some(name.as_str()));
    }
    let conflicts: std::collections::HashSet<_> = labels
        .into_iter()
        .filter(|(_, label)| label.is_none())
        .map(|(a, _)| a.to_owned())
        .collect();
    rows.retain(|(_, address)| !conflicts.contains(address));
    Ok(rows)
}

/// Fixed diagnostic stages. No remote values are included.
#[derive(Debug, PartialEq, Eq)]
pub enum InboxCheckError {
    Peer,
    Transport,
    Refused,
    Navigation,
    Size,
    Listing,
    ShortPage,
    MovingWindow,
    Mismatch,
    ShortSample,
    ChangedSample,
    EnterOutbox,
    ReturnInbox,
    Registration,
    Callback,
    Unregister,
    Disconnect,
}

#[derive(Clone, Copy)]
pub(super) enum Probe {
    Navigation,
    Size,
    Listing,
    Overlap,
    FolderRoundTrip,
}

/// Verify inbox navigation without pairing, MNS, listings or a sync worker.
pub async fn check_inbox(device: &bluer::Device) -> std::result::Result<(), InboxCheckError> {
    probe(device, Probe::Navigation).await
}

/// Like check_inbox, additionally request a count without any listing rows.
pub async fn check_inbox_size(device: &bluer::Device) -> std::result::Result<(), InboxCheckError> {
    probe(device, Probe::Size).await
}

/// Validate a one-entry listing request without retrieving any messages.
pub async fn check_inbox_listing(
    device: &bluer::Device,
) -> std::result::Result<(), InboxCheckError> {
    probe(device, Probe::Listing).await
}

/// Check overlapping pages without requesting subjects or retrieving messages.
pub async fn check_inbox_overlap(
    device: &bluer::Device,
) -> std::result::Result<(), InboxCheckError> {
    probe(device, Probe::Overlap).await
}

/// Follow the M1 no-send folder round trip with no listing or notification request.
pub async fn check_folder_round_trip(
    device: &bluer::Device,
) -> std::result::Result<(), InboxCheckError> {
    probe(device, Probe::FolderRoundTrip).await
}

async fn probe(device: &bluer::Device, mode: Probe) -> std::result::Result<(), InboxCheckError> {
    navigate_inbox(open_probe(device).await?, mode).await
}

/// Open two independent MAP sessions against the same selected phone.
/// Closing a MAP session never requests a Bluetooth disconnect.
pub async fn check_inbox_sessions(
    device: &bluer::Device,
) -> std::result::Result<(), InboxCheckError> {
    compare_sessions(|| open_probe(device)).await
}

async fn open_probe(device: &bluer::Device) -> std::result::Result<Stream, InboxCheckError> {
    let address = device.address();
    if address == Address::any()
        || !device.is_paired().await.unwrap_or(false)
        || device.is_blocked().await.unwrap_or(true)
        || !device.is_connected().await.unwrap_or(false)
    {
        return Err(InboxCheckError::Peer);
    }
    open_secure(address, Service::Map).await
}

async fn probe_client<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: S,
) -> std::result::Result<Client<S>, InboxCheckError> {
    let limits = Limits {
        response_bytes: 4096,
        continuations: 0,
        ..Limits::default()
    };
    Client::connect(stream, limits, Mailbox::Inbox)
        .await
        .map_err(|err| match err {
            tuxt_map::Error::Obex(tuxt_obex::Error::Refused(_)) => InboxCheckError::Refused,
            tuxt_map::Error::Navigation(..) => InboxCheckError::Navigation,
            _ => InboxCheckError::Transport,
        })
}

pub(super) async fn compare_sessions<S, F>(
    mut open: impl FnMut() -> F,
) -> std::result::Result<(), InboxCheckError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    F: Future<Output = std::result::Result<S, InboxCheckError>>,
{
    async fn sample<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
        stream: S,
    ) -> std::result::Result<tuxt_map::ListingSample, InboxCheckError> {
        let mut client = probe_client(stream).await?;
        let page = client.listing_sample().await;
        let closed = client.disconnect().await;
        let page = page.map_err(|_| InboxCheckError::Listing)?;
        closed.map_err(|_| InboxCheckError::Disconnect)?;
        page.ok_or(InboxCheckError::ShortSample)
    }

    let first = sample(open().await?).await?;
    let second = sample(open().await?).await?;
    if first != second {
        return Err(InboxCheckError::ChangedSample);
    }
    Ok(())
}

pub(super) async fn navigate_inbox<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: S,
    mode: Probe,
) -> std::result::Result<(), InboxCheckError> {
    let mut client = probe_client(stream).await?;
    let result = match mode {
        Probe::Navigation => Ok(()),
        Probe::FolderRoundTrip => {
            let outbox = client
                .select(Mailbox::Outbox)
                .await
                .map_err(|_| InboxCheckError::EnterOutbox)?;
            client = outbox
                .select(Mailbox::Inbox)
                .await
                .map_err(|_| InboxCheckError::ReturnInbox)?;
            Ok(())
        }
        Probe::Size => client
            .listing_size()
            .await
            .map(|_| ())
            .map_err(|_| InboxCheckError::Size),
        Probe::Listing => client
            .check_listing()
            .await
            .map_err(|_| InboxCheckError::Listing),
        Probe::Overlap => match client.check_overlap().await {
            Ok(tuxt_map::Overlap::Verified) => Ok(()),
            Ok(tuxt_map::Overlap::ShortPage) => Err(InboxCheckError::ShortPage),
            Ok(tuxt_map::Overlap::MovingWindow) => Err(InboxCheckError::MovingWindow),
            Ok(tuxt_map::Overlap::Mismatch) => Err(InboxCheckError::Mismatch),
            Err(_) => Err(InboxCheckError::Listing),
        },
    };
    let closed = client.disconnect().await;
    if result != Err(InboxCheckError::Listing) && result != Err(InboxCheckError::Size) {
        closed.map_err(|_| InboxCheckError::Disconnect)?;
    }
    result
}

/// Exercise the production callback listener without starting a retrieval actor.
pub async fn check_notifications(
    device: &bluer::Device,
) -> std::result::Result<(), InboxCheckError> {
    let session = bluer::Session::new()
        .await
        .map_err(|_| InboxCheckError::Registration)?;
    let profile = register(&session)
        .await
        .map_err(|_| InboxCheckError::Registration)?;
    let stream = open_probe(device).await?;
    let (events, receiver) = mpsc::channel(1);
    drop(receiver);
    let (status, ready) = watch::channel(Status {
        generation: 1,
        ..Status::default()
    });
    tokio::select! {
        result = notification_round_trip(stream, ready) => result,
        () = listen(profile, device.address(), 1, events, status, Arc::new(AtomicBool::new(false))) => Err(InboxCheckError::Callback),
    }
}

pub(super) async fn notification_round_trip<
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
>(
    stream: S,
    mut ready: watch::Receiver<Status>,
) -> std::result::Result<(), InboxCheckError> {
    let mut client = probe_client(stream).await?;
    client
        .notifications(true)
        .await
        .map_err(|_| InboxCheckError::Registration)?;
    let connected = matches!(
        timeout(Duration::from_secs(15), ready.wait_for(|s| s.mns)).await,
        Ok(Ok(_))
    );
    client
        .notifications(false)
        .await
        .map_err(|_| InboxCheckError::Unregister)?;
    client
        .disconnect()
        .await
        .map_err(|_| InboxCheckError::Disconnect)?;
    connected.then_some(()).ok_or(InboxCheckError::Callback)
}
