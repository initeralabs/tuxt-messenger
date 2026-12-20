// SPDX-License-Identifier: MPL-2.0
//! Debug-only observations for the isolated first-pair runner.
//! Never serialize a property, device, error, path or caller-provided string.
use bluer::{Device, DeviceEvent, DeviceProperty};
use futures::{Stream, StreamExt};
use std::os::unix::net::UnixDatagram;
use tokio::task::JoinSet;

#[derive(Default)]
pub(super) struct Trace {
    workers: JoinSet<()>,
    socket: Option<UnixDatagram>,
}

fn change(property: DeviceProperty) -> Option<&'static [u8]> {
    use DeviceProperty::*;
    Some(match property {
        Connected(true) => b"link_up",
        Connected(false) => b"link_down",
        ServicesResolved(true) => b"bluez_resolved",
        ServicesResolved(false) => b"bluez_unresolved",
        Paired(true) => b"bond_seen",
        Paired(false) => b"bond_lost",
        Blocked(true) => b"blocked",
        _ => return None,
    })
}

async fn watch(events: impl Stream<Item = DeviceEvent>, socket: UnixDatagram) {
    futures::pin_mut!(events);
    while let Some(DeviceEvent::PropertyChanged(property)) = events.next().await {
        if let Some(event) = change(property) {
            let _ = socket.send(event);
        }
    }
    let _ = socket.send(b"watch_ended");
}

impl Trace {
    pub(super) async fn start(&mut self, device: &Device) {
        let Some(path) = std::env::var_os("TUXT_PAIR_MONITOR") else {
            return;
        };
        let Ok(socket) = UnixDatagram::unbound() else {
            return;
        };
        if socket.set_nonblocking(true).is_err() || socket.connect(path).is_err() {
            return;
        }
        // Called only after the selected adapter listed MNS before Pair.
        let _ = socket.send(b"mns_before_pair");
        if let (Ok(events), Ok(writer)) = (device.events().await, socket.try_clone()) {
            self.workers.spawn(watch(events, writer));
        } else {
            let _ = socket.send(b"watch_failed");
        }
        self.socket = Some(socket);
    }

    pub(super) fn ended(&self) {
        if let Some(socket) = &self.socket {
            let _ = socket.send(b"sdp_ended");
        }
    }

    pub(super) async fn paused(&self, device: &Device, held: bool) {
        let Some(socket) = &self.socket else { return };
        // A transition might predate subscription. Sample at the permission
        // boundary too. Neither Connected nor ServicesResolved proves iOS SDP.
        let _ = socket.send(b"mns_after_pair");
        let _ = socket.send(if held { b"sdp_open" } else { b"sdp_failed" });
        let event: &[u8] = match (
            device.is_connected().await,
            device.is_services_resolved().await,
        ) {
            (Ok(false), _) => b"pause_disconnected",
            (Ok(true), Ok(true)) => b"pause_resolved",
            (Ok(true), Ok(false)) => b"pause_unresolved",
            _ => b"pause_unknown",
        };
        let _ = socket.send(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn dropping_trace_ends_observation() {
        let mut trace = Trace::default();
        let (tx, _rx) = UnixDatagram::pair().unwrap();
        let (ended, done) = tokio::sync::oneshot::channel::<()>();
        trace.workers.spawn(async move {
            let _lifetime = ended;
            watch(futures::stream::pending(), tx).await;
        });
        tokio::task::yield_now().await;
        drop(trace);
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(1), done)
                .await
                .unwrap()
                .is_err()
        );
    }

    #[tokio::test]
    async fn private_trace_only_reports_fixed_state_changes() {
        use DeviceProperty::*;
        let (tx, rx) = UnixDatagram::pair().unwrap();
        rx.set_nonblocking(true).unwrap();
        let events = [
            Alias("synthetic".into()),
            Uuids(Default::default()),
            Connected(true),
            Paired(true),
            ServicesResolved(true),
            ServicesResolved(false),
            Connected(false),
            Blocked(true),
            Paired(false),
        ]
        .map(DeviceEvent::PropertyChanged);
        watch(futures::stream::iter(events), tx).await;
        for expected in [
            "link_up",
            "bond_seen",
            "bluez_resolved",
            "bluez_unresolved",
            "link_down",
            "blocked",
            "bond_lost",
            "watch_ended",
        ] {
            let mut bytes = [0; 64];
            let n = rx.recv(&mut bytes).unwrap();
            assert_eq!(&bytes[..n], expected.as_bytes());
        }
        assert!(rx.recv(&mut [0; 64]).is_err());
    }
}
