// SPDX-License-Identifier: MPL-2.0
use super::*;
use tokio::{
    io::AsyncReadExt,
    net::UnixStream,
    sync::{oneshot, watch},
};
use tuxt_bluetooth::Confirmation;
use tuxt_client::{read_request, write_response};

// A prompt ends the first RPC. Only the next request on this exact
// connection can answer it. No prompt registry survives a socket or restart.
pub(crate) struct PairPeer<'a> {
    pub stream: &'a mut UnixStream,
    pub policy: &'a Policy,
    pub id: &'a mut Option<u64>,
    pub stop: &'a mut watch::Receiver<()>,
}

impl Service {
    pub(crate) async fn interactive(
        &self,
        session: &mut Session,
        method: Method,
        peer: PairPeer<'_>,
    ) -> Reply {
        if self.observed.is_some() || self.stopping.load(Ordering::Acquire) {
            return Err(Error::Forbidden);
        }
        let history = self.history.read().await;
        let (store, tag) = history.as_ref().ok_or(Error::Locked)?;
        let mut owner = self.session.try_lock().map_err(|_| Error::Busy)?;
        self.check(tag).await?;
        let registry = store.registry().await.map_err(storage)?;
        session.validate(&registry, &method)?;
        let (revision, locator, setup_id) = match method {
            Method::PairNew {
                revision,
                locator,
                setup_id,
            } => (revision, locator, Some(request_uuid(&setup_id)?)),
            Method::PairInteractive { revision, locator } => (revision, locator, None),
            _ => return Err(Error::Invalid),
        };
        let route = store
            .connection_route()
            .await
            .map_err(storage)?
            .ok_or(Error::NotFound)?;
        if !route.locator.eq_ignore_ascii_case(&locator) {
            return Err(Error::Conflict);
        }
        if !peer.policy.pairing_allowed(peer.stream) {
            return Err(Error::Forbidden);
        }
        // Persist the pause before any radio work. A crash or uncertain bond
        // must not make recovery release a previously authorized queue.
        store.set_paused(route.scope, true).await.map_err(storage)?;
        let new_only = setup_id.is_some();
        *owner = None;
        let (prompt, incoming) = oneshot::channel();
        let result = {
            let monitor = self.exchange(peer.stream, peer.policy, peer.id, revision, tag, incoming);
            tokio::pin!(monitor);
            // Keep checking for closure while the vault check is outstanding.
            tokio::select! {
                biased;
                _ = peer.stop.changed() => Err(Error::Unavailable),
                result = &mut monitor => result,
                opened = timeout(Duration::from_secs(105), self.phone.interactive(&route, prompt, new_only)) => {
                    match opened {
                        // As with CLI pairing, preserve the provider's pending MNS
                        // advertisement after a failed MAP handshake.
                        Ok(Err(error)) => return Err(error),
                        Err(_) => Err(Error::Expired),
                        Ok(Ok(outcome)) => tokio::select! {
                            biased;
                            _ = peer.stop.changed() => Err(Error::Unavailable),
                            result = &mut monitor => result,
                            checked = self.check(tag) => checked.map(|()| outcome),
                        },
                    }
                }
            }
        };
        let result = result.and_then(|outcome| {
            if self.stopping.load(Ordering::Acquire) || !peer.policy.pairing_allowed(peer.stream) {
                Err(Error::Forbidden)
            } else {
                Ok(outcome)
            }
        });
        match result {
            Err(error) => {
                let _ = self.phone.disconnect().await;
                return Err(error);
            }
            Ok(tuxt_bluetooth::PairOutcome::PairedPaused) => {
                *owner = setup_id.map(|id| (route.scope, self.phone.status().generation(), id));
                return Ok(json!({"revision":revision,"paired_paused":true}));
            }
            Ok(tuxt_bluetooth::PairOutcome::Connected) if new_only => {
                let _ = self.phone.disconnect().await;
                return Err(Error::Invalid);
            }
            Ok(tuxt_bluetooth::PairOutcome::Connected) => {}
        }
        // The commit point. Losing the final response can leave a live link.
        self.finish_open(store, route.scope).await?;
        Ok(json!({"revision":revision,"connected":true}))
    }

    async fn exchange(
        &self,
        stream: &mut UnixStream,
        policy: &Policy,
        id: &mut Option<u64>,
        revision: i64,
        tag: &[u8; 32],
        incoming: oneshot::Receiver<Confirmation>,
    ) -> Result<tuxt_bluetooth::PairOutcome, Error> {
        // EOF and unsolicited input both invalidate a pending attempt.
        let incoming = tokio::select! {
            biased;
            _ = stream.read_u8() => return Err(Error::Io),
            prompt = incoming => prompt,
        };
        if let Ok(Confirmation {
            passkey,
            mut answer,
        }) = incoming
        {
            let challenge = Uuid::now_v7().to_string();
            let exchange = async {
                self.check(tag).await?;
                if !policy.pairing_allowed(stream) || passkey > 999_999 {
                    return Err(Error::Forbidden);
                }
                let first = id.take().ok_or(Error::Invalid)?;
                let prompt = json!({
                    "revision": revision, "challenge": challenge, "code": format!("{passkey:06}")
                });
                write_response(stream, first, Ok(prompt)).await?;
                let request = read_request(stream).await?;
                *id = Some(request.id);
                let Method::ConfirmPair {
                    revision: expected,
                    challenge: token,
                    approve,
                } = request.method
                else {
                    return Err(Error::Invalid);
                };
                if expected != revision || token != challenge || request.id == first {
                    return Err(Error::Expired);
                }
                if !approve {
                    return Err(Error::Offline);
                }
                tokio::select! {
                    biased;
                    _ = stream.read_u8() => return Err(Error::Io),
                    checked = self.check(tag) => checked?,
                }
                if self.stopping.load(Ordering::Acquire) || !policy.pairing_allowed(stream) {
                    return Err(Error::Forbidden);
                }
                Ok(())
            };
            tokio::select! {
                biased;
                _ = answer.closed() => return Err(Error::Expired),
                result = timeout(Duration::from_secs(30), exchange) => result.map_err(|_| Error::Expired)??,
            }
            answer.send(true).map_err(|_| Error::Expired)?;
        }
        let _ = stream.read_u8().await;
        Err(Error::Io)
    }
}
