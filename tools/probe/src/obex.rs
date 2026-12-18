// SPDX-License-Identifier: MPL-2.0

//! Minimal M0 OBEX. One operation at a time. Drop the session on errors.
use anyhow::{Context, Result, bail, ensure};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAP: u128 = 0xbb582b40_420c_11db_b0de_0800200c9a66;
pub const MNS: u128 = 0xbb582b41_420c_11db_b0de_0800200c9a66;
pub const PBAP: u128 = 0x796135f0_f0c5_11d8_0966_0800200c9a66;

pub fn field(out: &mut Vec<u8>, id: u8, value: &[u8]) -> Result<()> {
    let len = u16::try_from(value.len() + 3)?;
    out.push(id);
    out.extend(len.to_be_bytes());
    out.extend(value);
    Ok(())
}

fn name(out: &mut Vec<u8>, value: &str) -> Result<()> {
    let mut encoded = Vec::new();
    if !value.is_empty() {
        for unit in value.encode_utf16().chain([0]) {
            encoded.extend(unit.to_be_bytes());
        }
    }
    field(out, 1, &encoded)
}

pub fn fields(mut buf: &[u8]) -> Result<Vec<(u8, &[u8])>> {
    let mut result = Vec::new();
    while let Some(&id) = buf.first() {
        let (start, len) = match id >> 6 {
            2 => (1, 2),
            3 => (1, 5),
            _ => {
                ensure!(buf.len() >= 3, "short OBEX header");
                (3, u16::from_be_bytes([buf[1], buf[2]]) as usize)
            }
        };
        ensure!(len >= start && len <= buf.len(), "bad OBEX header length");
        result.push((id, &buf[start..len]));
        buf = &buf[len..];
    }
    Ok(result)
}

pub async fn read(io: &mut (impl AsyncRead + Unpin)) -> Result<(u8, Vec<u8>)> {
    let op = io.read_u8().await?;
    let len = io.read_u16().await?;
    ensure!(len >= 3, "invalid packet size");
    let mut buf = vec![0; usize::from(len) - 3];
    io.read_exact(&mut buf).await?;
    Ok((op, buf))
}
pub async fn write(io: &mut (impl AsyncWrite + Unpin), op: u8, data: &[u8]) -> Result<()> {
    let size = u16::try_from(data.len() + 3)?;
    let mut pkt = vec![op];
    pkt.extend(size.to_be_bytes());
    pkt.extend(data);
    io.write_all(&pkt).await?;
    Ok(())
}

pub struct Session<T> {
    stream: T,
    id: Vec<u8>,
    max: usize,
}
impl<T: AsyncRead + AsyncWrite + Unpin> Session<T> {
    pub async fn open(mut stream: T, target: u128) -> Result<Self> {
        let mut data = vec![0x10, 0, 255, 255];
        field(&mut data, 0x46, &target.to_be_bytes())?;
        write(&mut stream, 0x80, &data).await?;
        let (op, r) = read(&mut stream).await?;
        ensure!(
            op == 0xa0,
            "OBEX connect refused (0x{op:02x}). Check iPhone Bluetooth sharing permissions"
        );
        ensure!(r.len() >= 4, "short connect response");
        let max = u16::from_be_bytes([r[2], r[3]]) as usize;
        let mut id = vec![];
        for (k, v) in fields(&r[4..])? {
            if k == 0xcb {
                id = vec![k];
                id.extend(v);
            }
        }
        Ok(Self { stream, id, max })
    }
    async fn exchange(&mut self, op: u8, req: &[u8]) -> Result<(u8, Vec<u8>)> {
        ensure!(
            req.len() + 3 <= self.max,
            "request exceeds negotiated packet size"
        );
        write(&mut self.stream, op, req).await?;
        read(&mut self.stream).await
    }
    pub async fn enter(&mut self, path: &str) -> Result<()> {
        for part in path.split('/') {
            let mut data = vec![2, 0];
            data.extend(&self.id);
            name(&mut data, part)?;
            let (op, _) = self.exchange(0x85, &data).await?;
            ensure!(op == 0xa0, "SETPATH {part} refused (0x{op:02x})");
        }
        Ok(())
    }
    fn request(&self, kind: &str, path: Option<&str>, params: &[u8]) -> Result<Vec<u8>> {
        let mut data = self.id.clone();
        field(&mut data, 0x42, format!("{kind}\0").as_bytes())?;
        if let Some(p) = path {
            name(&mut data, p)?;
        }
        if !params.is_empty() {
            field(&mut data, 0x4c, params)?;
        }
        Ok(data)
    }
    pub async fn get(
        &mut self,
        kind: &str,
        path: Option<&str>,
        params: &[u8],
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut data = self.request(kind, path, params)?;
        let mut body = vec![];
        let mut app = vec![];
        for _ in 0..128 {
            let (op, r) = self.exchange(0x83, &data).await?;
            ensure!(matches!(op, 0xa0 | 0x90), "GET {kind} refused (0x{op:02x})");
            for (k, v) in fields(&r)? {
                match k {
                    0x48 | 0x49 => body.extend_from_slice(v),
                    0x4c => app.extend_from_slice(v),
                    _ => {}
                }
            }
            ensure!(
                body.len() + app.len() <= 1024 * 1024,
                "probe response exceeds 1 MiB"
            );
            if op == 0xa0 {
                return Ok((body, app));
            }
            data.clone_from(&self.id);
        }
        bail!("too many OBEX continuations")
    }
    pub async fn notify(&mut self, on: bool) -> Result<()> {
        let mut data = self.request(
            "x-bt/MAP-NotificationRegistration",
            None,
            &[14, 1, on as u8],
        )?;
        field(&mut data, 0x49, &[0x30])?;
        let (op, _) = self.exchange(0x82, &data).await?;
        ensure!(op == 0xa0, "notification registration refused (0x{op:02x})");
        Ok(())
    }
    pub async fn send(&mut self, body: &[u8]) -> Result<()> {
        let mut data = self.request("x-bt/message", Some(""), &[20, 1, 1])?;
        data.push(0xc3);
        data.extend(u32::try_from(body.len())?.to_be_bytes());
        field(&mut data, 0x49, body)?;
        ensure!(
            data.len() + 3 <= self.max,
            "message too large for one packet, nothing sent"
        );
        let (op, r) = self
            .exchange(0x82, &data)
            .await
            .context("submission unknown")?;
        ensure!(
            op == 0xa0,
            "PUT response 0x{op:02x}, no confirmed acceptance"
        );
        ensure!(
            fields(&r)?
                .iter()
                .any(|(k, v)| *k == 1 && v.iter().any(|x| *x != 0)),
            "OK without handle, submission unknown"
        );
        Ok(())
    }
    pub async fn close(&mut self) -> Result<()> {
        let id = self.id.clone();
        self.exchange(0x81, &id).await?;
        Ok(())
    }
}
