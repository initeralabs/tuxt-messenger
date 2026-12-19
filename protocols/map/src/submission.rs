// SPDX-License-Identifier: MPL-2.0

use crate::{Client, Error, Handle, Mailbox, bmessage, field, request};
use tokio::io::{AsyncRead, AsyncWrite};
use tuxt_obex::{Error as Obex, headers};

#[derive(Clone)]
#[must_use]
pub enum Submission {
    Accepted(Handle),
    Rejected(u8),
    Unknown,
}

fn acknowledgement(bytes: &[u8]) -> Option<Handle> {
    let mut handle = None;
    for field in headers(bytes) {
        let field = field.ok()?;
        if field.id == 1 {
            let raw = field.value.strip_suffix(&[0, 0])?;
            if handle.is_some() || raw.len() > 32 || raw.len() % 2 != 0 {
                return None;
            }
            let name = String::from_utf16(
                &raw.as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_be_bytes)
                    .collect::<Vec<_>>(),
            )
            .ok()?;
            handle = Some(Handle::parse(&name).ok()?);
        }
    }
    handle
}

/// One in-memory submission, independent of transport lifetime. Keep this
/// value across reconnects. Create a new one only for a separately authorized send.
pub struct Attempt(State);

enum State {
    Prepared(Vec<u8>),
    Finished(Submission),
}

impl Attempt {
    pub fn new(address: &str, text: &str) -> Result<Self, Error> {
        let body = bmessage::encode(address, text)?;
        let mut fields = request(b"x-bt/message\0", "", &[20, 1, 1])?;
        fields.push(0xc3);
        fields.extend((body.len() as u32).to_be_bytes());
        field(&mut fields, 0x49, &body)?;
        Ok(Self(State::Prepared(fields)))
    }

    /// None means no PUT was attempted. Empty or unavailable Sent listings
    /// supply no evidence that could change a recorded outcome.
    pub fn outcome(&self) -> Option<&Submission> {
        match &self.0 {
            State::Prepared(_) => None,
            State::Finished(outcome) => Some(outcome),
        }
    }

    /// Repeated calls return the original result without touching the stream.
    /// Only a local preflight failure leaves this attempt unsubmitted.
    pub async fn submit<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        client: &mut Client<S>,
    ) -> Result<Submission, Error> {
        // Install Unknown before the first possible suspension. Dropping
        // the future also drops the payload, leaving no path to replay it.
        let fields = match &mut self.0 {
            State::Finished(outcome) => return Ok(outcome.clone()),
            State::Prepared(_) if client.mailbox != Mailbox::Outbox => {
                return Err(Error::WrongFolder);
            }
            State::Prepared(fields) => std::mem::take(fields),
        };
        self.0 = State::Finished(Submission::Unknown);
        let outcome = match client.session.put(&fields).await {
            Ok(bytes) => acknowledgement(&bytes).map_or(Submission::Unknown, Submission::Accepted),
            // A timeout or server-side failure can follow a side effect.
            // Reserve Rejected for explicit request and database refusals.
            Err(Obex::Refused(code @ (0xc0..=0xc7 | 0xc9..=0xcf | 0xe0..=0xe1))) => {
                Submission::Rejected(code)
            }
            Err(e @ (Obex::SendLimit | Obex::Closed)) => {
                self.0 = State::Prepared(fields);
                return Err(e.into());
            }
            Err(_) => Submission::Unknown,
        };
        self.0 = State::Finished(outcome.clone());
        Ok(outcome)
    }
}
