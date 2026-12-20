// SPDX-License-Identifier: MPL-2.0

//! MAP client for one selected message store folder. No device discovery or retries.
#![forbid(unsafe_code)]

pub mod bmessage;
pub mod inbox;
pub mod listing;
pub mod mns;
mod submission;
pub use submission::{Attempt, Submission};

use tokio::io::{AsyncRead, AsyncWrite};
use tuxt_obex::{
    Error as Obex,
    session::{Folder, Limits, Session},
};

const MAS: [u8; 16] = 0xbb582b40_420c_11db_b0de_0800200c9a66_u128.to_be_bytes();

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidAddress,
    InvalidMessage,
    InvalidListing,
    InvalidEvent,
    InvalidHandle,
    TooLarge,
    WrongFolder,
    Navigation(usize, Obex),
    Obex(Obex),
}
impl From<Obex> for Error {
    fn from(e: Obex) -> Self {
        match e {
            Obex::SendLimit => Self::TooLarge,
            _ => Self::Obex(e),
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Obex(e) => write!(f, "MAP transport: {e}"),
            _ => write!(f, "MAP error: {self:?}"),
        }
    }
}
impl std::error::Error for Error {}

/// Preserve the wire spelling. Identity comparison also requires device and store scope.
#[derive(Clone)]
pub struct Handle(String);
impl Handle {
    pub fn parse(s: &str) -> Result<Self, Error> {
        if !(1..=16).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::InvalidHandle);
        }
        Ok(Self(s.into()))
    }
    /// Numeric equivalence applies only within a single scoped MAP store.
    pub fn numeric(&self) -> u64 {
        u64::from_str_radix(&self.0, 16).expect("validated hexadecimal handle")
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn field(out: &mut Vec<u8>, id: u8, value: &[u8]) -> Result<(), Error> {
    let size = u16::try_from(value.len())
        .ok()
        .and_then(|n| n.checked_add(3))
        .ok_or(Error::TooLarge)?;
    out.push(id);
    out.extend(size.to_be_bytes());
    out.extend(value);
    Ok(())
}

fn request(kind: &[u8], name: &str, params: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    field(&mut out, 0x42, kind)?;
    let mut encoded = Vec::new();
    if !name.is_empty() {
        encoded.extend(name.encode_utf16().chain([0]).flat_map(u16::to_be_bytes));
    }
    field(&mut out, 1, &encoded)?;
    field(&mut out, 0x4c, params)?;
    Ok(out)
}

#[derive(PartialEq, Eq)]
pub enum Mailbox {
    Inbox,
    Sent,
    Outbox,
}

impl Mailbox {
    fn segment(&self) -> &'static str {
        match self {
            Mailbox::Inbox => "inbox",
            Mailbox::Sent => "sent",
            Mailbox::Outbox => "outbox",
        }
    }
}

/// Evidence from a bounded, metadata-only pagination check.
#[derive(Debug, PartialEq, Eq)]
pub enum Overlap {
    Verified,
    ShortPage,
    MovingWindow,
    Mismatch,
}

/// Opaque, unordered pair for comparing the same store across sessions.
/// Never expose the underlying handles in diagnostics.
#[derive(PartialEq, Eq)]
pub struct ListingSample([u64; 2]);

pub struct Client<S> {
    session: Session<S>,
    mailbox: Mailbox,
}

/// A MAS connection before folder selection. A permission-only caller
/// can disconnect here without granting itself mailbox operations.
pub struct MasSession<S>(Session<S>);

impl<S: AsyncRead + AsyncWrite + Unpin> MasSession<S> {
    pub async fn connect(stream: S, limits: Limits) -> Result<Self, Error> {
        Ok(Self(Session::connect(stream, Some(&MAS), limits).await?))
    }

    pub async fn disconnect(self) -> Result<(), Error> {
        Ok(self.0.disconnect().await?)
    }

    /// The notification endpoint must already be listening.
    pub async fn register_notifications(&mut self) -> Result<(), Error> {
        notifications(&mut self.0, true).await
    }

    pub async fn open(self, mailbox: Mailbox) -> Result<Client<S>, Error> {
        let mut session = self.0;
        for (depth, segment) in ["telecom", "msg", mailbox.segment()]
            .into_iter()
            .enumerate()
        {
            session
                .set_path(Folder::Child(segment))
                .await
                .map_err(|e| Error::Navigation(depth, e))?;
        }
        Ok(Client { session, mailbox })
    }
}

async fn notifications<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Session<S>,
    enabled: bool,
) -> Result<(), Error> {
    let mut fields = Vec::new();
    field(&mut fields, 0x42, b"x-bt/MAP-NotificationRegistration\0")?;
    field(&mut fields, 0x4c, &[14, 1, u8::from(enabled)])?;
    field(&mut fields, 0x49, b"0")?;
    session.put(&fields).await?;
    Ok(())
}

impl<S: AsyncRead + AsyncWrite + Unpin> Client<S> {
    pub async fn connect(stream: S, limits: Limits, mailbox: Mailbox) -> Result<Self, Error> {
        MasSession::connect(stream, limits)
            .await?
            .open(mailbox)
            .await
    }

    /// Retain the notification subscription while changing sibling folders.
    /// A failed or interrupted move consumes the session to avoid stale routing.
    pub async fn select(mut self, mailbox: Mailbox) -> Result<Self, Error> {
        if self.mailbox != mailbox {
            self.session
                .set_path(Folder::Parent)
                .await
                .map_err(|e| Error::Navigation(1, e))?;
            self.session
                .set_path(Folder::Child(mailbox.segment()))
                .await
                .map_err(|e| Error::Navigation(2, e))?;
            self.mailbox = mailbox;
        }
        Ok(self)
    }

    /// Register only after the notification endpoint is available.
    pub async fn notifications(&mut self, enabled: bool) -> Result<(), Error> {
        notifications(&mut self.session, enabled).await
    }

    /// Request the current visible listing size only, as in the M0 pagination
    /// experiment. MaxListCount zero requests no entries. Never fetch a page
    /// as a fallback if the server omits MessagesListingSize.
    pub async fn listing_size(&mut self) -> Result<u16, Error> {
        let fields = request(b"x-bt/MAP-msg-listing\0", "", &[1, 2, 0, 0])?;
        let object = self.session.get(&fields).await?;
        if !object.body.is_empty() {
            return Err(Error::InvalidListing);
        }
        let mut size = None;
        for header in tuxt_obex::headers(&object.metadata) {
            let header = header?;
            if header.id != 0x4c {
                continue;
            }
            let mut params = header.value;
            while !params.is_empty() {
                let [tag, length, rest @ ..] = params else {
                    return Err(Error::InvalidListing);
                };
                let (value, tail) = rest
                    .split_at_checked(usize::from(*length))
                    .ok_or(Error::InvalidListing)?;
                if *tag == 0x12 {
                    if size.is_some() {
                        return Err(Error::InvalidListing);
                    }
                    size = Some(u16::from_be_bytes(
                        value.try_into().map_err(|_| Error::InvalidListing)?,
                    ));
                }
                params = tail;
            }
        }
        size.ok_or(Error::InvalidListing)
    }

    /// Check the first listing page without exposing any rows to the caller.
    /// As in M0 pagination, request datetime only in addition to the handle.
    /// A zero mask can enable every field on some servers.
    pub async fn check_listing(&mut self) -> Result<(), Error> {
        self.diagnostic_page(0, 1).await.map(|_| ())
    }

    async fn diagnostic_page(&mut self, offset: u8, count: u8) -> Result<Vec<u64>, Error> {
        // MaxListCount, ListStartOffset, ParameterMask=DateTime.
        let params = [1, 2, 0, count, 2, 2, 0, offset, 16, 4, 0, 0, 0, 2];
        let fields = request(b"x-bt/MAP-msg-listing\0", "", &params)?;
        let object = self.session.get(&fields).await?;
        Ok(listing::parse(&object.body, u16::from(count))?
            .into_iter()
            .map(|entry| entry.handle.numeric())
            .collect())
    }

    /// Obtain two distinct leading identifiers, if available, using the M0
    /// metadata mask. Compare samples only for the same phone and store.
    pub async fn listing_sample(&mut self) -> Result<Option<ListingSample>, Error> {
        let page = self.diagnostic_page(0, 2).await?;
        let [a, b] = page.as_slice() else {
            return Ok(None);
        };
        if a == b {
            return Err(Error::InvalidListing);
        }
        let mut ids = [*a, *b];
        ids.sort_unstable();
        Ok(Some(ListingSample(ids)))
    }

    /// Follow the M0 overlap check and verify that the leading page stayed
    /// stable. Scope comparisons to this session. Never fetch message bodies.
    pub async fn check_overlap(&mut self) -> Result<Overlap, Error> {
        let first = self.diagnostic_page(0, 2).await?;
        let [a, b] = first.as_slice() else {
            return Ok(Overlap::ShortPage);
        };
        if a == b {
            return Ok(Overlap::Mismatch);
        }
        let overlap = self.diagnostic_page(1, 1).await?;
        if self.diagnostic_page(0, 2).await? != first {
            return Ok(Overlap::MovingWindow);
        }
        Ok(if overlap.as_slice() == [*b] {
            Overlap::Verified
        } else {
            Overlap::Mismatch
        })
    }

    pub async fn list(&mut self, offset: u16, count: u16) -> Result<Vec<listing::Entry>, Error> {
        self.list_inner(offset, count, 0x1f, None).await
    }

    /// Supplemental inbox evidence only. Request sender and recipient
    /// addressing without subjects or names. The parser discards recipients.
    pub async fn list_participants(&mut self, count: u16) -> Result<Vec<listing::Entry>, Error> {
        self.list_inner(0, count, (1 << 3) | (1 << 5), None).await
    }

    /// Request short subjects only, for matching a controlled reply before retrieval.
    pub async fn previews(&mut self, count: u16, length: u8) -> Result<Vec<listing::Entry>, Error> {
        if length == 0 {
            return Err(Error::InvalidListing);
        }
        self.list_inner(0, count, 1, Some(length)).await
    }

    async fn list_inner(
        &mut self,
        offset: u16,
        count: u16,
        mask: u8,
        preview: Option<u8>,
    ) -> Result<Vec<listing::Entry>, Error> {
        if count == 0 {
            return Err(Error::InvalidListing);
        }
        // MaxListCount, ListStartOffset and ParameterMask.
        let [a, b] = count.to_be_bytes();
        let [c, d] = offset.to_be_bytes();
        let mut params = vec![1, 2, a, b, 2, 2, c, d, 16, 4, 0, 0, 0, mask];
        if let Some(length) = preview {
            params.extend([19, 1, length]);
        }
        let fields = request(b"x-bt/MAP-msg-listing\0", "", &params)?;
        let object = self.session.get(&fields).await?;
        listing::parse(&object.body, count)
    }

    pub async fn retrieve(&mut self, handle: &Handle) -> Result<bmessage::Message, Error> {
        let fields = request(b"x-bt/message\0", handle.as_str(), &[20, 1, 1])?;
        let object = self.session.get(&fields).await?;
        bmessage::decode(&object.body)
    }

    /// Start a new attempt on each call. Use a retained [Attempt] instead
    /// when the caller may cancel or reconnect during submission.
    pub async fn push(&mut self, address: &str, text: &str) -> Result<Submission, Error> {
        if self.mailbox != Mailbox::Outbox {
            return Err(Error::WrongFolder);
        }
        Attempt::new(address, text)?.submit(self).await
    }

    pub async fn disconnect(self) -> Result<(), Error> {
        Ok(self.session.disconnect().await?)
    }
}
