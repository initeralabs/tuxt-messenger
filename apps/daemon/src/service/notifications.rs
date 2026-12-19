// SPDX-License-Identifier: MPL-2.0

use super::*;
use std::collections::HashMap;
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
    // Reading the message and resolving the notification service can both
    // take time. Fail closed if the screen locked in the meantime.
    if body != PRIVATE && !unlocked(bus).await {
        body = PRIVATE.into();
    }
    // No action, stable identity or inline reply capability leaves the daemon.
    let hints = HashMap::from([("transient", Hint::Bool(true))]);
    let _: u32 = proxy
        .call(
            "Notify",
            &(
                "Tuxt Messenger",
                0u32,
                "",
                "Tuxt Messenger",
                body,
                Vec::<String>::new(),
                hints,
                5000i32,
            ),
        )
        .await?;
    Ok(())
}

pub(super) async fn incoming(store: &Store, id: MessageId) {
    let mode = std::env::var("TUXT_NOTIFICATIONS").unwrap_or_default();
    if mode != "off" {
        // Keep selection pinned until handoff, never let a desktop stall sync.
        let _ = timeout(Duration::from_millis(400), async {
            let bus = Connection::session().await?;
            notify(&bus, &mode, store.message(id)).await
        })
        .await;
    }
}

#[cfg(test)]
mod tests;
