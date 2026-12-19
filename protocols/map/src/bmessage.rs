// SPDX-License-Identifier: MPL-2.0

//! Direct UTF-8 bMessage subset. Envelope type is not service evidence.
use crate::Error;
use Error::InvalidMessage as Bad;

pub struct Message {
    pub envelope_type: String,
    pub originators: Vec<Card>,
    pub recipients: Vec<Card>,
    pub text: String,
}

#[derive(Default)]
pub struct Card {
    pub name: Option<String>,
    pub phones: Vec<String>,
    pub emails: Vec<String>,
}

fn address_kind(address: &str) -> Result<&'static str, Error> {
    if let Some(number) = address.strip_prefix('+')
        && (8..=15).contains(&number.len())
        && !number.starts_with('0')
        && number.bytes().all(|b| b.is_ascii_digit())
    {
        return Ok("TEL");
    }
    if address.len() <= 254
        && let Some((local, domain)) = address.split_once('@')
        && local.len() <= 64
        && local.split('.').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
        })
        && domain.contains('.')
        && domain.split('.').all(|s| {
            (1..=63).contains(&s.len())
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Ok("EMAIL");
    }
    Err(Error::InvalidAddress)
}

const START: &str = "BEGIN:MSG\r\n";
const END: &str = "\r\nEND:MSG\r\n";

/// Encode one recipient. Normalize line endings before counting UTF-8 bytes.
pub fn encode(address: &str, text: &str) -> Result<Vec<u8>, Error> {
    let kind = address_kind(address)?;
    if text.len() > u16::MAX as usize {
        return Err(Error::TooLarge);
    }
    if text.is_empty()
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return Err(Bad);
    }
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.split('\n').any(|s| {
        s.trim().eq_ignore_ascii_case("END:MSG") || s.trim().eq_ignore_ascii_case("BEGIN:MSG")
    }) {
        return Err(Bad);
    }
    let text = text.replace('\n', "\r\n");
    let length = START.len() + text.len() + END.len();
    let message = [
        "BEGIN:BMSG",
        "VERSION:1.0",
        "STATUS:READ",
        "TYPE:SMS_GSM",
        "FOLDER:telecom/msg/outbox",
        "BEGIN:VCARD",
        "VERSION:2.1",
        "N:;;;;",
        "TEL:",
        "END:VCARD",
        "BEGIN:BENV",
        "BEGIN:VCARD",
        "VERSION:2.1",
        "N:;;;;",
        &format!("{kind}:{address}"),
        "END:VCARD",
        "BEGIN:BBODY",
        "CHARSET:UTF-8",
        &format!("LENGTH:{length}"),
        "BEGIN:MSG",
        &text,
        "END:MSG",
        "END:BBODY",
        "END:BENV",
        "END:BMSG",
        "",
    ]
    .join("\r\n");
    if message.len() > u16::MAX as usize {
        return Err(Error::TooLarge);
    }
    Ok(message.into_bytes())
}

fn line<'a>(input: &mut &'a str) -> Result<&'a str, Error> {
    let (value, rest) = input.split_once("\r\n").ok_or(Bad)?;
    if value.contains(['\r', '\n']) {
        return Err(Bad);
    }
    *input = rest;
    Ok(value)
}

fn cards(input: &mut &str) -> Result<Vec<Card>, Error> {
    let mut cards = Vec::new();
    while let Some(rest) = input.strip_prefix("BEGIN:VCARD\r\n") {
        *input = rest;
        let mut card = Card::default();
        if !matches!(line(input)?, "VERSION:2.1" | "VERSION:3.0") {
            return Err(Bad);
        }
        loop {
            let row = line(input)?;
            if row == "END:VCARD" {
                break;
            }
            let (key, value) = row.split_once(':').ok_or(Bad)?;
            let mut fields = key.split(';');
            let name = fields.next().ok_or(Bad)?;
            if name.starts_with(char::is_whitespace)
                || name.split('.').any(|part| {
                    part.is_empty() || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            {
                return Err(Bad);
            }
            let key = name.rsplit('.').next().ok_or(Bad)?.to_ascii_uppercase();
            if matches!(key.as_str(), "BEGIN" | "END" | "VERSION")
                || fields.any(|p| {
                    p.split('=')
                        .next()
                        .is_some_and(|k| k.eq_ignore_ascii_case("ENCODING"))
                })
            {
                return Err(Bad);
            }
            if value.is_empty() {
                continue;
            }
            match key.as_str() {
                "TEL" => card.phones.push(value.into()),
                "EMAIL" => card.emails.push(value.into()),
                "FN" => card.name = Some(value.into()),
                "N" if card.name.is_none() && !value.trim_matches(';').is_empty() => {
                    card.name = Some(value.into())
                }
                _ => {}
            }
        }
        cards.push(card);
    }
    Ok(cards)
}

pub fn decode(bytes: &[u8]) -> Result<Message, Error> {
    if bytes.contains(&0) {
        return Err(Bad);
    }
    let mut input = std::str::from_utf8(bytes)
        .map_err(|_| Bad)?
        .strip_prefix("BEGIN:BMSG\r\n")
        .ok_or(Bad)?;
    if !matches!(line(&mut input)?, "VERSION:1.0" | "VERSION:1.1")
        || !matches!(line(&mut input)?, "STATUS:READ" | "STATUS:UNREAD")
    {
        return Err(Bad);
    }
    let envelope_type = line(&mut input)?
        .strip_prefix("TYPE:")
        .filter(|s| !s.is_empty())
        .ok_or(Bad)?;
    line(&mut input)?.strip_prefix("FOLDER:").ok_or(Bad)?;
    // Some peers insert additional metadata between FOLDER and the
    // originator. Ignore only flat properties, never structural delimiters.
    let mut extra = 0;
    while !input.starts_with("BEGIN:") {
        let property = line(&mut input)?;
        extra += property.len() + 2;
        if extra > 4096 {
            return Err(Bad);
        }
        let (key, _) = property.split_once(':').ok_or(Bad)?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || matches!(
                key.to_ascii_uppercase().as_str(),
                "BEGIN"
                    | "END"
                    | "VERSION"
                    | "STATUS"
                    | "TYPE"
                    | "FOLDER"
                    | "LENGTH"
                    | "CHARSET"
                    | "ENCODING"
                    | "LANGUAGE"
                    | "TEL"
                    | "EMAIL"
                    | "N"
                    | "FN"
            )
        {
            return Err(Bad);
        }
    }
    let originators = cards(&mut input)?;
    input = input.strip_prefix("BEGIN:BENV\r\n").ok_or(Bad)?;
    let recipients = cards(&mut input)?;
    input = input.strip_prefix("BEGIN:BBODY\r\n").ok_or(Bad)?;
    let mut utf8 = false;
    let length = loop {
        let property = line(&mut input)?;
        if let Some(n) = property.strip_prefix("LENGTH:") {
            if !n.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Bad);
            }
            break n.parse::<usize>().map_err(|_| Bad)?;
        }
        if property.eq_ignore_ascii_case("CHARSET:UTF-8") && !utf8 {
            utf8 = true;
        } else if !property.starts_with("LANGUAGE:") && property != "ENCODING:8BIT" {
            return Err(Bad);
        }
    };
    let (block, tail) = input.split_at_checked(length).ok_or(Bad)?;
    if !utf8 || tail != "END:BBODY\r\nEND:BENV\r\nEND:BMSG\r\n" {
        return Err(Bad);
    }
    let text = block
        .strip_prefix(START)
        .and_then(|s| s.strip_suffix(END))
        .ok_or(Bad)?;
    // The supported subset contains exactly one MSG block.
    if text.lines().any(|line| {
        line.trim().eq_ignore_ascii_case("END:MSG") || line.trim().eq_ignore_ascii_case("BEGIN:MSG")
    }) {
        return Err(Bad);
    }
    Ok(Message {
        envelope_type: envelope_type.into(),
        originators,
        recipients,
        text: text.into(),
    })
}
