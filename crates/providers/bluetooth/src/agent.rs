// SPDX-License-Identifier: MPL-2.0
use super::*;
use bluer::agent::{Agent, ReqError};
use std::sync::Mutex;
use tokio::time::Instant;

pub type Prompt = oneshot::Sender<Confirmation>;

/// One response capability, never the phone identity. Deliberately no Debug.
pub struct Confirmation {
    pub passkey: u32,
    pub answer: oneshot::Sender<bool>,
}

struct Comparison {
    adapter: String,
    phone: Address,
    prompt: Mutex<Option<Prompt>>,
    approved: Arc<AtomicBool>,
    ended: watch::Receiver<()>,
}

impl Comparison {
    async fn confirm(&self, adapter: &str, phone: Address, passkey: u32) -> Result<()> {
        let mut ended = self.ended.clone();
        let prompt = self.prompt.lock().map_err(|_| Error)?.take().ok_or(Error)?;
        if adapter != self.adapter
            || phone != self.phone
            || passkey > 999_999
            || ended.has_changed().is_err()
        {
            return Err(Error);
        }
        let sleep = suspend_time();
        let deadline = Instant::now() + Duration::from_secs(30);
        let (answer, decision) = oneshot::channel();
        prompt
            .send(Confirmation { passkey, answer })
            .map_err(|_| Error)?;
        let approved = tokio::select! {
            biased;
            _ = ended.changed() => false,
            _ = tokio::time::sleep_until(deadline) => false,
            result = decision => result == Ok(true),
        };
        if !approved
            || Instant::now() >= deadline
            || suspend_time().saturating_sub(sleep) > Duration::from_millis(50)
        {
            return Err(Error);
        }
        self.approved.store(true, Ordering::Release);
        Ok(())
    }
}

/// Register only for the duration of a new interactive Pair call. The
/// registration handle and callback lifetime both drop on cancellation.
pub(super) async fn pair<H>(
    adapter: &str,
    phone: Address,
    prompt: Option<Prompt>,
    register: impl AsyncFnOnce(Agent) -> Result<H>,
    pair: impl Future<Output = Result<()>>,
) -> Result<()> {
    // The legacy CLI continues to use the desktop agent.
    let Some(prompt) = prompt else {
        return pair.await;
    };
    let (agent, approved, _lifetime) = comparison(adapter.into(), phone, prompt);
    let _registration = register(agent).await?;
    pair.await?;
    // Do not resume the queue if the stack paired silently.
    approved.load(Ordering::Acquire).then_some(()).ok_or(Error)
}

fn comparison(
    adapter: String,
    phone: Address,
    prompt: Prompt,
) -> (Agent, Arc<AtomicBool>, watch::Sender<()>) {
    let (lifetime, ended) = watch::channel(());
    let approved = Arc::new(AtomicBool::new(false));
    let state = Arc::new(Comparison {
        adapter,
        phone,
        prompt: Mutex::new(Some(prompt)),
        approved: approved.clone(),
        ended,
    });
    // bluer derives DisplayYesNo. Every unimplemented callback rejects.
    let agent = Agent {
        request_default: false,
        request_confirmation: Some(Box::new(move |request| {
            let state = state.clone();
            Box::pin(async move {
                state
                    .confirm(&request.adapter, request.device, request.passkey)
                    .await
                    .map_err(|_| ReqError::Rejected)
            })
        })),
        ..Default::default()
    };
    (agent, approved, lifetime)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (
        Arc<Comparison>,
        oneshot::Receiver<Confirmation>,
        watch::Sender<()>,
    ) {
        let (prompt, incoming) = oneshot::channel();
        let (end, ended) = watch::channel(());
        (
            Arc::new(Comparison {
                adapter: "fixture".into(),
                phone: Address([1; 6]),
                prompt: Mutex::new(Some(prompt)),
                approved: Arc::default(),
                ended,
            }),
            incoming,
            end,
        )
    }

    #[tokio::test]
    async fn registration_drops_on_silent_success_failure_and_cancel() {
        for action in ["silent", "failed", "cancel"] {
            let (prompt, _incoming) = oneshot::channel();
            let (registered, active) = oneshot::channel();
            let (guard, cleanup) = oneshot::channel::<()>();
            let task = tokio::spawn(pair(
                "fixture",
                Address([1; 6]),
                Some(prompt),
                async move |agent| {
                    assert!(agent.request_confirmation.is_some());
                    let _ = registered.send(());
                    Ok((guard, agent))
                },
                async move {
                    match action {
                        "cancel" => std::future::pending().await,
                        "failed" => Err(Error),
                        _ => Ok(()),
                    }
                },
            ));
            active.await.unwrap();
            if action == "cancel" {
                task.abort();
                assert!(task.await.is_err());
            } else {
                assert!(task.await.unwrap().is_err());
            }
            assert!(cleanup.await.is_err());
        }
    }

    #[tokio::test]
    async fn scoped_agent_only_offers_numeric_comparison() {
        let (tx, rx) = oneshot::channel();
        let (agent, approved, lifetime) = comparison(String::new(), Address([1; 6]), tx);
        assert!(!agent.request_default && agent.request_confirmation.is_some());
        assert!(
            agent.request_pin_code.is_none()
                && agent.display_pin_code.is_none()
                && agent.request_passkey.is_none()
                && agent.display_passkey.is_none()
                && agent.authorize_service.is_none()
                && agent.request_authorization.is_none()
        );
        drop((agent, lifetime));
        assert!(rx.await.is_err() && !approved.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn rejects_wrong_adapter_peer_and_invalid_code_without_prompt() {
        for (adapter, phone, key) in [
            ("other", 1, 1),
            ("fixture", 2, 1),
            ("fixture", 1, 1_000_000),
        ] {
            let (state, incoming, _end) = fixture();
            assert!(
                state
                    .confirm(adapter, Address([phone; 6]), key)
                    .await
                    .is_err()
            );
            assert!(incoming.await.is_err());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn decision_is_single_use_and_expires_on_timeout_or_unregister() {
        for action in ["approve", "deny", "timeout", "unregister", "lost"] {
            let (state, incoming, end) = fixture();
            let handler = state.clone();
            let task =
                tokio::spawn(async move { handler.confirm("fixture", Address([1; 6]), 7).await });
            let prompt = incoming.await.unwrap();
            assert!(prompt.passkey == 7);
            assert!(state.confirm("fixture", Address([1; 6]), 7).await.is_err());
            match action {
                "timeout" => {
                    tokio::time::advance(Duration::from_secs(31)).await;
                    let _ = prompt.answer.send(true);
                }
                "unregister" => {
                    drop(end);
                    let _ = prompt.answer.send(true);
                }
                "lost" => drop(prompt),
                _ => assert!(prompt.answer.send(action == "approve").is_ok()),
            }
            assert_eq!(task.await.unwrap().is_ok(), action == "approve");
            assert_eq!(state.approved.load(Ordering::Acquire), action == "approve");
        }
    }
}
