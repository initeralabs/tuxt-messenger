// SPDX-License-Identifier: MPL-2.0

use super::*;
use futures_lite::StreamExt;
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::Weak,
    time::Instant,
};
use zbus::{Connection, Proxy, zvariant::Value as Hint};

const PRIVATE: &str = "New message";

fn preview(mode: &str, message: &tuxt_core::Message) -> String {
    if message.status() == tuxt_core::Status::Ambiguous {
        return PRIVATE.into();
    }
    let text = match mode {
        "sender" => message.original.sender.as_deref().unwrap_or(PRIVATE),
        "full" => &message.original.body,
        _ => PRIVATE,
    };
    text.chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

async fn unlocked(bus: &Connection) -> bool {
    let Ok(proxy) = Proxy::new(
        bus,
        "org.freedesktop.ScreenSaver",
        "/org/freedesktop/ScreenSaver",
        "org.freedesktop.ScreenSaver",
    )
    .await
    else {
        return false;
    };
    matches!(proxy.call::<_, _, bool>("GetActive", &()).await, Ok(false))
}

async fn notify(
    bus: &Connection,
    mode: &str,
    action: Option<Action>,
    load: impl Future<Output = Result<Option<tuxt_core::Message>, StorageError>>,
) -> zbus::Result<()> {
    let mut body = if matches!(mode, "sender" | "full") && unlocked(bus).await {
        let Ok(Some(message)) = load.await else {
            return Ok(());
        };
        preview(mode, &message)
    } else {
        PRIVATE.into()
    };
    let proxy = Proxy::new(
        bus,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await?;
    let mut actions = Vec::<String>::new();
    let listener = if let Some(action) = action {
        let signals = proxy.receive_all_signals().await?;
        actions.extend(["default".into(), "Open".into()]);
        Some((action, signals))
    } else {
        None
    };
    // Reading the message and resolving the notification service can both
    // take time. Fail closed if the screen locked in the meantime.
    if body != PRIVATE && !unlocked(bus).await {
        body = PRIVATE.into();
    }
    // No stable identity or inline reply capability leaves the daemon.
    // Allow desktop history only for explicitly generic alerts. Keep
    // preview modes transient even when lock checks redact the body.
    let mut hints = HashMap::new();
    if mode != "private" {
        hints.insert("transient", Hint::Bool(true));
    }
    let reply = proxy
        .call_method(
            "Notify",
            &(
                "Tuxt Messenger",
                0u32,
                "",
                "Tuxt Messenger",
                body,
                actions,
                hints,
                5000i32,
            ),
        )
        .await?;
    let id: u32 = reply.body().deserialize()?;
    if let Some((action, mut signals)) = listener {
        // A replacement notification server can recycle the same numeric ID.
        let Some(owner) = reply.header().sender().map(|s| s.to_owned()) else {
            return Ok(());
        };
        let bus = bus.clone();
        tokio::spawn(async move {
            let _ = timeout(Duration::from_secs(10), async {
                while let Some(signal) = signals.next().await {
                    let header=signal.header();
                    if header.sender()!=Some(&owner) {
                        continue;
                    }
                    match header.member().map(|member|member.as_str()) {
                        Some("NotificationClosed") if matches!(signal.body().deserialize::<(u32,u32)>(),Ok((alert,_)) if alert==id)=>break,
                        Some("ActionInvoked") if matches!(signal.body().deserialize::<(u32,&str)>(),Ok((alert,"default")) if alert==id)=>{
                            action.activate(&bus).await;
                            break;
                        }
                        _=>()
                    }
                }
            })
            .await;
        });
    }
    Ok(())
}

struct Claim {
    client: Weak<()>,
    revision: i64,
    until: Instant,
    address: String,
}

#[derive(Default)]
struct State {
    claims: Vec<Claim>,
    pending: Option<(i64, MessageId, Instant)>,
}

impl State {
    fn prune(&mut self, revision: i64) {
        self.claims.retain(|c| {
            c.revision == revision && c.until > Instant::now() && c.client.upgrade().is_some()
        });
    }

    fn update(
        &mut self,
        revision: i64,
        client: &Arc<()>,
        focus: Option<String>,
    ) -> Option<MessageId> {
        self.prune(revision);
        let client = Arc::downgrade(client);
        self.claims.retain(|c| !c.client.ptr_eq(&client));
        if let Some(address) = focus {
            self.claims.push(Claim {
                client,
                revision,
                address,
                until: Instant::now() + Duration::from_secs(7),
            });
        }
        let (target, id, until) = self.pending.take()?;
        (target == revision && until > Instant::now()).then_some(id)
    }
}

struct Action {
    #[cfg(test)]
    isolated_activation: Option<Connection>,
    state: Arc<Mutex<State>>,
    revision: i64,
    id: MessageId,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl Action {
    async fn activate(self, bus: &Connection) {
        self.state.lock().await.pending = Some((
            self.revision,
            self.id,
            Instant::now() + Duration::from_secs(20),
        ));
        #[cfg(test)]
        let bus = self.isolated_activation.as_ref().unwrap_or(bus);
        if let Ok(app) = Proxy::new(
            bus,
            "org.tuxt.Messenger",
            "/org/tuxt/Messenger",
            "org.freedesktop.Application",
        )
        .await
        {
            let _: zbus::Result<()> = app.call("Activate", &(HashMap::<&str, Hint>::new(),)).await;
        }
    }
}

pub(super) struct Desktop {
    state: Arc<Mutex<State>>,
    mode: Mutex<String>,
    file: PathBuf,
    listeners: Arc<tokio::sync::Semaphore>,
}

fn valid_mode(mode: &str) -> bool {
    matches!(mode, "off" | "private" | "sender" | "full")
}

fn read_preference(path: &Path) -> std::io::Result<String> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.mode() & 0o7777 != 0o600
        || meta.nlink() != 1
    {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut mode = String::new();
    file.take(8).read_to_string(&mut mode)?;
    Ok(mode)
}

impl Desktop {
    pub(super) fn new(dir: &Path) -> Self {
        let file = dir.join("notifications");
        let mode = match read_preference(&file) {
            Ok(mode) if valid_mode(&mode) => mode,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::env::var("TUXT_NOTIFICATIONS")
                    .ok()
                    .filter(|v| valid_mode(v))
                    .unwrap_or_else(|| "private".into())
            }
            _ => "off".into(),
        };
        Self {
            state: Default::default(),
            mode: Mutex::new(mode),
            file,
            listeners: Arc::new(tokio::sync::Semaphore::new(16)),
        }
    }

    async fn configure(&self, update: Option<String>) -> Result<String, Error> {
        let mut mode = self.mode.lock().await;
        if let Some(value) = update {
            if !valid_mode(&value) {
                return Err(Error::Invalid);
            }
            let temp = self.file.with_extension(Uuid::now_v7().to_string());
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temp)
                .map_err(|_| Error::Unavailable)?;
            if out
                .write_all(value.as_bytes())
                .and_then(|()| out.sync_all())
                .and_then(|()| fs::rename(&temp, &self.file))
                .is_err()
            {
                let _ = fs::remove_file(temp);
                return Err(Error::Unavailable);
            }
            *mode = value;
        }
        Ok(mode.clone())
    }

    pub(super) async fn sync(
        &self,
        store: &Store,
        revision: i64,
        client: &Arc<()>,
        focus: Option<String>,
        update: Option<String>,
    ) -> Reply {
        if focus
            .as_ref()
            .is_some_and(|f| f.len() > 254 || f.trim().is_empty())
        {
            return Err(Error::Invalid);
        }
        let mode = self.configure(update).await?;
        let pending = self.state.lock().await.update(revision, client, focus);
        // Resolve only inside an authorized, unlocked, revision-checked SDK request.
        let activation = match pending {
            Some(id) => store
                .message(id)
                .await
                .map_err(storage)?
                .filter(|m| m.status() == tuxt_core::Status::Received)
                .and_then(|m| m.original.sender),
            None => None,
        };
        Ok(json!({"revision":revision,"mode":mode,"activation":activation}))
    }

    pub(super) async fn incoming(&self, store: &Store, id: MessageId) {
        let _ = timeout(Duration::from_millis(400), async {
            let mode = self.mode.lock().await;
            if *mode == "off" {
                return;
            }
            let Ok(registry) = store.registry().await else {
                return;
            };
            let revision = registry.revision;
            let mut state = self.state.lock().await;
            state.prune(revision);
            if !state.claims.is_empty()
                && let Ok(Some(message)) = store.message(id).await
                && message.status() == tuxt_core::Status::Received
                && state
                    .claims
                    .iter()
                    .any(|c| Some(&c.address) == message.original.sender.as_ref())
            {
                return;
            }
            drop(state);
            let Ok(bus) = Connection::session().await else {
                return;
            };
            let installed =
                std::env::current_exe().is_ok_and(|exe| exe.with_file_name("tuxt-gui").is_file());
            let action = if installed {
                self.listeners
                    .clone()
                    .try_acquire_owned()
                    .ok()
                    .map(|permit| Action {
                        #[cfg(test)]
                        isolated_activation: None,
                        state: self.state.clone(),
                        revision,
                        id,
                        _permit: permit,
                    })
            } else {
                None
            };
            let _ = notify(&bus, &mode, action, store.message(id)).await;
        })
        .await;
    }
}

#[cfg(test)]
mod tests;
