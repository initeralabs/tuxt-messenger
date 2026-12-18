// SPDX-License-Identifier: MPL-2.0

use crate::{
    attr,
    obex::{self, field, fields, read, write},
    valid_handle,
};
use anyhow::{Context, Result, bail, ensure};
use bluer::{
    Address,
    rfcomm::{Profile, ProfileHandle, ReqError, Role},
};
use futures::StreamExt;
use tokio::io::{AsyncRead, AsyncWrite};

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
        name: Some("Tuxt M0 Message Notifications".into()),
        uuid: "00001133-0000-1000-8000-00805f9b34fb".parse()?,
        channel: Some(17),
        role: Some(Role::Server),
        require_authentication: Some(true),
        service_record: Some(SDP.into()),
        ..Default::default()
    };
    let h = session
        .register_profile(p)
        .await
        .context("BlueZ MNS registration")?;
    println!("Local MNS profile registered");
    Ok(h)
}
pub async fn listen(h: ProfileHandle, phone: Address) -> Result<()> {
    let mut h = Box::pin(h);
    while let Some(req) = h.next().await {
        if req.device() != phone {
            req.reject(ReqError::Rejected);
            continue;
        }
        let mut io = req.accept()?;
        if let Err(e) = serve(&mut io).await {
            eprintln!("MNS stream ended: {e}")
        }
    }
    bail!("BlueZ unregistered MNS")
}
async fn serve(io: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> Result<()> {
    let (op, hello) = read(io).await?;
    ensure!(op == 0x80 && hello.len() >= 4, "expected CONNECT");
    ensure!(
        fields(&hello[4..])?
            .iter()
            .any(|(k, v)| *k == 0x46 && *v == obex::MNS.to_be_bytes()),
        "unexpected MNS target"
    );
    let mut ack = vec![0x10, 0, 255, 255, 0xcb, 0, 0, 0, 1];
    field(&mut ack, 0x4a, &obex::MNS.to_be_bytes())?;
    write(io, 0xa0, &ack).await?;
    println!("MNS connected");
    let mut body = Vec::new();
    loop {
        let (op, req) = read(io).await?;
        if op == 0x81 {
            write(io, 0xa0, &[]).await?;
            return Ok(());
        }
        ensure!(matches!(op, 2 | 0x82), "unexpected MNS request");
        for (k, v) in fields(&req)? {
            if matches!(k, 0x48 | 0x49) {
                body.extend_from_slice(v)
            }
        }
        ensure!(body.len() <= 65536, "event too large");
        if op == 2 {
            write(io, 0x90, &[]).await?;
            continue;
        }
        write(io, 0xa0, &[]).await?;
        let types = attr(&body, b"event", b"type")?;
        let handles = attr(&body, b"event", b"handle")?;
        let kind = types.first().map(String::as_str).unwrap_or("");
        let label = match kind {
            "NewMessage" | "SendingSuccess" | "SendingFailure" | "DeliverySuccess"
            | "DeliveryFailure" | "ReadStatusChanged" | "MessageDeleted" | "MessageShift" => kind,
            _ => "other",
        };
        println!(
            "MNS {label} {}",
            handles
                .first()
                .filter(|h| valid_handle(h))
                .map(String::as_str)
                .unwrap_or("")
        );
        body.clear()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[tokio::test]
    async fn accept_fragmented_event_and_disconnect() -> Result<()> {
        let (mut client, mut server) = duplex(512);
        let phone = async {
            let mut hello = vec![16, 0, 4, 0];
            field(&mut hello, 0x46, &obex::MNS.to_be_bytes())?;
            write(&mut client, 0x80, &hello).await?;
            assert_eq!(read(&mut client).await?.0, 0xa0);
            for (op, id, part, code) in [
                (2, 0x48, "<event type='New", 0x90),
                (0x82, 0x49, "Message' handle='abc'/>", 0xa0),
            ] {
                let mut data = vec![];
                field(&mut data, id, part.as_bytes())?;
                write(&mut client, op, &data).await?;
                assert_eq!(read(&mut client).await?.0, code);
            }
            write(&mut client, 0x81, &[]).await?;
            assert_eq!(read(&mut client).await?.0, 0xa0);
            Ok(())
        };
        tokio::try_join!(phone, serve(&mut server))?;
        Ok(())
    }
}
