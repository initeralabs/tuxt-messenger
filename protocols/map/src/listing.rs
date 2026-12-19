// SPDX-License-Identifier: MPL-2.0

use crate::{Error, Handle, bmessage::Message};
use Error::InvalidListing as Bad;
use quick_xml::{
    Reader, XmlVersion,
    events::{BytesStart, Event},
};

pub struct Entry {
    pub handle: Handle,
    /// Multiple addresses in either listing field. Do not retain recipients.
    pub multiple_addresses: bool,
    pub sender_name: Option<String>,
    pub sender_address: Option<String>,
    pub subject: Option<String>,
    pub message_type: Option<String>,
    pub datetime: Option<String>,
}

#[derive(PartialEq, Eq, Debug)]
pub enum SenderEvidence {
    Missing,
    ListingOnly,
    OriginatorOnly,
    Agreement,
    Uncertain,
}

impl Entry {
    /// Compare only with the matching retrieval. Never use a display name as an address.
    pub fn sender_evidence(&self, message: &Message) -> SenderEvidence {
        use SenderEvidence::*;
        let mut addresses = message
            .originators
            .iter()
            .flat_map(|card| card.phones.iter().chain(&card.emails));
        let first = addresses.next();
        if addresses.next().is_some() || message.originators.len() > 1 {
            return Uncertain;
        }
        match (self.sender_address.as_deref(), first) {
            (None, None) => Missing,
            (None, Some(_)) => OriginatorOnly,
            (Some(_), None) => ListingOnly,
            (Some(a), Some(b)) if a.eq_ignore_ascii_case(b) => Agreement,
            _ => Uncertain,
        }
    }
}

fn entry(tag: &BytesStart<'_>) -> Result<Entry, Error> {
    let (
        mut handle,
        mut sender_name,
        mut sender_address,
        mut subject,
        mut message_type,
        mut datetime,
    ) = (None, None, None, None, None, None);
    let mut multiple_addresses = false;
    for attr in tag.attributes() {
        let attr = attr.map_err(|_| Bad)?;
        let value = attr
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|_| Bad)?;
        if value.is_empty() {
            continue;
        }
        if matches!(
            attr.key.as_ref(),
            b"sender_addressing" | b"recipient_addressing"
        ) {
            multiple_addresses |= value
                .split([',', ';'])
                .filter(|part| !part.trim().is_empty())
                .nth(1)
                .is_some();
        }
        match attr.key.as_ref() {
            b"handle" => handle = Some(Handle::parse(&value)?),
            b"sender_name" => sender_name = Some(value.into_owned()),
            b"sender_addressing" => sender_address = Some(value.into_owned()),
            b"subject" => subject = Some(value.into_owned()),
            b"type" => message_type = Some(value.into_owned()),
            b"datetime" => datetime = Some(value.into_owned()),
            _ => {}
        }
    }
    Ok(Entry {
        handle: handle.ok_or(Bad)?,
        multiple_addresses,
        sender_name,
        sender_address,
        subject,
        message_type,
        datetime,
    })
}

/// Require one complete listing and reject nested or excess rows.
pub fn parse(xml: &[u8], max: u16) -> Result<Vec<Entry>, Error> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().expand_empty_elements = true;
    reader.config_mut().trim_text(true);
    let mut entries = Vec::new();
    let mut depth = 0;
    let mut done = false;
    loop {
        match reader.read_event().map_err(|_| Bad)? {
            Event::Decl(_) if depth == 0 && !done => (),
            Event::Comment(_) => (),
            Event::Start(t) if !done && depth == 0 && t.name().as_ref() == b"MAP-msg-listing" => {
                for attr in t.attributes() {
                    attr.map_err(|_| Bad)?;
                }
                depth = 1;
            }
            Event::Start(t)
                if depth == 1
                    && t.name().as_ref() == b"msg"
                    && entries.len() < usize::from(max) =>
            {
                entries.push(entry(&t)?);
                depth = 2;
            }
            Event::End(_) if depth > 0 => {
                depth -= 1;
                done = depth == 0;
            }
            Event::Eof if done => return Ok(entries),
            _ => return Err(Bad),
        }
    }
}
