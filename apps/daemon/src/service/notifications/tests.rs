// SPDX-License-Identifier: MPL-2.0

use super::*;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};
use zbus::{connection::Builder, zvariant::OwnedValue};

struct Bus {
    child: Child,
    _dir: tempfile::TempDir,
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn private_bus() -> (Bus, String) {
    // No service directories or activation. Never consult the session bus.
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let config = dir.path().join("bus.conf");
    std::fs::write(
        &config,
        format!(
            r#"<busconfig>
        <listen>unix:path={}/bus</listen>
        <policy context="default">
            <allow user="*"/>
            <allow own="*"/>
            <allow send_destination="*"/>
            <allow receive_sender="*"/>
        </policy>
    </busconfig>"#,
            dir.path().display()
        ),
    )
    .unwrap();
    let mut bus = Bus {
        child: Command::new("dbus-daemon")
            .args(["--nofork", "--print-address=1", "--config-file"])
            .arg(config)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
        _dir: dir,
    };
    let mut address = String::new();
    BufReader::new(bus.child.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    assert!(address.starts_with("unix:"));
    (bus, address.trim().to_owned())
}

struct ScreenSaver(Arc<AtomicBool>);

#[zbus::interface(name = "org.freedesktop.ScreenSaver")]
impl ScreenSaver {
    fn get_active(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

struct Alert {
    body: String,
    transient: bool,
}

impl Alert {
    fn check(self, expected: &str, transient: bool) {
        assert!(self.body == expected);
        assert_eq!(self.transient, transient);
    }
}

struct Notifications(mpsc::UnboundedSender<Alert>, bool);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app: String,
        replaces_id: u32,
        icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expiry: i32,
    ) -> zbus::fdo::Result<u32> {
        if app != "Tuxt Messenger"
            || replaces_id != 0
            || !icon.is_empty()
            || summary != "Tuxt Messenger"
            || (if self.1 {
                actions != ["default", "Open"]
            } else {
                !actions.is_empty()
            })
            || (!hints.is_empty()
                && (hints.len() != 1
                    || hints.get("transient").and_then(|v| bool::try_from(v).ok()) != Some(true)))
            || expiry != 5000
        {
            return Err(zbus::fdo::Error::InvalidArgs(
                "Unexpected alert fields".into(),
            ));
        }
        self.0
            .send(Alert {
                body,
                transient: !hints.is_empty(),
            })
            .unwrap();
        Ok(1)
    }
}

async fn check(
    client: &Connection,
    alerts: &mut mpsc::UnboundedReceiver<Alert>,
    mode: &str,
    message: &tuxt_core::Message,
    expected: &str,
) {
    notify(client, mode, None, async {
        Ok(Some(tuxt_core::Message::received(message.original.clone())))
    })
    .await
    .unwrap();
    alerts
        .try_recv()
        .unwrap()
        .check(expected, mode != "private");
    assert!(alerts.is_empty());
}

#[tokio::test]
async fn desktop_receives_only_opted_in_previews_when_unlocked() {
    let (_bus, address) = private_bus();
    let (tx, mut alerts) = mpsc::unbounded_channel();
    let desktop = Builder::address(address.as_str())
        .unwrap()
        .name("org.freedesktop.Notifications")
        .unwrap()
        .serve_at("/org/freedesktop/Notifications", Notifications(tx, false))
        .unwrap()
        .build()
        .await
        .unwrap();
    let client = Builder::address(address.as_str())
        .unwrap()
        .build()
        .await
        .unwrap();
    let sender = Uuid::now_v7().to_string();
    let mut message = tuxt_core::Message::received(tuxt_core::Evidence {
        body: "<>\n&".into(),
        sender: Some(sender.clone()),
        alternate_sender: None,
        service: tuxt_core::Service::Unknown,
        source_ms: None,
        observed_ms: 1,
        suspected_group: false,
    });

    // Private history is generic even without a lock service.
    check(&client, &mut alerts, "private", &message, PRIVATE).await;
    // The screensaver service is absent.
    for mode in ["sender", "full"] {
        check(&client, &mut alerts, mode, &message, "New message").await;
    }
    let locked = Arc::new(AtomicBool::new(true));
    desktop
        .object_server()
        .at("/org/freedesktop/ScreenSaver", ScreenSaver(locked.clone()))
        .await
        .unwrap();
    desktop
        .request_name("org.freedesktop.ScreenSaver")
        .await
        .unwrap();
    for mode in ["sender", "full"] {
        check(&client, &mut alerts, mode, &message, "New message").await;
    }
    locked.store(false, Ordering::Relaxed);
    for mode in ["", "private", "other"] {
        check(&client, &mut alerts, mode, &message, "New message").await;
    }
    check(&client, &mut alerts, "full", &message, "&lt;&gt;&amp;").await;
    check(&client, &mut alerts, "sender", &message, &sender).await;
    notify(&client, "full", None, async {
        locked.store(true, Ordering::Relaxed);
        Ok(Some(tuxt_core::Message::received(message.original.clone())))
    })
    .await
    .unwrap();
    alerts.try_recv().unwrap().check(PRIVATE, true);
    locked.store(false, Ordering::Relaxed);
    message.original.suspected_group = true;
    for mode in ["sender", "full"] {
        check(&client, &mut alerts, mode, &message, "New message").await;
    }
}

struct Application(mpsc::UnboundedSender<()>);
#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, platform_data: HashMap<String, OwnedValue>) {
        assert!(platform_data.is_empty());
        self.0.send(()).unwrap();
    }
}

#[tokio::test]
async fn private_click_opens_once_without_sending_identity_over_the_bus() {
    let (_bus, address) = private_bus();
    let (tx, mut alerts) = mpsc::unbounded_channel();
    let (activated, mut events) = mpsc::unbounded_channel();
    let desktop = Builder::address(address.as_str())
        .unwrap()
        .name("org.freedesktop.Notifications")
        .unwrap()
        .name("org.tuxt.Messenger")
        .unwrap()
        .serve_at("/org/freedesktop/Notifications", Notifications(tx, true))
        .unwrap()
        .serve_at("/org/tuxt/Messenger", Application(activated))
        .unwrap()
        .build()
        .await
        .unwrap();
    let client = Builder::address(address.as_str())
        .unwrap()
        .build()
        .await
        .unwrap();
    let state = Arc::new(Mutex::new(State::default()));
    let id = MessageId(Uuid::now_v7());
    let action = Action {
        isolated_activation: None,
        state: state.clone(),
        revision: 1,
        id,
        _permit: Arc::new(tokio::sync::Semaphore::new(1))
            .try_acquire_owned()
            .unwrap(),
    };
    notify(&client, "private", Some(action), async { Ok(None) })
        .await
        .unwrap();
    alerts.try_recv().unwrap().check(PRIVATE, false);
    for (alert, key) in [(2u32, "default"), (1, "reply"), (1, "default")] {
        desktop
            .emit_signal(
                None::<&str>,
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
                "ActionInvoked",
                &(alert, key),
            )
            .await
            .unwrap();
    }
    assert!(
        timeout(Duration::from_secs(2), events.recv())
            .await
            .unwrap()
            .is_some()
    );
    let mut state = state.lock().await;
    let session = Arc::new(());
    assert!(state.update(1, &session, None) == Some(id));
    assert!(state.update(1, &session, None).is_none());
}

#[test]
fn focus_and_activation_are_scoped_and_expire() {
    let mut state = State::default();
    let session = Arc::new(());
    let focus = Some(Uuid::now_v7().to_string());
    state.update(1, &session, focus.clone());
    state.update(1, &session, focus.clone());
    assert_eq!(state.claims.len(), 1);
    state.claims[0].until = Instant::now();
    state.prune(1);
    assert!(state.claims.is_empty());
    state.update(1, &session, focus.clone());
    let id = MessageId(Uuid::now_v7());
    state.pending = Some((1, id, Instant::now() + Duration::from_secs(1)));
    assert!(state.update(2, &session, None).is_none());
    assert!(state.claims.is_empty());
    state.pending = Some((2, id, Instant::now()));
    assert!(state.update(2, &session, focus).is_none());
    drop(session);
    state.prune(2);
    assert!(state.claims.is_empty());
}

#[tokio::test]
async fn preview_choice_persists_and_bad_configuration_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let desktop = Desktop::new(dir.path());
    assert!(desktop.configure(Some("sender".into())).await.unwrap() == "sender");
    assert!(desktop.configure(Some("invalid".into())).await == Err(Error::Invalid));
    let reopened = Desktop::new(dir.path());
    assert!(reopened.configure(None).await.unwrap() == "sender");
    fs::write(&desktop.file, "bad").unwrap();
    assert!(Desktop::new(dir.path()).configure(None).await.unwrap() == "off");
}

// Explicit operator check only. The real bus never receives Activate.
#[tokio::test]
#[ignore = "private desktop via tools/m4-alert.bash"]
async fn operator_desktop_alert() {
    let mode = std::env::var("TUXT_CHECK_ALERT").unwrap();
    assert!(matches!(mode.as_str(), "click" | "locked" | "fixture"));
    let (_bus, address) = private_bus();
    let (activated, mut events) = mpsc::unbounded_channel();
    let (tx, mut alerts) = mpsc::unbounded_channel();
    let application = Builder::address(address.as_str())
        .unwrap()
        .name("org.tuxt.Messenger")
        .unwrap()
        .serve_at("/org/tuxt/Messenger", Application(activated))
        .unwrap()
        .name("org.freedesktop.Notifications")
        .unwrap()
        .serve_at("/org/freedesktop/Notifications", Notifications(tx, true))
        .unwrap()
        .build()
        .await
        .unwrap();
    let isolated = Builder::address(address.as_str())
        .unwrap()
        .build()
        .await
        .unwrap();
    let desktop = if mode == "fixture" {
        isolated.clone()
    } else {
        Connection::session().await.unwrap()
    };
    if mode == "locked" {
        assert!(!unlocked(&desktop).await, "unsafe lock indication");
        notify(&desktop, "full", None, async {
            panic!("unexpected preview load")
        })
        .await
        .unwrap();
        return;
    }
    let state = Arc::new(Mutex::new(State::default()));
    let id = MessageId(Uuid::now_v7());
    let action = Action {
        isolated_activation: Some(isolated),
        state: state.clone(),
        revision: 1,
        id,
        _permit: Arc::new(tokio::sync::Semaphore::new(1))
            .try_acquire_owned()
            .unwrap(),
    };
    notify(&desktop, "private", Some(action), async {
        panic!("unexpected preview load")
    })
    .await
    .unwrap();
    if mode == "fixture" {
        alerts.try_recv().unwrap().check(PRIVATE, false);
        application
            .emit_signal(
                None::<&str>,
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
                "ActionInvoked",
                &(1u32, "default"),
            )
            .await
            .unwrap();
    }
    assert!(
        timeout(Duration::from_secs(11), events.recv())
            .await
            .unwrap()
            .is_some()
    );
    let mut state = state.lock().await;
    let session = Arc::new(());
    assert!(state.update(1, &session, None) == Some(id));
    assert!(state.update(1, &session, None).is_none());
}

// A private activation bus starts the actual GTK client. Only the generic
// alert can cross to the operator's notification server.
#[tokio::test]
#[ignore = "offline operator check via tools/m4-routing.bash"]
async fn operator_gui_routing() {
    use crate::{
        paths::Instance,
        server,
        tests::{Fake, incoming},
    };
    let root = std::env::var("XDG_RUNTIME_DIR").unwrap();
    assert!(root.starts_with("/dev/shm/tuxt-check-"));
    assert_eq!(
        std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap(),
        format!("unix:path={root}/session")
    );
    let instance = Instance::bind(Path::new(&root), Path::new(&root)).unwrap();
    let fake = Arc::new(Fake::default());
    let service = Arc::new(Service::new(
        instance.data.clone(),
        fake.clone(),
        fake.clone(),
    ));
    let policy = Arc::new(Policy::local(
        std::env::var("TUXT_ROUTING_BIN").unwrap().into(),
    ));
    service.open(Mode::Create, false).await.unwrap();
    let mut session = Session::default();
    session.version = 1;
    service
        .handle(
            Method::Pair {
                locator: Uuid::now_v7().to_string(),
            },
            &policy,
            &mut session,
        )
        .await
        .unwrap();
    let (tx, rx) = mpsc::channel(2);
    let target = "routing@example.invalid";
    for (index, address) in [target, "other@example.invalid"].iter().enumerate() {
        let mut observation = incoming(&fake);
        observation.evidence.sender = Some((*address).into());
        observation.evidence.body = "Synthetic routing check".into();
        observation.evidence.observed_ms += index as i64;
        observation.checkpoint += index as u64;
        tx.send(Event::Observation {
            live: false,
            generation: 0,
            observation,
        })
        .await
        .unwrap();
    }
    drop(tx);
    service.receive(rx).await;
    session.version = 2;
    let snapshot = service
        .handle(Method::Conversations, &policy, &mut session)
        .await
        .unwrap();
    let rows = snapshot["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let revision = snapshot["revision"].as_i64().unwrap();
    let id = rows.iter().find(|row| row["address"] == target).unwrap()["message_id"]
        .as_str()
        .unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let api = service.clone();
    let task = tokio::spawn(async move {
        server::serve(&instance.listener, api, policy, async {
            let _ = stopped.await;
            Ok(())
        })
        .await
        .unwrap();
    });
    let isolated = Connection::session().await.unwrap();
    let (tx, mut alerts) = mpsc::unbounded_channel();
    let desktop = match std::env::var("TUXT_ROUTING_ALERT") {
        Ok(address) => Builder::address(address.as_str())
            .unwrap()
            .build()
            .await
            .unwrap(),
        Err(_) => Builder::session()
            .unwrap()
            .name("org.freedesktop.Notifications")
            .unwrap()
            .serve_at("/org/freedesktop/Notifications", Notifications(tx, true))
            .unwrap()
            .build()
            .await
            .unwrap(),
    };
    let make_action = || Action {
        isolated_activation: Some(isolated.clone()),
        state: service.desktop.state.clone(),
        revision,
        id: MessageId(Uuid::parse_str(id).unwrap()),
        _permit: service
            .desktop
            .listeners
            .clone()
            .try_acquire_owned()
            .unwrap(),
    };
    let fixture = std::env::var_os("TUXT_ROUTING_ALERT").is_none();
    let bus = if fixture {
        Connection::session().await.unwrap()
    } else {
        desktop.clone()
    };
    let privacy = std::env::var("TUXT_ROUTING_PRIVACY").unwrap_or_default();
    if privacy.is_empty() {
        notify(&bus, "private", Some(make_action()), async {
            panic!("preview requested")
        })
        .await
        .unwrap();
        if fixture {
            alerts.try_recv().unwrap().check(PRIVATE, false);
            desktop
                .emit_signal(
                    None::<&str>,
                    "/org/freedesktop/Notifications",
                    "org.freedesktop.Notifications",
                    "ActionInvoked",
                    &(1u32, "default"),
                )
                .await
                .unwrap();
        }
    } else {
        // Start the installed client before the lock, without a desktop click.
        assert!(matches!(privacy.as_str(), "locked" | "history"));
        make_action().activate(&isolated).await;
    }
    // Activation alone is insufficient. Require the authenticated GTK
    // client to report the intended direct thread visible and active.
    timeout(Duration::from_secs(28), async {
        loop {
            let state = service.desktop.state.lock().await;
            if state.pending.is_none()
                && state
                    .claims
                    .iter()
                    .any(|c| c.revision == revision && c.address == target)
            {
                break;
            }
            drop(state);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    if !privacy.is_empty() {
        let locked = privacy == "locked";
        if fixture {
            desktop
                .object_server()
                .at(
                    "/org/freedesktop/ScreenSaver",
                    ScreenSaver(Arc::new(AtomicBool::new(locked))),
                )
                .await
                .unwrap();
            desktop
                .request_name("org.freedesktop.ScreenSaver")
                .await
                .unwrap();
        } else {
            let root = Path::new(&root);
            fs::write(root.join("ready"), []).unwrap();
            timeout(Duration::from_secs(150), async {
                while !root.join("submit").exists() {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .unwrap();
        }
        if locked {
            assert!(!unlocked(&bus).await, "unsafe lock indication");
        }
        notify(
            &bus,
            if locked { "full" } else { "private" },
            Some(make_action()),
            async { panic!("unexpected preview load") },
        )
        .await
        .unwrap();
        if fixture {
            alerts.try_recv().unwrap().check(PRIVATE, locked);
        } else {
            fs::write(Path::new(&root).join("submitted"), []).unwrap();
        }
    }
    if !fixture {
        tokio::time::sleep(Duration::from_secs(12)).await;
    }
    stop.send(()).unwrap();
    task.await.unwrap();
    service.shutdown().await.unwrap();
}
