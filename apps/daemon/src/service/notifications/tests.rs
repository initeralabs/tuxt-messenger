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

struct Notifications(mpsc::UnboundedSender<String>);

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
            || !actions.is_empty()
            || hints.len() != 1
            || hints.get("transient").and_then(|v| bool::try_from(v).ok()) != Some(true)
            || expiry != 5000
        {
            return Err(zbus::fdo::Error::InvalidArgs(
                "Unexpected alert fields".into(),
            ));
        }
        self.0.send(body).unwrap();
        Ok(1)
    }
}

async fn check(
    client: &Connection,
    alerts: &mut mpsc::UnboundedReceiver<String>,
    mode: &str,
    message: &tuxt_core::Message,
    expected: &str,
) {
    notify(client, mode, async {
        Ok(Some(tuxt_core::Message::received(message.original.clone())))
    })
    .await
    .unwrap();
    assert!(alerts.try_recv().unwrap() == expected);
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
        .serve_at("/org/freedesktop/Notifications", Notifications(tx))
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
    notify(&client, "full", async {
        locked.store(true, Ordering::Relaxed);
        Ok(Some(tuxt_core::Message::received(message.original.clone())))
    })
    .await
    .unwrap();
    assert!(alerts.try_recv().unwrap() == PRIVATE);
    locked.store(false, Ordering::Relaxed);
    message.original.suspected_group = true;
    for mode in ["sender", "full"] {
        check(&client, &mut alerts, mode, &message, "New message").await;
    }
}
