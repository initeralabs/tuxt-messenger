// SPDX-License-Identifier: MPL-2.0

use super::*;
use bluer::AdapterEvent;
use futures::StreamExt;

/// Private onboarding candidate. A name or locator is never proof of ownership.
pub struct Candidate {
    pub locator: String,
    pub name: String,
    pub paired: bool,
}

pub async fn candidates(scan: bool) -> Result<Vec<Candidate>> {
    timeout(Duration::from_secs(15), enumerate(scan))
        .await
        .map_err(|_| Error)?
}

async fn enumerate(scan: bool) -> Result<Vec<Candidate>> {
    let session = bluer::Session::new().await.map_err(|_| Error)?;
    let adapter = session.default_adapter().await.map_err(|_| Error)?;
    let mut addresses = adapter.device_addresses().await.map_err(|_| Error)?;
    // Keep the discovery session alive until transient device properties are read.
    let discovery = if scan {
        if !adapter.is_powered().await.map_err(|_| Error)? {
            return Err(Error);
        }
        Some(adapter.discover_devices().await.map_err(|_| Error)?)
    } else {
        None
    };
    tokio::pin!(discovery);
    if let Some(mut events) = discovery.as_mut().as_pin_mut() {
        let _ = timeout(Duration::from_secs(6), async {
            while addresses.len() < 256 {
                match events.next().await {
                    Some(AdapterEvent::DeviceAdded(address)) if !addresses.contains(&address) => {
                        addresses.push(address)
                    }
                    Some(_) => {}
                    None => break,
                }
            }
        })
        .await;
    }
    let mut results = Vec::new();
    for address in addresses.into_iter().take(256) {
        let Ok(device) = adapter.device(address) else {
            continue;
        };
        let Ok(paired) = device.is_paired().await else {
            continue;
        };
        if (!paired && !scan) || device.is_blocked().await.unwrap_or(true) {
            continue;
        }
        let name = device.alias().await.unwrap_or_default();
        results.push(Candidate {
            locator: address.to_string(),
            name: display_name(&name),
            paired,
        });
    }
    results.sort_by_key(|candidate| !candidate.paired);
    Ok(results)
}

fn display_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(96)
        .collect()
}

#[test]
fn aliases_are_bounded_single_line_and_cannot_override_direction() {
    assert!(display_name("a\n\u{202e}b") == "ab");
    assert!(display_name(&"a".repeat(100)).len() == 96);
}
