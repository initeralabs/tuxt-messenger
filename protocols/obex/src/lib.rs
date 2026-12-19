// SPDX-License-Identifier: MPL-2.0

//! OBEX packet framing, header decoding and client sessions.
#![forbid(unsafe_code)]

use std::{fmt, io};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub mod session;

const PREFIX: u16 = 3;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidLength,
    ReceiveLimit,
    SendLimit,
    InvalidHeaderLength,
    TruncatedHeader,
    TruncatedPacket,
    Io(io::ErrorKind),
    InvalidLimits,
    InvalidResponse,
    InvalidFolder,
    ConflictingHeader,
    Timeout,
    ResponseLimit,
    ContinuationLimit,
    Refused(u8),
    Closed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidLength => "packet length below prefix size",
            Self::ReceiveLimit => "packet exceeds receive limit",
            Self::SendLimit => "packet exceeds send limit",
            Self::InvalidHeaderLength => "header length below prefix size",
            Self::TruncatedHeader => "incomplete header",
            Self::TruncatedPacket => "incomplete packet",
            Self::Io(kind) => return write!(f, "OBEX transport error ({kind})"),
            Self::InvalidLimits => "invalid session limits",
            Self::InvalidResponse => "invalid OBEX response",
            Self::InvalidFolder => "expected one folder segment",
            Self::ConflictingHeader => "session owns routing headers",
            Self::Timeout => "OBEX operation timed out",
            Self::ResponseLimit => "GET response exceeds byte limit",
            Self::ContinuationLimit => "GET continuation limit exceeded",
            Self::Refused(_) => "OBEX request refused",
            Self::Closed => "OBEX transport discarded",
        })
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::UnexpectedEof => Self::TruncatedPacket,
            kind => Self::Io(kind),
        }
    }
}

pub struct Packet {
    pub code: u8,
    pub payload: Vec<u8>,
}

/// Own the transport exclusively. Limits include the three-byte packet prefix.
/// A pending operation holds the stream until success, so cancellation or
/// failure drops it and subsequent operations return Error::Closed.
pub struct Codec<S> {
    stream: Option<S>,
    receive_limit: u16,
    send_limit: u16,
}

impl<S> Codec<S> {
    pub fn new(stream: S, receive_limit: u16, send_limit: u16) -> Result<Self, Error> {
        if receive_limit < PREFIX || send_limit < PREFIX {
            return Err(Error::InvalidLength);
        }
        Ok(Self {
            stream: Some(stream),
            receive_limit,
            send_limit,
        })
    }
}

impl<S: AsyncRead + Unpin> Codec<S> {
    pub async fn read(&mut self) -> Result<Packet, Error> {
        let mut stream = self.stream.take().ok_or(Error::Closed)?;
        let mut prefix = [0; 3];
        stream.read_exact(&mut prefix).await?;
        let [code, hi, lo] = prefix;
        let length = u16::from_be_bytes([hi, lo]);
        if length > self.receive_limit {
            return Err(Error::ReceiveLimit);
        }
        let size = length.checked_sub(PREFIX).ok_or(Error::InvalidLength)?;
        let mut payload = vec![0; usize::from(size)];
        stream.read_exact(&mut payload).await?;
        self.stream = Some(stream);
        Ok(Packet { code, payload })
    }
}

impl<S: AsyncWrite + Unpin> Codec<S> {
    /// SendLimit is a preflight failure. No bytes have been submitted.
    pub async fn write(&mut self, code: u8, payload: &[u8]) -> Result<(), Error> {
        if self.stream.is_none() {
            return Err(Error::Closed);
        }
        let length = u16::try_from(payload.len())
            .ok()
            .and_then(|n| n.checked_add(PREFIX))
            .filter(|&n| n <= self.send_limit)
            .ok_or(Error::SendLimit)?;
        let mut stream = self.stream.take().ok_or(Error::Closed)?;
        let [hi, lo] = length.to_be_bytes();
        stream.write_all(&[code, hi, lo]).await?;
        stream.write_all(payload).await?;
        stream.flush().await?;
        self.stream = Some(stream);
        Ok(())
    }
}

pub struct Header<'a> {
    pub id: u8,
    pub value: &'a [u8],
}

/// Pass only the header region after any operation-specific fields.
/// Consume through the end to validate every header. Values remain wire bytes.
pub fn headers(mut bytes: &[u8]) -> impl Iterator<Item = Result<Header<'_>, Error>> {
    std::iter::from_fn(move || {
        let (&id, rest) = bytes.split_first()?;
        let input = std::mem::take(&mut bytes);
        let (start, length) = match id >> 6 {
            2 => (1, 2),
            3 => (1, 5),
            _ => {
                let [hi, lo, ..] = rest else {
                    return Some(Err(Error::TruncatedHeader));
                };
                (3, usize::from(u16::from_be_bytes([*hi, *lo])))
            }
        };
        if length < start {
            return Some(Err(Error::InvalidHeaderLength));
        }
        let Some((field, tail)) = input.split_at_checked(length) else {
            return Some(Err(Error::TruncatedHeader));
        };
        bytes = tail;
        Some(Ok(Header {
            id,
            value: &field[start..],
        }))
    })
}
