// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]

mod exchange;
mod transport;
use std::{
    io::{self, IsTerminal},
    process::{Command, ExitCode, Stdio},
};
use tokio::{
    sync::{mpsc, oneshot},
    time::{Duration, timeout},
};
use tuxt_map::{Client, Mailbox};
use tuxt_obex::session::Limits;
type Result<T> = std::result::Result<T, &'static str>;

fn hidden(label: &'static str) -> Result<String> {
    let reply = Command::new("/usr/bin/systemd-ask-password")
        .args(["--echo=no", "--timeout=120", "-n", label])
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|_| "private prompt unavailable")?;
    if !reply.status.success() || reply.stdout.is_empty() {
        return Err("input cancelled");
    }
    String::from_utf8(reply.stdout).map_err(|_| "invalid input")
}

fn stage(error: tuxt_map::Error, folder: &'static str) -> &'static str {
    use tuxt_map::Error;
    use tuxt_obex::Error as Obex;
    match error {
        Error::Navigation(depth, e) => {
            eprintln!("SETPATH {e}");
            match depth {
                0 => "telecom",
                1 => "msg",
                _ => folder,
            }
        }
        Error::Obex(Obex::Refused(_)) => "MAP CONNECT refused",
        Error::Obex(Obex::Timeout) => "MAP CONNECT timeout",
        Error::Obex(Obex::TruncatedPacket | Obex::Io(_)) => "MAP CONNECT link loss",
        _ => "MAP CONNECT protocol",
    }
}

async fn run() -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() || !io::stderr().is_terminal() {
        return Err("private terminal required");
    }
    let mode = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [mode] if matches!(mode.as_str(), "check" | "recover" | "initial" | "reconnect") => {
            mode.clone()
        }
        _ => return Err("expected check, recover, initial or reconnect"),
    };
    println!("Sync Contacts must be OFF. Show Notifications must be ON. No BLE pairing.");
    let pending = if matches!(mode.as_str(), "check" | "recover") {
        None
    } else {
        Some(exchange::prepare()?)
    };
    let id = hidden("Paired phone alias or address (hidden)")?;
    let session = bluer::Session::new().await.map_err(|_| "BlueZ session")?;
    let addr = transport::paired(&session, &id).await?;
    if mode == "recover" {
        let stream = timeout(Duration::from_secs(30), transport::open(addr))
            .await
            .map_err(|_| "discovery timeout")??;
        let mut client = Client::connect(stream, Limits::default(), Mailbox::Inbox)
            .await
            .map_err(|e| stage(e, "inbox"))?;
        let result = exchange::recover(&mut client).await;
        let closed = client.disconnect().await;
        result?;
        closed.map_err(|_| "disconnect")?;
        println!("RECOVERY PASS (no message sent)");
        return Ok(());
    }
    let profile = transport::register(&session).await?;
    println!("MNS registered");
    if mode == "reconnect" {
        transport::wait_for_drop(&session, addr).await?;
    }
    let (tx, rx) = oneshot::channel();
    let (events, mut incoming) = mpsc::channel(17);
    let listener = tokio::spawn(transport::listen(profile, addr, tx, events));
    let stream = timeout(Duration::from_secs(30), transport::open(addr))
        .await
        .map_err(|_| "discovery timeout")??;
    let mut client = Client::connect(stream, Limits::default(), Mailbox::Inbox)
        .await
        .map_err(|e| stage(e, "inbox"))?;
    println!("MAP connected");
    client
        .notifications(true)
        .await
        .map_err(|_| "notification registration")?;
    let result: Result<()> = async {
        timeout(Duration::from_secs(35), rx)
            .await
            .map_err(|_| "MNS callback timeout")?
            .map_err(|_| "MNS callback handshake")?;
        println!("MNS connected");
        client.previews(1, 1).await.map_err(|_| "inbox listing")?;
        println!("Inbox listing parsed");
        Ok(())
    }
    .await;
    let result = if result.is_ok() {
        client = client
            .select(Mailbox::Outbox)
            .await
            .map_err(|e| stage(e, "outbox"))?;
        println!("Outbox selected");
        let submitted = if let Some((attempt, text)) = pending {
            exchange::send(&mut client, attempt, text, &incoming).await
        } else {
            Ok(())
        };
        if submitted.is_ok() {
            client = client
                .select(Mailbox::Inbox)
                .await
                .map_err(|e| stage(e, "return to inbox"))?;
            if mode == "check" {
                Ok(())
            } else {
                exchange::verify(&mut client, &mut incoming).await
            }
        } else {
            submitted
        }
    } else {
        result
    };
    let cleanup = client.notifications(false).await;
    let closed = client.disconnect().await;
    listener.abort();
    result?;
    cleanup.map_err(|_| "notification cleanup")?;
    closed.map_err(|_| "disconnect")?;
    if mode == "check" {
        println!("CHECK PASS (no message sent)");
    } else {
        println!("EXCHANGE PASS");
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|_| eprintln!("STOP internal error")));
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(stage) => {
            eprintln!("STOP {stage}");
            ExitCode::FAILURE
        }
    }
}
