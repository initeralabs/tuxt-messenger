// SPDX-License-Identifier: MPL-2.0

//! Message Notification Service on an already authenticated callback stream.
//! The transport owner verifies the peer and supplies its connection generation.

use crate::{Error, Handle, field};
use Error::InvalidEvent as Bad;
use quick_xml::{
    Reader, XmlVersion,
    events::{BytesStart, Event as Xml},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader},
    time::timeout,
};
use tuxt_obex::{Codec, Error as Obex, headers, session::Limits};

const TARGET: [u8; 16] = 0xbb582b41_420c_11db_b0de_0800200c9a66_u128.to_be_bytes();
const ID: [u8; 4] = 1_u32.to_be_bytes();

#[derive(PartialEq, Eq, Debug)]
pub enum Kind {
    NewMessage,
    MessageDeleted,
    MessageShift,
    SendingSuccess,
    SendingFailure,
    DeliverySuccess,
    DeliveryFailure,
    ReadStatusChanged,
    Other,
}

pub struct Event {
    pub generation: u64,
    pub instance: u8,
    pub kind: Kind,
    pub handle: Option<Handle>,
    pub folder: Option<String>,
}

fn event(tag: &BytesStart<'_>, generation: u64, instance: u8) -> Result<Event, Error> {
    let mut kind = None;
    let mut handle = None;
    let mut folder = None;
    for item in tag.attributes() {
        let attr = item.map_err(|_| Bad)?;
        let value = attr
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|_| Bad)?;
        match attr.key.as_ref() {
            b"type" => {
                kind = Some(match value.as_ref() {
                    "NewMessage" => Kind::NewMessage,
                    "MessageDeleted" => Kind::MessageDeleted,
                    "MessageShift" => Kind::MessageShift,
                    "SendingSuccess" => Kind::SendingSuccess,
                    "SendingFailure" => Kind::SendingFailure,
                    "DeliverySuccess" => Kind::DeliverySuccess,
                    "DeliveryFailure" => Kind::DeliveryFailure,
                    "ReadStatusChanged" => Kind::ReadStatusChanged,
                    "" => return Err(Bad),
                    _ => Kind::Other,
                })
            }
            b"handle" => handle = Some(Handle::parse(&value)?),
            b"folder" => folder = Some(value.into_owned()),
            _ => {}
        }
    }
    let kind = kind.ok_or(Bad)?;
    if kind != Kind::Other && handle.is_none() {
        return Err(Bad);
    }
    Ok(Event {
        generation,
        instance,
        kind,
        handle,
        folder,
    })
}

fn parse(xml: &[u8], generation: u64, instance: u8) -> Result<Event, Error> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);
    reader.config_mut().expand_empty_elements = true;
    let mut report = None;
    let mut depth = 0;
    let mut done = false;
    loop {
        match reader.read_event().map_err(|_| Bad)? {
            Xml::Decl(_) if depth == 0 && !done => (),
            Xml::Comment(_) => (),
            Xml::Start(tag)
                if depth == 0 && !done && tag.name().as_ref() == b"MAP-event-report" =>
            {
                for attr in tag.attributes() {
                    attr.map_err(|_| Bad)?;
                }
                depth = 1;
            }
            Xml::Start(tag)
                if depth == 1 && report.is_none() && tag.name().as_ref() == b"event" =>
            {
                report = Some(event(&tag, generation, instance)?);
                depth = 2;
            }
            Xml::End(_) if depth > 0 => {
                depth -= 1;
                done = depth == 0;
            }
            Xml::Eof if done => return report.ok_or(Bad),
            _ => return Err(Bad),
        }
    }
}

fn connect(payload: &[u8], max: u16) -> Result<Vec<u8>, Error> {
    let [version, 0, hi, lo, fields @ ..] = payload else {
        return Err(Bad);
    };
    if version >> 4 != 1 || u16::from_be_bytes([*hi, *lo]) < 255 {
        return Err(Bad);
    }
    let mut target = None;
    for item in headers(fields) {
        let h = item?;
        if h.id == 0x46 && target.replace(h.value).is_some() {
            return Err(Bad);
        }
    }
    if target != Some(TARGET.as_slice()) {
        return Err(Bad);
    }
    let [hi, lo] = max.to_be_bytes();
    let mut reply = vec![16, 0, hi, lo, 0xcb];
    reply.extend(ID);
    field(&mut reply, 0x4a, &TARGET)?;
    Ok(reply)
}

#[derive(Default)]
struct Report {
    body: Vec<u8>,
    instance: Option<u8>,
    typed: bool,
    ended: bool,
    declared: Option<u32>,
}

impl Report {
    fn append(&mut self, fields: &[u8], first: bool) -> Result<(), Error> {
        let mut connection = false;
        for item in headers(fields) {
            let h = item?;
            match h.id {
                0xcb if !connection && h.value == ID => connection = true,
                0x42 if !self.typed && h.value == b"x-bt/MAP-event-report\0" => self.typed = true,
                0x4c => {
                    let mut params = h.value;
                    while !params.is_empty() {
                        let [tag, len, rest @ ..] = params else {
                            return Err(Bad);
                        };
                        let (value, tail) = rest.split_at_checked(usize::from(*len)).ok_or(Bad)?;
                        if *tag == 0x0f {
                            let [id] = value else {
                                return Err(Bad);
                            };
                            if self.instance.replace(*id).is_some() {
                                return Err(Bad);
                            }
                        }
                        params = tail;
                    }
                }
                0xc3 => {
                    let length = u32::from_be_bytes(h.value.try_into().map_err(|_| Bad)?);
                    if self.declared.replace(length).is_some() {
                        return Err(Bad);
                    }
                }
                0x48 | 0x49 if !self.ended => {
                    self.body.extend(h.value);
                    self.ended = h.id == 0x49;
                }
                0xcb | 0x42 | 0x48 | 0x49 => return Err(Bad),
                _ => (),
            }
        }
        if first && !connection {
            return Err(Bad);
        }
        Ok(())
    }
}

async fn receive<S: AsyncRead + AsyncWrite + Unpin>(
    codec: &mut Codec<S>,
    limits: Limits,
    generation: u64,
) -> Result<Option<Event>, Error> {
    let mut report = Report::default();
    let mut budget = limits.response_bytes;
    for round in 0..=limits.continuations {
        let packet = codec.read().await?;
        if packet.code == 0x81 && round == 0 {
            for item in headers(&packet.payload) {
                let h = item?;
                if h.id == 0xcb && h.value != ID {
                    return Err(Bad);
                }
            }
            codec.write(0xa0, &[]).await?;
            return Ok(None);
        }
        if !matches!(packet.code, 2 | 0x82) {
            return Err(Bad);
        }
        budget = budget
            .checked_sub(packet.payload.len())
            .ok_or(Obex::ResponseLimit)?;
        report.append(&packet.payload, round == 0)?;
        if packet.code == 0x82 {
            if !report.typed
                || !report.ended
                || report
                    .declared
                    .is_some_and(|n| n as usize != report.body.len())
            {
                return Err(Bad);
            }
            let event = parse(&report.body, generation, report.instance.ok_or(Bad)?)?;
            codec.write(0xa0, &[]).await?;
            return Ok(Some(event));
        }
        if report.ended {
            return Err(Bad);
        }
        if round == limits.continuations {
            return Err(Obex::ContinuationLimit.into());
        }
        codec.write(0x90, &[]).await?;
    }
    Err(Bad)
}

/// Serve one callback connection. The timeout covers CONNECT and each whole
/// report from its first byte. Quiet connections can remain open.
/// The synchronous callback runs after acknowledgment and must not block.
pub async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    limits: Limits,
    generation: u64,
    notify: impl FnMut(Event),
) -> Result<(), Error> {
    serve_with_ready(stream, limits, generation, || {}, notify).await
}

/// Signal readiness only after validating and acknowledging OBEX CONNECT.
pub async fn serve_with_ready<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    limits: Limits,
    generation: u64,
    ready: impl FnOnce(),
    mut notify: impl FnMut(Event),
) -> Result<(), Error> {
    if limits.receive_packet < 255 || limits.operation_timeout.is_zero() {
        return Err(Obex::InvalidLimits.into());
    }
    // All replies fit the minimum peer receive size.
    let mut stream = BufReader::new(stream);
    let mut codec = Codec::new(&mut stream, limits.receive_packet, 255)?;
    timeout(limits.operation_timeout, async {
        let hello = codec.read().await?;
        let reply = if hello.code == 0x80 {
            connect(&hello.payload, limits.receive_packet)
        } else {
            Err(Bad)
        };
        match reply {
            Ok(data) => codec.write(0xa0, &data).await?,
            Err(e) => {
                codec.write(0xc0, &[]).await?;
                return Err(e);
            }
        }
        Ok::<_, Error>(())
    })
    .await
    .map_err(|_| Obex::Timeout)??;
    ready();
    loop {
        // Peek without consuming the prefix. Buffering survives report boundaries.
        if stream.fill_buf().await.map_err(Obex::from)?.is_empty() {
            return Err(Obex::TruncatedPacket.into());
        }
        let mut codec = Codec::new(&mut stream, limits.receive_packet, 255)?;
        let next = timeout(limits.operation_timeout, async {
            let result = receive(&mut codec, limits, generation).await;
            if let Err(e) = &result {
                let code = match e {
                    Error::Obex(Obex::ContinuationLimit | Obex::ResponseLimit) => 0xcd,
                    _ => 0xc0,
                };
                let _ = codec.write(code, &[]).await;
            }
            result
        })
        .await
        .map_err(|_| Obex::Timeout)??;
        match next {
            Some(event) => notify(event),
            None => return Ok(()),
        }
    }
}
