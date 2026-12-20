// SPDX-License-Identifier: MPL-2.0

//! One phonebook pull on a dedicated transport, with no shared cache.
#![forbid(unsafe_code)]

mod vcard;
pub use vcard::Card;

use std::time::Duration;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::timeout,
};
use tuxt_obex::{
    Error as Obex, headers,
    session::{Limits, Session},
};

const TARGET: [u8; 16] = 0x796135f0_f0c5_11d8_0966_0800200c9a66_u128.to_be_bytes();

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Denied,
    Empty,
    NoUsableContacts,
    InvalidParameters,
    InvalidCard,
    InvalidPage,
    SizeChanged,
    Limit,
    Timeout,
    Transport(Obex),
}

impl From<Obex> for Error {
    fn from(e: Obex) -> Self {
        match e {
            Obex::Refused(0xc1 | 0xc3) => Self::Denied,
            Obex::Timeout => Self::Timeout,
            other => Self::Transport(other),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PBAP error: {self:?}")
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Copy)]
pub struct Budget {
    pub page_size: u16,
    pub max_pages: u16,
    pub max_cards: u16,
    pub max_bytes: usize,
    pub deadline: Duration,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            page_size: 64,
            max_pages: 512,
            max_cards: 16384,
            max_bytes: 8 * 1024 * 1024,
            deadline: Duration::from_secs(120),
        }
    }
}

/// Returned only after validating every page and rechecking the reported size.
/// The owner must keep snapshots scoped to the originating device.
pub struct Snapshot {
    pub cards: Vec<Card>,
}

fn request(params: &[u8]) -> Vec<u8> {
    let name = "telecom/pb.vcf"
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_be_bytes)
        .collect::<Vec<_>>();
    let mut out = Vec::new();
    for (id, data) in [
        (0x42, b"x-bt/phonebook\0".as_slice()),
        (1, &name),
        (0x4c, params),
    ] {
        // Only fixed local values and fixed-width parameters reach this encoder.
        out.push(id);
        out.extend(((data.len() + 3) as u16).to_be_bytes());
        out.extend(data);
    }
    out
}

fn parameters(metadata: &[u8]) -> Result<Option<u16>, Error> {
    let mut size = None;
    for item in headers(metadata) {
        let h = item?;
        if h.id != 0x4c {
            continue;
        }
        let mut bytes = h.value;
        while !bytes.is_empty() {
            let [tag, len, rest @ ..] = bytes else {
                return Err(Error::InvalidParameters);
            };
            let (value, tail) = rest
                .split_at_checked(usize::from(*len))
                .ok_or(Error::InvalidParameters)?;
            if *tag == 8 {
                let [hi, lo] = value else {
                    return Err(Error::InvalidParameters);
                };
                if size.replace(u16::from_be_bytes([*hi, *lo])).is_some() {
                    return Err(Error::InvalidParameters);
                }
            }
            bytes = tail;
        }
    }
    Ok(size)
}

async fn size<S: AsyncRead + AsyncWrite + Unpin>(session: &mut Session<S>) -> Result<u16, Error> {
    let reply = session.get(&request(&[4, 2, 0, 0])).await?;
    if !reply.body.is_empty() {
        return Err(Error::InvalidParameters);
    }
    parameters(&reply.metadata)?.ok_or(Error::InvalidParameters)
}

async fn collect<S: AsyncRead + AsyncWrite + Unpin>(
    mut session: Session<S>,
    include_email: bool,
    budget: Budget,
) -> Result<Snapshot, Error> {
    let total = size(&mut session).await?;
    if total == 0 {
        return Err(Error::Empty);
    }
    if total > budget.max_cards {
        return Err(Error::Limit);
    }
    let mut cards = Vec::new();
    let mut offset = 0;
    let mut remaining = budget.max_bytes;
    for _ in 0..budget.max_pages {
        let limit = (total - offset).min(budget.page_size);
        let mut params = vec![4, 2];
        params.extend(limit.to_be_bytes());
        params.extend([5, 2]);
        params.extend(offset.to_be_bytes());
        // PropertySelector VERSION, FN, N, TEL and optionally EMAIL (bit 8). Request vCard 3.0.
        params.extend([
            6,
            8,
            0,
            0,
            0,
            0,
            0,
            0,
            u8::from(include_email),
            0x87,
            7,
            1,
            1,
        ]);
        let page = session.get(&request(&params)).await?;
        if parameters(&page.metadata)?.is_some_and(|n| n != total) {
            return Err(Error::SizeChanged);
        }
        remaining = remaining.checked_sub(page.body.len()).ok_or(Error::Limit)?;
        let received = vcard::page(&page.body, limit, include_email)?;
        offset += received.len() as u16;
        cards.extend(received);
        if offset == total {
            break;
        }
    }
    if offset != total {
        return Err(Error::Limit);
    }
    if size(&mut session).await? != total {
        return Err(Error::SizeChanged);
    }
    if !cards.iter().any(Card::usable) {
        return Err(Error::NoUsableContacts);
    }
    session.disconnect().await?;
    Ok(Snapshot { cards })
}

/// Errors and cancellation drop this transport and expose no partial snapshot.
pub async fn pull<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    limits: Limits,
    budget: Budget,
) -> Result<Snapshot, Error> {
    pull_selected(stream, limits, budget, false).await
}

pub async fn pull_selected<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    limits: Limits,
    budget: Budget,
    include_email: bool,
) -> Result<Snapshot, Error> {
    if budget.page_size == 0 || budget.max_pages == 0 || budget.deadline.is_zero() {
        return Err(Error::Limit);
    }
    timeout(budget.deadline, async {
        let session = Session::connect(stream, Some(&TARGET), limits).await?;
        collect(session, include_email, budget).await
    })
    .await
    .map_err(|_| Error::Timeout)?
}
