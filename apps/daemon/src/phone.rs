// SPDX-License-Identifier: MPL-2.0

use async_trait::async_trait;
use tuxt_bluetooth::{Outcome, Provider, Status};
use tuxt_client::Error;
use tuxt_storage::{Contact, Route, SendRequest};

#[async_trait]
pub trait Phone: Send + Sync {
    fn status(&self) -> Status;
    async fn discover(&self, _scan: bool) -> Result<Vec<tuxt_bluetooth::Candidate>, Error> {
        Err(Error::Unavailable)
    }
    async fn connect(&self, route: &Route, pair: bool) -> Result<(), Error>;
    async fn interactive(&self, route: &Route, prompt: tuxt_bluetooth::Prompt)
    -> Result<(), Error>;
    async fn recover(&self, route: &Route) -> Result<(), Error>;
    async fn disconnect(&self) -> Result<(), Error>;
    async fn contacts(&self, include_email: bool) -> Result<Vec<Contact>, Error>;
    async fn submit(&self, request: SendRequest, guard: tuxt_bluetooth::DispatchGuard) -> Outcome;
}

#[async_trait]
impl Phone for Provider {
    async fn discover(&self, scan: bool) -> Result<Vec<tuxt_bluetooth::Candidate>, Error> {
        tuxt_bluetooth::candidates(scan)
            .await
            .map_err(|_| Error::Unavailable)
    }

    fn status(&self) -> Status {
        self.status()
    }

    async fn connect(&self, route: &Route, pair: bool) -> Result<(), Error> {
        self.connect(route.locator.clone(), route.scope, pair)
            .await
            .map_err(|_| Error::Offline)
    }
    async fn interactive(
        &self,
        route: &Route,
        prompt: tuxt_bluetooth::Prompt,
    ) -> Result<(), Error> {
        self.interactive(route.locator.clone(), route.scope, prompt)
            .await
            .map_err(|_| Error::Offline)
    }
    async fn recover(&self, route: &Route) -> Result<(), Error> {
        self.recover(route.locator.clone(), route.scope)
            .await
            .map_err(|_| Error::Offline)
    }
    async fn disconnect(&self) -> Result<(), Error> {
        self.disconnect().await.map_err(|_| Error::Offline)
    }
    async fn contacts(&self, include_email: bool) -> Result<Vec<Contact>, Error> {
        let values = self
            .refresh_selected_contacts(include_email)
            .await
            .map_err(|_| Error::Unavailable)?;
        Ok(values
            .into_iter()
            .map(|(name, address)| Contact { name, address })
            .collect())
    }
    async fn submit(&self, request: SendRequest, guard: tuxt_bluetooth::DispatchGuard) -> Outcome {
        self.submit(request.scope, request.recipient, request.body, guard)
            .await
    }
}
