// SPDX-License-Identifier: MPL-2.0
//! One short-lived Classic service-discovery channel for the GUI permission
//! pause. Never call Device.Connect (which can activate unrelated profiles).
use super::{Error, Result};
use bluer::{Address, AddressType::BrEdr, Device, l2cap};
use std::time::Duration;
use tokio::time::{Instant, timeout, timeout_at};

const OPEN: Duration = Duration::from_secs(5);
const LIFETIME: Duration = Duration::from_secs(120);

pub(super) struct Hold<S = l2cap::SeqPacket> {
    pub(super) socket: S,
    pub(super) until: Instant,
}

async fn acquire<S, F: Future<Output = Result<()>>>(
    check: impl Fn() -> F,
    connect: impl Future<Output = Result<S>>,
) -> Result<Hold<S>> {
    timeout(OPEN, async {
        check().await?;
        let socket = connect.await?;
        check().await?;
        Ok(Hold {
            socket,
            until: Instant::now() + LIFETIME,
        })
    })
    .await
    .map_err(|_| Error)?
}

fn verified(expected: Address, peer: l2cap::SocketAddr, security: l2cap::SecurityLevel) -> bool {
    peer.addr == expected && peer.addr_type == BrEdr && security >= l2cap::SecurityLevel::Medium
}

pub(super) async fn open(device: &Device, local: Address, require_connected: bool) -> Result<Hold> {
    let remote = device.address();
    acquire(
        || async {
            if device.is_blocked().await.map_err(|_| Error)?
                || !device.is_paired().await.map_err(|_| Error)?
                || (require_connected && !device.is_connected().await.map_err(|_| Error)?)
            {
                return Err(Error);
            }
            Ok(())
        },
        async {
            let socket = l2cap::Socket::new_seq_packet().map_err(|_| Error)?;
            socket
                .bind(l2cap::SocketAddr::new(local, BrEdr, 0))
                .map_err(|_| Error)?;
            socket
                .set_security(l2cap::Security {
                    level: l2cap::SecurityLevel::Medium,
                    key_size: 0,
                })
                .map_err(|_| Error)?;
            // PSM 1 is SDP. No query, RFCOMM channel, OBEX or message access.
            let stream = socket
                .connect(l2cap::SocketAddr::new(remote, BrEdr, 1))
                .await
                .map_err(|_| Error)?;
            if !verified(
                remote,
                stream.peer_addr().map_err(|_| Error)?,
                stream.as_ref().security().map_err(|_| Error)?.level,
            ) {
                return Err(Error);
            }
            Ok(stream)
        },
    )
    .await
}

impl<S> Hold<S> {
    async fn wait(&self, ended: impl Future) {
        let _ = timeout_at(self.until, ended).await;
    }
}

impl Hold {
    pub(super) async fn finished(&self) {
        // No response is expected. Release on EOF, error, unexpected input
        // or expiry. The absolute deadline survives actor wakeups.
        self.wait(self.socket.recv(&mut [0])).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use tokio::sync::oneshot;

    #[tokio::test(start_paused = true)]
    async fn only_one_open_and_no_transport_after_failed_recheck() {
        let calls = Cell::new(0);
        let allowed = Cell::new(false);
        let open = || async {
            calls.set(calls.get() + 1);
            allowed.set(false);
            Ok(())
        };
        let check = || std::future::ready(allowed.get().then_some(()).ok_or(Error));
        assert!(acquire(check, open()).await.is_err());
        assert_eq!(calls.get(), 0);
        allowed.set(true);
        assert!(acquire(check, open()).await.is_err());
        assert_eq!(calls.get(), 1);
        allowed.set(true);
        assert!(
            acquire::<(), _>(check, std::future::pending())
                .await
                .is_err()
        );
        assert!(acquire::<(), _>(check, async { Err(Error) }).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn idle_channel_is_bounded_and_drops_with_its_owner() {
        let (tx, mut rx) = oneshot::channel::<()>();
        let hold = acquire(|| async { Ok(()) }, async { Ok(tx) })
            .await
            .unwrap();
        tokio::time::advance(Duration::from_secs(15)).await;
        assert!(matches!(
            rx.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        let start = Instant::now();
        hold.wait(std::future::pending::<()>()).await;
        assert_eq!(start.elapsed(), LIFETIME - Duration::from_secs(15));
        drop(hold);
        assert!(rx.await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn peer_close_or_resume_releases_without_waiting_for_expiry() {
        for closed in [false, true] {
            let (tx, rx) = oneshot::channel::<()>();
            let hold = acquire(|| async { Ok(()) }, async { Ok(tx) })
                .await
                .unwrap();
            let start = Instant::now();
            if closed {
                hold.wait(std::future::ready(())).await;
            }
            drop(hold);
            assert!(rx.await.is_err());
            assert_eq!(start.elapsed(), Duration::ZERO);
        }
    }

    #[test]
    fn only_authenticated_classic_peer_is_eligible() {
        use l2cap::SecurityLevel::{Low, Medium};
        let target = Address([1; 6]);
        let peer = l2cap::SocketAddr::new(target, BrEdr, 1);
        assert!(verified(target, peer, Medium));
        assert!(!verified(target, peer, Low));
        assert!(!verified(Address([2; 6]), peer, Medium));
        assert!(!verified(
            target,
            l2cap::SocketAddr::new(target, bluer::AddressType::LePublic, 1),
            Medium
        ));
    }
}
