// SPDX-License-Identifier: MPL-2.0

//! One private local check. Only the exit status crosses the script boundary.
#![forbid(unsafe_code)]

use std::{io::Read, process::ExitCode, time::Duration};
use tuxt_bluetooth::{
    InboxCheckError, check_folder_round_trip, check_inbox, check_inbox_listing,
    check_inbox_overlap, check_inbox_sessions, check_inbox_size, check_notifications,
};

enum Mode {
    Navigation,
    Size,
    Listing,
    Overlap,
    Sessions,
    FolderRoundTrip,
    Notifications,
}

async fn run(selector: &str, mode: Mode) -> Result<(), u8> {
    let session = bluer::Session::new().await.map_err(|_| 10)?;
    let adapter = session.default_adapter().await.map_err(|_| 10)?;
    if !adapter.is_powered().await.map_err(|_| 10)? {
        return Err(10);
    }

    // Address-like input must never fall back to an alias.
    let mut found = None;
    for address in adapter.device_addresses().await.map_err(|_| 10)? {
        let device = adapter.device(address).map_err(|_| 10)?;
        if !device.is_paired().await.map_err(|_| 10)? {
            continue;
        }
        let matches = if selector.contains(':') {
            address.to_string().eq_ignore_ascii_case(selector)
        } else {
            device.alias().await.map_err(|_| 10)? == selector
        };
        if matches && found.replace(device).is_some() {
            return Err(11);
        }
    }
    let device = found.ok_or(11)?;
    let mas = bluer::Uuid::from_u128(0x00001132_0000_1000_8000_00805f9b34fb);
    if !device
        .uuids()
        .await
        .map_err(|_| 10)?
        .is_some_and(|ids| ids.contains(&mas))
    {
        return Err(12);
    }
    let result = match mode {
        Mode::Notifications => check_notifications(&device).await,
        Mode::Navigation => check_inbox(&device).await,
        Mode::Size => check_inbox_size(&device).await,
        Mode::Listing => check_inbox_listing(&device).await,
        Mode::Overlap => check_inbox_overlap(&device).await,
        Mode::Sessions => check_inbox_sessions(&device).await,
        Mode::FolderRoundTrip => check_folder_round_trip(&device).await,
    };
    result.map_err(|e| match e {
        InboxCheckError::Registration => 28,
        InboxCheckError::Callback => 29,
        InboxCheckError::Unregister => 30,
        InboxCheckError::Peer => 13,
        InboxCheckError::Transport => 14,
        InboxCheckError::Refused => 15,
        InboxCheckError::Navigation => 16,
        InboxCheckError::Disconnect => 17,
        InboxCheckError::Size => 19,
        InboxCheckError::Listing => 20,
        InboxCheckError::ShortPage => 21,
        InboxCheckError::MovingWindow => 22,
        InboxCheckError::Mismatch => 23,
        InboxCheckError::ShortSample => 24,
        InboxCheckError::ChangedSample => 25,
        InboxCheckError::EnterOutbox => 26,
        InboxCheckError::ReturnInbox => 27,
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let mode = match (args.next(), args.next()) {
        (Some(flag), None) if flag == "--notifications-only" => Mode::Notifications,
        (None, None) => Mode::Navigation,
        (Some(flag), None) if flag == "--size-only" => Mode::Size,
        (Some(flag), None) if flag == "--listing-only" => Mode::Listing,
        (Some(flag), None) if flag == "--overlap-only" => Mode::Overlap,
        (Some(flag), None) if flag == "--sessions-only" => Mode::Sessions,
        (Some(flag), None) if flag == "--folders-only" => Mode::FolderRoundTrip,
        _ => return ExitCode::FAILURE,
    };
    let mut selector = String::new();
    if std::io::stdin()
        .take(513)
        .read_to_string(&mut selector)
        .is_err()
        || selector.len() > 512
        || selector.trim().is_empty()
        || selector.chars().any(char::is_control)
    {
        return ExitCode::from(11);
    }
    match tokio::time::timeout(Duration::from_secs(60), run(&selector, mode)).await {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(code)) => ExitCode::from(code),
        Err(_) => ExitCode::from(18),
    }
}
