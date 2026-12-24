// SPDX-License-Identifier: MPL-2.0

use async_trait::async_trait;
use tuxt_bluetooth::{Outcome, Provider, Status};
use tuxt_client::Error;
use tuxt_storage::{Contact, Route, SendRequest};

#[async_trait]
pub trait Phone: Send + Sync {
    fn status(&self) -> Status;
    async fn discover(&self, _scan: bool) -> Result<tuxt_bluetooth::Discovery, Error> {
        Err(Error::Unavailable)
    }
    async fn saved_devices(&self, _routes: &[Route]) -> Result<tuxt_bluetooth::Discovery, Error> {
        self.discover(false).await
    }
    async fn scan_live(
        &self,
        _updates: tokio::sync::mpsc::Sender<tuxt_bluetooth::Discovery>,
    ) -> Result<(), Error> {
        Err(Error::Unavailable)
    }
    async fn connect(&self, route: &Route, pair: bool) -> Result<(), Error>;
    async fn interactive(
        &self,
        route: &Route,
        prompt: tuxt_bluetooth::Prompt,
        new_only: bool,
    ) -> Result<tuxt_bluetooth::PairOutcome, Error>;
    async fn permission_setup(&self, route: &Route) -> Result<(), Error>;
    async fn recover(&self, route: &Route) -> Result<(), Error>;
    async fn disconnect(&self) -> Result<(), Error>;
    async fn contacts(&self, include_email: bool) -> Result<Vec<Contact>, Error>;
    async fn submit(&self, request: SendRequest, guard: tuxt_bluetooth::DispatchGuard) -> Outcome;
}

#[async_trait]
impl Phone for Provider {
    async fn discover(&self, scan: bool) -> Result<tuxt_bluetooth::Discovery, Error> {
        tuxt_bluetooth::candidates(scan)
            .await
            .map_err(|_| Error::Unavailable)
    }

    async fn saved_devices(&self, routes: &[Route]) -> Result<tuxt_bluetooth::Discovery, Error> {
        let locators = routes
            .iter()
            .map(|route| route.locator.as_str())
            .collect::<Vec<_>>();
        tuxt_bluetooth::saved_devices(&locators)
            .await
            .map_err(|_| Error::Unavailable)
    }

    async fn scan_live(
        &self,
        updates: tokio::sync::mpsc::Sender<tuxt_bluetooth::Discovery>,
    ) -> Result<(), Error> {
        tuxt_bluetooth::scan_live(updates)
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
        new_only: bool,
    ) -> Result<tuxt_bluetooth::PairOutcome, Error> {
        self.interactive(route.locator.clone(), route.scope, prompt, new_only)
            .await
            .map_err(|_| Error::Offline)
    }
    async fn permission_setup(&self, route: &Route) -> Result<(), Error> {
        self.permission_setup(route.locator.clone(), route.scope)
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
