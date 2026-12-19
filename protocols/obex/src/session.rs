// SPDX-License-Identifier: MPL-2.0

//! Serialized OBEX client operations over an exclusively owned transport.

use crate::{Codec, Error, Packet, headers};
use std::time::Duration;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::timeout,
};

const MIN_PACKET: u16 = 255;
const OK: u8 = 0xa0;
const CONTINUE: u8 = 0x90;
const CONNECTION_ID: u8 = 0xcb;

#[derive(Clone, Copy)]
pub struct Limits {
    pub receive_packet: u16,
    /// Sum of GET response payload lengths, including header overhead.
    pub response_bytes: usize,
    /// Number of follow-up requests allowed after the initial GET.
    pub continuations: u16,
    pub operation_timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            receive_packet: u16::MAX,
            response_bytes: 1024 * 1024,
            continuations: 127,
            operation_timeout: Duration::from_secs(30),
        }
    }
}

pub enum Folder<'a> {
    Root,
    Parent,
    Child(&'a str),
}

#[derive(Default)]
pub struct Object {
    pub body: Vec<u8>,
    /// Encoded non-body headers in response order, for profile-specific decoding.
    pub metadata: Vec<u8>,
}

pub struct Session<S> {
    codec: Codec<S>,
    id: Vec<u8>,
    limits: Limits,
}

fn check_status(code: u8) -> Result<(), Error> {
    match code {
        OK => Ok(()),
        0xb0..=0xef => Err(Error::Refused(code)),
        _ => Err(Error::InvalidResponse),
    }
}

fn validate_headers(bytes: &[u8]) -> Result<(), Error> {
    headers(bytes).try_for_each(|field| field.map(|_| ()))
}

impl<S: AsyncRead + AsyncWrite + Unpin> Session<S> {
    /// Connect to an optional binary Target. The initial request fits the
    /// minimum packet size before we learn the peer's receive limit.
    pub async fn connect(stream: S, target: Option<&[u8]>, limits: Limits) -> Result<Self, Error> {
        if limits.receive_packet < MIN_PACKET || limits.operation_timeout.is_zero() {
            return Err(Error::InvalidLimits);
        }
        let mut codec = Codec::new(stream, limits.receive_packet, MIN_PACKET)?;
        let [hi, lo] = limits.receive_packet.to_be_bytes();
        let mut request = vec![0x10, 0, hi, lo];
        if let Some(target) = target {
            if target.len() > usize::from(MIN_PACKET) - 10 {
                return Err(Error::SendLimit);
            }
            request.extend([0x46, 0, (target.len() + 3) as u8]);
            request.extend(target);
        }
        let packet = timeout(limits.operation_timeout, async {
            codec.write(0x80, &request).await?;
            codec.read().await
        })
        .await
        .map_err(|_| Error::Timeout)??;
        check_status(packet.code)?;
        let [version, 0, hi, lo, fields @ ..] = packet.payload.as_slice() else {
            return Err(Error::InvalidResponse);
        };
        let max = u16::from_be_bytes([*hi, *lo]);
        if version >> 4 != 1 || max < MIN_PACKET {
            return Err(Error::InvalidResponse);
        }
        codec.send_limit = max;
        let mut id = Vec::new();
        let mut who = None;
        for field in headers(fields) {
            let field = field?;
            if field.id == 0x4a
                && (who.replace(field.value).is_some() || target.is_some_and(|t| t != field.value))
            {
                return Err(Error::InvalidResponse);
            }
            if field.id == CONNECTION_ID {
                if !id.is_empty() || field.value == [0xff; 4] {
                    return Err(Error::InvalidResponse);
                }
                id.push(CONNECTION_ID);
                id.extend(field.value);
            }
        }
        Ok(Self { codec, id, limits })
    }

    pub fn send_limit(&self) -> u16 {
        self.codec.send_limit
    }

    fn check_size(&self, extra: usize) -> Result<(), Error> {
        if self.codec.stream.is_none() {
            return Err(Error::Closed);
        }
        if extra > usize::from(self.send_limit()) - 3 - self.id.len() {
            return Err(Error::SendLimit);
        }
        Ok(())
    }

    /// Change one folder without creating it.
    pub async fn set_path(&mut self, folder: Folder<'_>) -> Result<(), Error> {
        let mut request = vec![
            if matches!(folder, Folder::Parent) {
                3
            } else {
                2
            },
            0,
        ];
        request.extend(&self.id);
        match folder {
            Folder::Parent => (),
            Folder::Root => request.extend([1, 0, 3]),
            Folder::Child(name) => {
                if matches!(name, "" | "." | "..") || name.contains(['/', '\0']) {
                    return Err(Error::InvalidFolder);
                }
                self.check_size(name.len())?;
                let length = 5 + name.encode_utf16().count() * 2;
                self.check_size(2 + length)?;
                request.push(1);
                request.extend((length as u16).to_be_bytes());
                request.extend(name.encode_utf16().chain([0]).flat_map(u16::to_be_bytes));
            }
        }
        self.command(0x85, &request).await
    }

    fn request(&self, fields: &[u8]) -> Result<Vec<u8>, Error> {
        self.check_size(fields.len())?;
        for field in headers(fields) {
            if matches!(field?.id, CONNECTION_ID | 0x46) {
                return Err(Error::ConflictingHeader);
            }
        }
        let mut request = self.id.clone();
        request.extend(fields);
        Ok(request)
    }

    /// Single final PUT. After preflight, a lost response must never be retried automatically.
    pub async fn put(&mut self, fields: &[u8]) -> Result<Vec<u8>, Error> {
        let request = self.request(fields)?;
        let result = timeout(self.limits.operation_timeout, async {
            let packet = self.exchange(0x82, &request).await?;
            validate_headers(&packet.payload)?;
            check_status(packet.code)?;
            Ok(packet.payload)
        })
        .await;
        self.finish(result)
    }

    /// Supply complete encoded headers without a Connection ID or Target.
    pub async fn get(&mut self, fields: &[u8]) -> Result<Object, Error> {
        let request = self.request(fields)?;
        let duration = self.limits.operation_timeout;
        let result = timeout(duration, self.collect(request)).await;
        self.finish(result)
    }

    async fn collect(&mut self, mut request: Vec<u8>) -> Result<Object, Error> {
        let mut remaining = self.limits.response_bytes;
        let mut object = Object::default();
        let mut body_started = false;
        let mut followups = self.limits.continuations;
        loop {
            let packet = self.exchange(0x83, &request).await?;
            if !matches!(packet.code, CONTINUE | OK) {
                validate_headers(&packet.payload)?;
                check_status(packet.code)?;
            }
            remaining = remaining
                .checked_sub(packet.payload.len())
                .ok_or(Error::ResponseLimit)?;
            let mut ended = false;
            let mut offset = 0;
            for field in headers(&packet.payload) {
                let field = field?;
                let start = offset;
                offset += field.value.len() + if field.id < 0x80 { 3 } else { 1 };
                match field.id {
                    0x48 | 0x49 => {
                        if ended || (field.id == 0x49 && packet.code == CONTINUE) {
                            return Err(Error::InvalidResponse);
                        }
                        body_started = true;
                        ended = field.id == 0x49;
                        object.body.extend(field.value);
                    }
                    _ => object.metadata.extend(&packet.payload[start..offset]),
                }
            }
            if packet.code == OK {
                if body_started && !ended {
                    return Err(Error::InvalidResponse);
                }
                return Ok(object);
            }
            followups = followups.checked_sub(1).ok_or(Error::ContinuationLimit)?;
            request.truncate(self.id.len());
        }
    }

    async fn exchange(&mut self, code: u8, request: &[u8]) -> Result<Packet, Error> {
        self.codec.write(code, request).await?;
        self.codec.read().await
    }

    async fn command(&mut self, code: u8, request: &[u8]) -> Result<(), Error> {
        let result = timeout(self.limits.operation_timeout, async {
            let packet = self.exchange(code, request).await?;
            validate_headers(&packet.payload)?;
            check_status(packet.code)
        })
        .await;
        self.finish(result)
    }

    // Codec drops the transport on cancellation during I/O. Also discard
    // sessions abandoned between frames, e.g. after a continuation limit.
    fn finish<T>(
        &mut self,
        result: Result<Result<T, Error>, tokio::time::error::Elapsed>,
    ) -> Result<T, Error> {
        let result = result.unwrap_or(Err(Error::Timeout));
        if !matches!(result, Ok(_) | Err(Error::Refused(_))) {
            self.codec.stream = None;
        }
        result
    }

    /// Consume the session even if the peer refuses or fails to reply.
    pub async fn disconnect(mut self) -> Result<(), Error> {
        let request = std::mem::take(&mut self.id);
        self.command(0x81, &request).await
    }
}
