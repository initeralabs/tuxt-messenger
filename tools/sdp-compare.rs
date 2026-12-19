// SPDX-License-Identifier: MPL-2.0
// Built only by tools/sdp-compare.bash. No RFCOMM or OBEX operations.
use bluer::Address;
use sdp::Service;
use std::{process::ExitCode, time::Duration};
use tokio::time::timeout;

struct Error;
type Result<T> = std::result::Result<T, Error>;
mod sdp;
include!("current.rs");

mod probe {
    use anyhow::Result;
    use bluer::Address;
    use bluesdp::{Uuid16, query_rfcomm_channel};
    use std::time::Duration;
    include!("m0.rs");

    pub async fn lookup(phone: Address, service: Uuid16) -> Option<Option<u8>> {
        channel(phone, service).await.ok()
    }
}

async fn phone() -> bluer::Result<Option<Address>> {
    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;
    if !adapter.is_powered().await? {
        return Ok(None);
    }
    let mut found = None;
    for addr in adapter.device_addresses().await? {
        let device = adapter.device(addr)?;
        if device.is_paired().await?
            && device.uuids().await?.is_some_and(|ids| {
                ids.iter()
                    .any(|id| id.as_u128() == 0x00001132_0000_1000_8000_00805f9b34fb)
            })
        {
            if found.is_some() || device.is_blocked().await? {
                return Ok(None);
            }
            found = Some(addr);
        }
    }
    Ok(found)
}

type Observation = Option<Option<u8>>;
fn compare(current: Observation, baseline: Observation) -> &'static str {
    match (current, baseline) {
        (Some(Some(a)), Some(Some(b))) if a == b && (1..=30).contains(&a) => "channel match",
        (Some(None), Some(None)) => "both absent",
        (None, None) => "both failed",
        (None, _) => "Tuxt lookup failed",
        (_, None) => "M0 lookup failed",
        _ => "mismatch",
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    use bluesdp::Uuid16;
    match std::env::args().nth(1).as_deref() {
        Some("--self-test") => {
            let ok = Some(Some(7));
            assert_eq!(compare(ok, ok), "channel match");
            assert_eq!(compare(ok, Some(Some(8))), "mismatch");
            assert_eq!(compare(Some(None), Some(None)), "both absent");
            assert_eq!(compare(None, ok), "Tuxt lookup failed");
            assert_eq!(compare(ok, None), "M0 lookup failed");
            println!("Synthetic comparison passed");
            return ExitCode::SUCCESS;
        }
        Some("--live") => (),
        _ => return ExitCode::from(64),
    }
    let Ok(Ok(Some(addr))) = timeout(Duration::from_secs(8), phone()).await else {
        println!("No unique eligible paired phone or BlueZ unavailable");
        return ExitCode::from(2);
    };
    let mut passed = true;
    for (name, service, old) in [
        ("PBAP", Service::Pbap, Uuid16::PBAP),
        ("MAP", Service::Map, Uuid16::MAP),
    ] {
        let baseline = timeout(Duration::from_secs(18), probe::lookup(addr, old))
            .await
            .ok()
            .flatten();
        let current = discover(addr, service, Duration::from_secs(5)).await.ok();
        let status = compare(current, baseline);
        println!("{name} {status}");
        passed &= status == "channel match";
    }
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}
