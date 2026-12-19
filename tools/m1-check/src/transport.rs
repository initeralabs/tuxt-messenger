// SPDX-License-Identifier: MPL-2.0

//! Only BlueZ registration and RFCOMM setup are adapted from the M0 probe.
use super::Result;
use bluer::{
    Address,
    rfcomm::{
        Profile, ProfileHandle, ReqError, Role, Security, SecurityLevel, Socket, SocketAddr, Stream,
    },
};
use bluesdp::{Uuid16, query_rfcomm_channel};
use futures::StreamExt;
use tokio::{
    sync::{mpsc, oneshot},
    time::{Duration, sleep},
};
use tuxt_map::mns;
use tuxt_obex::session::Limits;

// Do not fall back to alias matching for a malformed address-shaped input.
fn explicit_address(id: &str) -> Result<Option<Address>> {
    match id.parse::<Address>() {
        Ok(addr) => Ok(Some(addr)),
        Err(_) if id.matches(':').count() == 5 => Err("invalid address"),
        Err(_) => Ok(None),
    }
}

pub async fn paired(session: &bluer::Session, id: &str) -> Result<Address> {
    let adapter = session
        .default_adapter()
        .await
        .map_err(|_| "adapter unavailable")?;
    if !adapter.is_powered().await.map_err(|_| "adapter status")? {
        return Err("adapter off");
    }
    if let Some(expected) = explicit_address(id)? {
        let device = adapter
            .device(expected)
            .map_err(|_| "paired device not found")?;
        return if device.is_paired().await.map_err(|_| "pairing status")? {
            Ok(expected)
        } else {
            Err("paired device not found")
        };
    }
    let mut found = None;
    for addr in adapter
        .device_addresses()
        .await
        .map_err(|_| "device enumeration")?
    {
        let device = adapter.device(addr).map_err(|_| "paired device lookup")?;
        if !device.is_paired().await.map_err(|_| "pairing status")? {
            continue;
        }
        let alias = device
            .alias()
            .await
            .map_err(|_| "paired alias unavailable")?;
        if alias.replace('’', "'") == id.replace('’', "'") {
            if found.is_some() {
                return Err("ambiguous paired device");
            }
            found = Some(addr);
        }
    }
    found.ok_or("paired device not found")
}

pub async fn open(addr: Address) -> Result<Stream> {
    let mut channel = None;
    for _ in 0..4 {
        if let Ok(Some(n)) = query_rfcomm_channel(&addr.to_string(), Uuid16::MAP).await {
            channel = Some(n);
            break;
        }
        sleep(Duration::from_millis(250)).await;
    }
    let channel = channel.ok_or("MAP discovery")?;
    let sock = Socket::new().map_err(|_| "RFCOMM socket")?;
    sock.bind(SocketAddr::any()).map_err(|_| "RFCOMM bind")?;
    sock.set_security(Security {
        level: SecurityLevel::Medium,
        key_size: 0,
    })
    .map_err(|_| "RFCOMM security")?;
    sock.connect(SocketAddr::new(addr, channel))
        .await
        .map_err(|_| "RFCOMM connection")
}

pub async fn register(session: &bluer::Session) -> Result<ProfileHandle> {
    // Include the public browse group so BlueZ publishes the MNS UUID.
    const SDP: &str = r#"<record>
 <attribute id="0x0001"><sequence><uuid value="0x1133"/></sequence></attribute>
 <attribute id="0x0004"><sequence>
 <sequence><uuid value="0x0100"/></sequence>
 <sequence><uuid value="0x0003"/><uint8 value="0x11"/></sequence>
 <sequence><uuid value="0x0008"/></sequence>
 </sequence></attribute>
 <attribute id="0x0005"><sequence><uuid value="0x1002"/></sequence></attribute>
 <attribute id="0x0009"><sequence><sequence><uuid value="0x1134"/><uint16 value="0x0102"/></sequence></sequence></attribute>
 <attribute id="0x0100"><text value="Tuxt MNS"/></attribute>
 <attribute id="0x0317"><uint32 value="0x00000003"/></attribute>
 </record>"#;
    let p = Profile {
        name: Some("Tuxt M1 validation".into()),
        uuid: "00001133-0000-1000-8000-00805f9b34fb"
            .parse()
            .map_err(|_| "MNS service")?,
        channel: Some(17),
        role: Some(Role::Server),
        require_authentication: Some(true),
        service_record: Some(SDP.into()),
        ..Default::default()
    };
    session
        .register_profile(p)
        .await
        .map_err(|_| "MNS registration")
}

pub async fn listen(
    profile: ProfileHandle,
    phone: Address,
    ready: oneshot::Sender<()>,
    events: mpsc::Sender<Result<mns::Event>>,
) -> Result<()> {
    let mut profile = Box::pin(profile);
    while let Some(req) = profile.next().await {
        if req.device() != phone {
            req.reject(ReqError::Rejected);
            continue;
        }
        let io = req.accept().map_err(|_| "MNS accept")?;
        return mns::serve_with_ready(
            io,
            Limits::default(),
            1,
            || {
                let _ = ready.send(());
            },
            |e| {
                if e.kind == mns::Kind::NewMessage {
                    enqueue(&events, e);
                }
            },
        )
        .await
        .map_err(|_| "MNS protocol");
    }
    Err("MNS listener stopped")
}

pub async fn wait_for_drop(session: &bluer::Session, addr: Address) -> Result<()> {
    let device = session
        .default_adapter()
        .await
        .map_err(|_| "adapter")?
        .device(addr)
        .map_err(|_| "device")?;
    // Establish a known live MAP transport before asking for a manual drop.
    let stream = tokio::time::timeout(Duration::from_secs(30), open(addr))
        .await
        .map_err(|_| "link setup timeout")??;
    if !device.is_connected().await.map_err(|_| "link state")? {
        return Err("initial link not confirmed");
    }
    println!(
        "Disconnect just this computer in iPhone Bluetooth settings. Do not forget the pairing."
    );
    tokio::time::timeout(Duration::from_secs(90), async {
        while device.is_connected().await.map_err(|_| "link state")? {
            sleep(Duration::from_millis(250)).await;
        }
        Ok::<(), &'static str>(())
    })
    .await
    .map_err(|_| "disconnect not observed")??;
    drop(stream);
    println!("LINK DOWN confirmed. Reconnect this computer on the phone if prompted.");
    sleep(Duration::from_secs(3)).await;
    Ok(())
}

// One producer. Reserve the last slot to report loss instead of silently
// timing out or treating a later preview as proof of a live callback.
fn enqueue(events: &mpsc::Sender<Result<mns::Event>>, event: mns::Event) {
    let item = if events.capacity() <= 1 {
        Err("notification overflow, use read-only recovery")
    } else {
        Ok(event)
    };
    let _ = events.try_send(item);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_selection_cannot_fall_back_to_alias() {
        let address = Address::any();
        assert!(explicit_address(&address.to_string()).unwrap() == Some(address));
        assert!(explicit_address("xx:xx:xx:xx:xx:xx").is_err());
        assert!(explicit_address("fixture").unwrap().is_none());
    }

    #[test]
    fn overflow_is_reported_without_blocking() {
        let (tx, mut rx) = mpsc::channel(3);
        for _ in 0..5 {
            enqueue(
                &tx,
                mns::Event {
                    generation: 1,
                    instance: 0,
                    kind: mns::Kind::NewMessage,
                    handle: None,
                    folder: None,
                },
            );
        }
        assert!(rx.try_recv().unwrap().is_ok());
        assert!(rx.try_recv().unwrap().is_ok());
        assert!(rx.try_recv().unwrap().is_err());
    }
}
