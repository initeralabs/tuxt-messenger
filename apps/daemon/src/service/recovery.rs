// SPDX-License-Identifier: MPL-2.0

use super::*;
use std::time::Instant;

const TICK: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Backoff {
    route: Option<Scope>,
    failures: u32,
    next: Option<Instant>,
}

impl Backoff {
    fn ready(&mut self, scope: Scope, now: Instant) -> bool {
        if self.route != Some(scope) {
            *self = Self {
                route: Some(scope),
                ..Self::default()
            };
        }
        self.next.is_none_or(|at| now >= at)
    }

    fn attempted(&mut self, now: Instant, jitter: u8) {
        let base = 5u64 << self.failures.min(5);
        self.failures = self.failures.saturating_add(1);
        self.next = Some(now + Duration::from_secs(base + base * u64::from(jitter) / 512));
    }
}

impl Service {
    // Drop all locks before queue processing. The queue takes its own claim,
    // checks consent, session and authorization again, and owns completion.
    pub async fn recover(self: Arc<Self>, policy: Arc<Policy>) {
        let mut retry = Backoff::default();
        while !self.stopping.load(Ordering::Acquire) {
            tokio::time::sleep(TICK).await;
            if self.recovery_step(&mut retry).await && self.observed.is_none() {
                self.dispatch_queued(policy.clone()).await;
            }
        }
    }

    // A single production recovery tick, without the outbound worker. Admission
    // requires the exact bond from the private wrapper and an empty outbox.
    pub(crate) async fn check_recovery_target(&self, expected: &[u8]) -> Result<(), Error> {
        if self.observed.is_none() {
            return Err(Error::Forbidden);
        }
        let history = self.history.read().await;
        let (store, tag) = history.as_ref().ok_or(Error::Locked)?;
        self.check(tag).await?;
        let registry = store.registry().await.map_err(storage)?;
        let [route] = registry.routes.as_slice() else {
            return Err(Error::Conflict);
        };
        if registry.selected != Some(route.scope)
            || !route.locator.as_bytes().eq_ignore_ascii_case(expected)
            || store.paused(route.scope).await.map_err(storage)?
            || !store
                .outbox(route.scope, 0, None, 1)
                .await
                .map_err(storage)?
                .rows
                .is_empty()
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    pub(crate) async fn recover_once(&self) {
        tokio::time::sleep(TICK).await;
        self.recovery_tick().await;
    }

    pub(crate) async fn recovery_tick(&self) -> bool {
        self.recovery_step(&mut Backoff::default()).await
    }

    async fn recovery_step(&self, retry: &mut Backoff) -> bool {
        let history = self.history.read().await;
        let Some((store, tag)) = history.as_ref() else {
            return false;
        };
        let _session = self.session.lock().await;
        if self.stopping.load(Ordering::Acquire) || self.locked.load(Ordering::Acquire) {
            return false;
        }
        let Ok(Some(route)) = store.route().await else {
            return false;
        };
        if !matches!(store.paused(route.scope).await, Ok(false)) {
            *retry = Backoff::default();
            return false;
        }
        let status = self.phone.status();
        if status.denied_for(route.scope) {
            let _ = store.set_paused(route.scope, true).await;
            return false;
        }
        if status.map {
            // Connect completes before the first scan. A broken scan must
            // not turn repeated handshakes into an unbounded retry loop.
            if !status.gap {
                *retry = Backoff::default();
            }
            if status.scope == Some(route.scope) {
                return true;
            }
            // A different route can never be used for the selected queue.
            if self.phone.disconnect().await.is_err() {
                return false;
            }
        }
        if !retry.ready(route.scope, Instant::now())
            || self.check(tag).await.is_err()
            || self.stopping.load(Ordering::Acquire)
        {
            return false;
        }
        // In receive-only validation a rescan must establish its own ID set.
        if let Some(observed) = &self.observed {
            if !matches!(store.registry().await, Ok(r) if r.routes.len() == 1)
                || !matches!(store.outbox(route.scope, 0, None, 1).await, Ok(p) if p.rows.is_empty())
            {
                return false;
            }
            observed.lock().await.clear();
        }
        // Reuse the saved bond only. Recovery must never initiate pairing.
        // A scan can finish during the asynchronous vault and store checks.
        if self.phone.status().denied_for(route.scope) {
            let _ = store.set_paused(route.scope, true).await;
            return false;
        }
        let connected = self.phone.recover(&route).await;
        let mut random = [0u8];
        let _ = getrandom::fill(&mut random);
        retry.attempted(Instant::now(), random[0]);
        if connected.is_err() {
            if self.phone.status().denied_for(route.scope) {
                let _ = store.set_paused(route.scope, true).await;
            }
            return false;
        }
        if self.stopping.load(Ordering::Acquire)
            || self.check(tag).await.is_err()
            || !self.online(route.scope)
        {
            let _ = self.phone.disconnect().await;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_backoff_resets_for_another_scope() {
        let mut retry = Backoff::default();
        let scope = Scope {
            provider: Uuid::now_v7(),
            account: Uuid::now_v7(),
            device: Uuid::now_v7(),
            store: Uuid::now_v7(),
        };
        let mut now = Instant::now();
        assert!(retry.ready(scope, now));
        for i in 0..20 {
            retry.attempted(now, 255);
            assert!(!retry.ready(scope, now + Duration::from_secs((5 << i.min(5)) - 1)));
            now += Duration::from_secs(240);
            assert!(retry.ready(scope, now));
        }
        retry.attempted(now, 0);
        assert!(retry.ready(
            Scope {
                device: Uuid::now_v7(),
                ..scope
            },
            now
        ));
    }
}
