// SPDX-License-Identifier: MPL-2.0

use super::*;
use bluer::{AdapterEvent, AddressType, DiscoveryFilter, DiscoveryTransport};
use futures::{Stream, StreamExt, stream};
use std::collections::BTreeSet;

const INQUIRY: Duration = Duration::from_secs(20);
const MAX_DEVICES: usize = 256;

/// Private onboarding candidate. No hint is proof of ownership.
pub struct Candidate {
    pub locator: String,
    pub name: String,
    pub paired: bool,
    pub signal: bool,
    pub phone_class: bool,
}

pub struct Discovery {
    pub devices: Vec<Candidate>,
    pub incomplete: bool,
}

pub async fn candidates(scan: bool) -> Result<Discovery> {
    let seconds = if scan { 35 } else { 15 };
    timeout(Duration::from_secs(seconds), enumerate(scan))
        .await
        .map_err(|_| Error)?
}

/// Read only saved bonds. Return completed reads before the daemon's 500 ms
/// deadline even when one of the saved devices is slow to respond.
pub async fn saved_devices(locators: &[&str]) -> Result<Discovery> {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(400);
    let session = bluer::Session::new().await.map_err(|_| Error)?;
    let adapter = session.default_adapter().await.map_err(|_| Error)?;
    let addresses = locators
        .iter()
        .map(|locator| locator.parse::<Address>())
        .collect::<Vec<_>>();
    let reads = stream::iter(addresses)
        .map(|address| async {
            let address = address.map_err(|_| Error)?;
            saved_result(address, read_candidate(&adapter, address, false).await)
        })
        .buffer_unordered(8);
    Ok(collect_until(reads, false, deadline).await)
}

// A successful passive read with no candidate confirms an unpaired or
// blocked device. Keep that negative result even if another read stalls.
// Only saved-device lookups use these nameless entries to clear stale hints.
fn saved_result(address: Address, read: Result<Option<Candidate>>) -> Result<Option<Candidate>> {
    Ok(Some(read?.unwrap_or_else(|| Candidate {
        locator: address.to_string(),
        name: String::new(),
        paired: false,
        signal: false,
        phone_class: false,
    })))
}

fn classic_filter() -> DiscoveryFilter {
    // MAP uses Classic. Do not require a service UUID before bonding.
    DiscoveryFilter {
        transport: DiscoveryTransport::BrEdr,
        ..Default::default()
    }
}

/// Refresh cached properties during a single continuous Classic inquiry.
/// Dropping this future releases the discovery stream, including during reads.
pub async fn scan_live(updates: mpsc::Sender<Discovery>) -> Result<()> {
    let session = bluer::Session::new().await.map_err(|_| Error)?;
    let adapter = session.default_adapter().await.map_err(|_| Error)?;
    if !adapter.is_powered().await.map_err(|_| Error)? {
        return Err(Error);
    }
    let known = adapter
        .device_addresses()
        .await
        .map_err(|_| Error)?
        .into_iter()
        .collect::<BTreeSet<_>>();
    adapter
        .set_discovery_filter(classic_filter())
        .await
        .map_err(|_| Error)?;
    let discovery = adapter.discover_devices().await.map_err(|_| Error)?;
    tokio::pin!(discovery);
    stream_inquiry(&mut discovery, || async {
        let current = adapter.device_addresses().await.map_err(|_| Error)?;
        let snapshot = inspect(&adapter, current, Some(known.clone())).await;
        updates.send(snapshot).await.map_err(|_| Error)
    })
    .await
}

async fn stream_inquiry<F: Future<Output = Result<()>>>(
    events: &mut (impl Stream<Item = AdapterEvent> + Unpin),
    mut refresh: impl FnMut() -> F,
) -> Result<()> {
    let inquiry = wait_for_inquiry(events);
    tokio::pin!(inquiry);
    loop {
        tokio::select! {
            biased;
            result = &mut inquiry => {
                result?;
                break;
            },
            result = async {
                refresh().await?;
                tokio::time::sleep(Duration::from_millis(800)).await;
                Ok::<(), Error>(())
            } => result?,
        }
    }
    // The deadline may have interrupted a property read or fallen between
    // snapshots. Include late arrivals before reporting a completed scan.
    refresh().await
}

async fn enumerate(scan: bool) -> Result<Discovery> {
    let session = bluer::Session::new().await.map_err(|_| Error)?;
    let adapter = session.default_adapter().await.map_err(|_| Error)?;
    let known = adapter.device_addresses().await.map_err(|_| Error)?;
    if !scan {
        return Ok(inspect(&adapter, known, None).await);
    }
    if !adapter.is_powered().await.map_err(|_| Error)? {
        return Err(Error);
    }
    adapter
        .set_discovery_filter(classic_filter())
        .await
        .map_err(|_| Error)?;
    let discovery = adapter.discover_devices().await.map_err(|_| Error)?;
    tokio::pin!(discovery);
    // bluer replays its cache first. Drain events for the full inquiry even
    // when the cache is full. Keep the session alive through property reads.
    wait_for_inquiry(&mut discovery).await?;
    let current = adapter.device_addresses().await.map_err(|_| Error)?;
    Ok(inspect(&adapter, current, Some(known.into_iter().collect())).await)
}

async fn wait_for_inquiry(events: &mut (impl Stream<Item = AdapterEvent> + Unpin)) -> Result<()> {
    let deadline = tokio::time::sleep(INQUIRY);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            biased;
            _ = &mut deadline => return Ok(()),
            event = events.next() => {
                // An ended stream means BlueZ stopped discovery or removed the adapter.
                event.ok_or(Error)?;
            }
        }
    }
}

fn prioritize(
    mut current: Vec<Address>,
    known: Option<&BTreeSet<Address>>,
) -> (Vec<Address>, bool) {
    current.sort_unstable();
    current.dedup();
    if let Some(known) = known {
        current.sort_by_key(|addr| known.contains(addr));
    }
    let truncated = current.len() > MAX_DEVICES;
    current.truncate(MAX_DEVICES);
    (current, truncated)
}

async fn inspect(
    adapter: &bluer::Adapter,
    current: Vec<Address>,
    known: Option<BTreeSet<Address>>,
) -> Discovery {
    let scan = known.is_some();
    let (addresses, truncated) = prioritize(current, known.as_ref());
    let reads = stream::iter(addresses)
        .map(|address| async move {
            timeout(
                Duration::from_secs(2),
                read_candidate(adapter, address, scan),
            )
            .await
            .unwrap_or(Err(Error))
        })
        .buffer_unordered(8);
    collect_candidates(reads, truncated).await
}

// Preserve usable results if another device disappears or stalls. Reserve
// time inside the overall deadline to report that the snapshot is partial.
async fn collect_candidates(
    reads: impl Stream<Item = Result<Option<Candidate>>> + Unpin,
    incomplete: bool,
) -> Discovery {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    collect_until(reads, incomplete, deadline).await
}

async fn collect_until(
    mut reads: impl Stream<Item = Result<Option<Candidate>>> + Unpin,
    mut incomplete: bool,
    deadline: tokio::time::Instant,
) -> Discovery {
    let mut devices = Vec::new();
    loop {
        match tokio::time::timeout_at(deadline, reads.next()).await {
            Ok(Some(Ok(Some(candidate)))) => devices.push(candidate),
            Ok(Some(Ok(None))) => (),
            Ok(Some(Err(_))) => incomplete = true,
            Ok(None) => break,
            Err(_) => {
                incomplete = true;
                break;
            }
        }
    }
    // Make equally ranked results independent of D-Bus response order.
    devices.sort_by(|a, b| {
        let rank = |d: &Candidate| (d.paired, !d.signal, !d.phone_class, d.name.is_empty());
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.locator.cmp(&b.locator))
    });
    Discovery {
        devices,
        incomplete,
    }
}

fn eligible(scan: bool, paired: bool, blocked: bool, kind: Option<AddressType>) -> bool {
    !blocked && (paired || (scan && kind != Some(AddressType::LeRandom)))
}

async fn read_candidate(
    adapter: &bluer::Adapter,
    address: Address,
    scan: bool,
) -> Result<Option<Candidate>> {
    let device = adapter.device(address).map_err(|_| Error)?;
    let paired = device.is_paired().await.map_err(|_| Error)?;
    if !scan && !paired {
        return Ok(None);
    }
    let blocked = device.is_blocked().await.map_err(|_| Error)?;
    // A merged BlueZ scan can include random LE addresses. Public addresses
    // include dual-mode phones. Missing optional hints do not exclude them.
    let kind = if paired {
        None
    } else {
        device.address_type().await.ok()
    };
    if !eligible(scan, paired, blocked, kind) {
        return Ok(None);
    }
    let (name, alias, class, signal) =
        tokio::join!(device.name(), device.alias(), device.class(), async {
            scan && device.rssi().await.ok().flatten().is_some()
        });
    let name = name.ok().flatten();
    let alias = alias.ok();
    let (preferred, fallback) = if paired { (alias, name) } else { (name, alias) };
    Ok(Some(Candidate {
        locator: address.to_string(),
        name: display_name(address, preferred, fallback),
        paired,
        signal,
        phone_class: phone_class(class.ok().flatten()),
    }))
}

// The major class in bits 8..12 is a display hint, never an admission rule.
fn phone_class(class: Option<u32>) -> bool {
    class.is_some_and(|value| (value >> 8) & 0x1f == 2)
}

fn display_name(address: Address, preferred: Option<String>, fallback: Option<String>) -> String {
    let locator = address.to_string();
    [preferred, fallback]
        .into_iter()
        .flatten()
        .map(|text| {
            let clean: String = text
                .chars()
                .filter(|c| {
                    !c.is_control()
                        && !matches!(
                            c,
                            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                                | '\u{2066}'..='\u{2069}'
                        )
                })
                .collect();
            clean.trim().chars().take(96).collect::<String>()
        })
        .find(|s| !s.is_empty() && !s.replace('-', ":").eq_ignore_ascii_case(&locator))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn live_scan_publishes_a_final_snapshot_only_after_normal_expiry() {
        let start = tokio::time::Instant::now();
        let visible = std::cell::Cell::new(None);
        let late = Address([2; 6]);
        let events = stream::once(async {
            tokio::time::sleep(INQUIRY - Duration::from_millis(1)).await;
            visible.set(Some(late));
            AdapterEvent::DeviceAdded(late)
        })
        .chain(stream::pending());
        tokio::pin!(events);
        let mut samples = Vec::new();
        stream_inquiry(&mut events, || {
            samples.push((start.elapsed(), visible.get()));
            std::future::ready(Ok(()))
        })
        .await
        .unwrap();
        assert_eq!(samples.first(), Some(&(Duration::ZERO, None)));
        assert_eq!(samples.last(), Some(&(INQUIRY, Some(late))));
        assert!(
            stream_inquiry(&mut stream::empty(), || async {
                panic!("interrupted scan refreshed")
            })
            .await
            .is_err()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn full_cache_does_not_end_inquiry_before_late_device() {
        let cached: Vec<_> = (0..=255).map(|i| Address([1, 0, 0, 0, 0, i])).collect();
        let late = Address([2; 6]);
        let mut after = cached.clone();
        let delayed = stream::once(async {
            tokio::time::sleep(Duration::from_secs(14)).await;
            after.push(late);
            AdapterEvent::DeviceAdded(late)
        });
        let start = tokio::time::Instant::now();
        {
            let events = stream::iter(cached.iter().copied().map(AdapterEvent::DeviceAdded))
                .chain(delayed)
                .chain(stream::pending());
            tokio::pin!(events);
            wait_for_inquiry(&mut events).await.unwrap();
        }
        assert_eq!(start.elapsed(), INQUIRY);
        let (ordered, partial) = prioritize(after, Some(&cached.into_iter().collect()));
        assert!(partial && ordered.len() == MAX_DEVICES && ordered[0] == late);
    }

    #[tokio::test(start_paused = true)]
    async fn saved_unpairing_survives_another_stalled_read() {
        let unpaired = Address([1; 6]);
        let stalled = Address([2; 6]);
        let reads = stream::iter([stalled, unpaired])
            .map(|address| async move {
                let read = if address == stalled {
                    std::future::pending().await
                } else {
                    Ok(None)
                };
                saved_result(address, read)
            })
            .buffer_unordered(8);
        let deadline = tokio::time::Instant::now() + Duration::from_millis(400);
        let found = collect_until(reads, false, deadline).await;
        assert!(found.incomplete && found.devices.len() == 1);
        let device = &found.devices[0];
        assert!(device.locator == unpaired.to_string() && !device.paired && device.name.is_empty());
        assert!(saved_result(stalled, Err(Error)).is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_and_missing_properties_preserve_distinct_choices() {
        let fixture = |locator: &str, signal, phone_class| {
            Ok(Some(Candidate {
                locator: locator.into(),
                name: "Same".into(),
                paired: false,
                signal,
                phone_class,
            }))
        };
        let reads = stream::iter([
            fixture("cached", false, true),
            Ok(None),
            fixture("unknown", true, false),
            fixture("phone", true, true),
        ])
        .chain(stream::pending());
        let found = collect_candidates(reads, false).await;
        assert!(found.incomplete);
        let order: Vec<_> = found.devices.iter().map(|d| d.locator.as_str()).collect();
        assert!(order == ["phone", "unknown", "cached"]);
        assert!(
            collect_candidates(stream::iter([Err(Error)]), false)
                .await
                .incomplete
        );
        assert!(
            !collect_candidates(stream::iter([Ok(None)]), false)
                .await
                .incomplete
        );
    }

    #[tokio::test]
    async fn interruption_is_not_an_empty_scan() {
        assert!(wait_for_inquiry(&mut stream::empty()).await.is_err());
    }

    #[test]
    fn final_snapshot_drops_removed_devices_and_deduplicates() {
        let a = Address([1; 6]);
        let b = Address([2; 6]);
        let (result, partial) = prioritize(vec![b, b], Some(&BTreeSet::from([a])));
        assert!(!partial && result == [b]);
    }

    #[test]
    fn classic_inquiry_keeps_unknown_and_dual_mode_devices_and_passive_bonds() {
        assert!(phone_class(Some(0x5a020c)));
        assert!(!phone_class(Some(0x5a010c)) && !phone_class(None));
        let filter = classic_filter();
        assert!(filter.transport == DiscoveryTransport::BrEdr && filter.uuids.is_empty());
        for kind in [None, Some(AddressType::BrEdr), Some(AddressType::LePublic)] {
            assert!(eligible(true, false, false, kind));
            assert!(!eligible(false, false, false, kind));
            assert!(!eligible(true, true, true, kind));
            assert!(!eligible(true, false, true, kind));
        }
        assert!(!eligible(true, false, false, Some(AddressType::LeRandom)));
        assert!(eligible(false, true, false, Some(AddressType::LeRandom)));
    }

    #[test]
    fn prefer_resolved_name_and_sanitize_alias_fallback() {
        let address = Address([1; 6]);
        let placeholder = address.to_string().replace(':', "-");
        assert!(display_name(address, Some(" Test ".into()), Some(placeholder.clone())) == "Test");
        assert!(display_name(address, None, Some(placeholder)).is_empty());
        assert!(
            display_name(
                address,
                Some(" ".into()),
                Some("a\n\u{202e}b\u{2028}".into())
            ) == "ab"
        );
        assert!(display_name(address, None, Some("a".repeat(100))).len() == 96);
    }
}
