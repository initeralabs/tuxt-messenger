// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::collections::HashMap;
use tuxt_bluetooth::Discovery;
use tuxt_storage::Registry;

pub(super) struct Names {
    updated: Instant,
    by_device: HashMap<Uuid, Option<String>>,
}

// A missing property or an interrupted read is not evidence of a removed bond.
fn saved_name(route: &Route, found: Option<&Discovery>, cache: Option<&Names>) -> Option<String> {
    if let Some(snapshot) = found {
        match snapshot
            .devices
            .iter()
            .find(|device| device.locator.eq_ignore_ascii_case(&route.locator))
        {
            Some(device) if !device.paired => return None,
            Some(device) if !device.name.trim().is_empty() => return Some(device.name.clone()),
            None if !snapshot.incomplete => return None,
            _ => {}
        }
    }
    cache?.by_device.get(&route.scope.device)?.clone()
}

impl Service {
    // Frontends poll Devices frequently. Only retain hints for saved devices,
    // including misses, and never delay an explicit scan for a background read.
    pub(super) async fn saved_names(&self, registry: &Registry) -> HashMap<Uuid, Option<String>> {
        if registry.routes.is_empty() {
            return HashMap::new();
        }
        let mut cache = self.device_names.lock().await;
        if let Some(names) = cache.as_ref()
            && names.updated.elapsed() < Duration::from_secs(5)
            && registry
                .routes
                .iter()
                .all(|r| names.by_device.contains_key(&r.scope.device))
        {
            return names.by_device.clone();
        }

        // Passive property reads never start an inquiry or change its filter.
        let found = timeout(
            Duration::from_millis(500),
            self.phone.saved_devices(&registry.routes),
        )
        .await
        .ok()
        .and_then(Result::ok);
        let mut by_device = HashMap::new();
        for route in &registry.routes {
            let name = saved_name(route, found.as_ref(), cache.as_ref());
            by_device.insert(route.scope.device, name);
        }
        *cache = Some(Names {
            updated: Instant::now(),
            by_device: by_device.clone(),
        });
        by_device
    }
}

#[derive(Default)]
pub(crate) struct Session {
    pub(super) lifetime: Arc<()>,
    pub version: u32,
    revision: Option<i64>,
    locked_hello: bool,
    pub(super) scan: Option<Scan>,
}

// Dropping the session aborts its single producer and releases the
// discovery lock. A slow reader can buffer at most one snapshot.
pub(super) struct Scan {
    pub updates: mpsc::Receiver<tuxt_bluetooth::Discovery>,
    pub worker: tokio::task::JoinSet<Result<(), Error>>,
}

impl Session {
    pub(super) fn validate(&mut self, registry: &Registry, method: &Method) -> Result<(), Error> {
        let multiple = registry.routes.len() > 1;
        if self.version == 1
            && (multiple
                || matches!(
                    method,
                    Method::Desktop { .. }
                        | Method::RefreshContactsWithEmail { .. }
                        | Method::Devices
                        | Method::ScanNext { .. }
                        | Method::Discover { .. }
                        | Method::PairInteractive { .. }
                        | Method::ReleaseSetup { .. }
                        | Method::ResumePermissionSetup { .. }
                        | Method::PairNew { .. }
                        | Method::ConfirmPair { .. }
                        | Method::CancelPair { .. }
                        | Method::History { .. }
                        | Method::Drafts { .. }
                        | Method::Outbox { .. }
                        | Method::Receipt { .. }
                        | Method::Draft { .. }
                        | Method::UpdateDraft { .. }
                        | Method::Queue { .. }
                        | Method::SaveDevice { .. }
                        | Method::SelectDevice { .. }
                        | Method::SendScoped { .. }
                        | Method::WatchScoped { .. }
                ))
        {
            return Err(Error::Version);
        }
        if self.revision.is_some_and(|r| r != registry.revision) {
            return Err(Error::Expired);
        }
        // A locked hello cannot see the selection. Only explicit unlock may
        // establish that missing pin once multiple phones exist.
        let unlocking = self.locked_hello && matches!(method, Method::Unlock);
        self.locked_hello = false;
        if self.revision.is_none() && multiple && registry.selected.is_some() && !unlocking {
            return Err(Error::Expired);
        }
        if registry.selected.is_some() {
            self.revision = Some(registry.revision);
        }
        match method {
            Method::Watch { .. } | Method::Send { .. } if multiple => Err(Error::Expired),
            Method::History { revision, .. }
            | Method::ScanNext { revision }
            | Method::Drafts { revision }
            | Method::PairInteractive { revision, .. }
            | Method::ReleaseSetup { revision, .. }
            | Method::ResumePermissionSetup { revision, .. }
            | Method::PairNew { revision, .. }
            | Method::ConfirmPair { revision, .. }
            | Method::CancelPair { revision }
            | Method::Outbox { revision, .. }
            | Method::Receipt { revision, .. }
            | Method::Draft { revision, .. }
            | Method::UpdateDraft { revision, .. }
            | Method::Queue { revision, .. }
            | Method::Desktop { revision, .. }
            | Method::RefreshContactsWithEmail { revision }
            | Method::WatchScoped { revision, .. }
            | Method::SendScoped { revision, .. }
            | Method::SelectDevice { revision, .. }
                if *revision != registry.revision =>
            {
                Err(Error::Expired)
            }
            _ => Ok(()),
        }
    }

    pub(super) fn response(&self, mut value: Value, revision: i64) -> Value {
        if self.version > 1 && value.is_object() {
            value["revision"] = json!(revision);
        }
        value
    }
}

impl Service {
    pub(crate) async fn hello(&self, session: &mut Session, version: u32) -> Reply {
        let history = self.history.read().await;
        if let Some((store, tag)) = history.as_ref()
            && self.check(tag).await.is_ok()
        {
            let registry = store.registry().await.map_err(storage)?;
            if version == 1 && registry.routes.len() > 1 {
                return Err(Error::Version);
            }
            session.revision = registry.selected.map(|_| registry.revision);
        } else {
            session.locked_hello = true;
        }
        session.version = version;
        if version == 1 {
            Ok(json!({"version":1}))
        } else {
            Ok(json!({"version":version,"revision":session.revision}))
        }
    }

    pub(super) async fn change_device(
        &self,
        method: Method,
        session: &mut Session,
        policy: &Policy,
    ) -> Reply {
        // The fair write lock drains old readers (including provider claims)
        // and stops new admissions. Sleeping watches release their read lock.
        let history = self.history.write().await;
        let (store, tag) = history.as_ref().ok_or(Error::Locked)?;
        self.check(tag).await?;
        let registry = store.registry().await.map_err(storage)?;
        session.validate(&registry, &method)?;
        if !policy.can_admin() || self.stopping.load(Ordering::Acquire) {
            return Err(Error::Forbidden);
        }
        match method {
            Method::SaveDevice { .. } if self.observed.is_some() && registry.routes.len() >= 2 => {
                Err(Error::Conflict)
            }
            Method::SaveDevice { locator } => {
                if !tuxt_bluetooth::valid_locator(&locator) {
                    return Err(Error::Invalid);
                }
                // An exact saved locator can be listed again. Never change
                // its binding or select it as a side effect of repeated save.
                if let Some(existing) = registry
                    .routes
                    .iter()
                    .find(|r| r.locator.eq_ignore_ascii_case(&locator))
                {
                    return Ok(
                        json!({"device_id":existing.scope.device.to_string(),"revision":registry.revision}),
                    );
                }
                let route = new_route(locator);
                let id = route.scope.device;
                store.save_route(route).await.map_err(storage)?;
                Ok(json!({"device_id":id.to_string(),"revision":registry.revision}))
            }
            Method::SelectDevice {
                device_id,
                revision,
            } => {
                let id = Uuid::parse_str(&device_id).map_err(|_| Error::Invalid)?;
                let scope = registry
                    .routes
                    .iter()
                    .find(|r| r.scope.device == id)
                    .ok_or(Error::NotFound)?
                    .scope;
                if registry.selected != Some(scope) {
                    self.phone.disconnect().await?;
                    self.check(tag).await?;
                    if !policy.can_admin() || self.stopping.load(Ordering::Acquire) {
                        return Err(Error::Forbidden);
                    }
                    store.select_route(scope, revision).await.map_err(storage)?;
                    if let Some(ids) = &self.observed {
                        ids.lock().await.clear();
                    }
                }
                let current = store.registry().await.map_err(storage)?;
                Ok(json!({"device_id":id.to_string(),"revision":current.revision}))
            }
            _ => Err(Error::Invalid),
        }
    }
}

pub(super) fn new_route(locator: String) -> Route {
    Route {
        locator,
        scope: Scope {
            provider: Uuid::now_v7(),
            account: Uuid::now_v7(),
            device: Uuid::now_v7(),
            store: Uuid::now_v7(),
        },
    }
}

#[test]
fn saved_name_survives_transient_reads_only_for_the_same_device() {
    let route = new_route("fixture".into());
    let previous = Names {
        updated: Instant::now(),
        by_device: HashMap::from([(route.scope.device, Some("Previous".to_owned()))]),
    };
    let lookup = |found: Option<&Discovery>| saved_name(&route, found, Some(&previous));
    assert!(lookup(None).as_deref() == Some("Previous"));
    assert!(saved_name(&new_route(route.locator.clone()), None, Some(&previous)).is_none());

    let mut snapshot = Discovery {
        devices: vec![],
        incomplete: true,
    };
    assert!(lookup(Some(&snapshot)).as_deref() == Some("Previous"));
    snapshot.incomplete = false;
    assert!(lookup(Some(&snapshot)).is_none());
    snapshot.devices.push(tuxt_bluetooth::Candidate {
        locator: route.locator.clone(),
        name: String::new(),
        paired: true,
        phone_class: false,
        signal: false,
    });
    assert!(lookup(Some(&snapshot)).as_deref() == Some("Previous"));
    snapshot.devices[0].name = "Renamed".into();
    assert!(lookup(Some(&snapshot)).as_deref() == Some("Renamed"));
    snapshot.devices[0].paired = false;
    assert!(lookup(Some(&snapshot)).is_none());
}
