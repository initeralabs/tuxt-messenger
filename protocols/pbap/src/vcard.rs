// SPDX-License-Identifier: MPL-2.0

use crate::Error::{self, InvalidCard as Bad};

/// Display-only data. Keep telephone values as supplied, without guessing a region.
#[derive(Default)]
pub struct Card {
    pub formatted_name: Option<String>,
    pub family: Option<String>,
    pub given: Option<String>,
    pub phones: Vec<String>,
    pub emails: Vec<String>,
}

impl Card {
    pub fn usable(&self) -> bool {
        [&self.formatted_name, &self.family, &self.given]
            .into_iter()
            .flatten()
            .any(|s| !s.trim().is_empty())
            && (!self.emails.is_empty()
                || self
                    .phones
                    .iter()
                    .any(|s| s.bytes().any(|b| b.is_ascii_digit())))
    }
}

fn components(value: &str, structured: bool) -> Result<Vec<String>, Error> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => text.push(match chars.next().ok_or(Bad)? {
                'n' | 'N' => '\n',
                c @ (';' | ',' | '\\') => c,
                _ => return Err(Bad),
            }),
            ';' if structured => {
                if parts.len() >= 4 {
                    return Err(Bad);
                }
                parts.push(std::mem::take(&mut text));
            }
            _ => text.push(c),
        }
    }
    parts.push(text);
    Ok(parts)
}

pub(super) fn page(data: &[u8], limit: u16, include_email: bool) -> Result<Vec<Card>, Error> {
    let text = std::str::from_utf8(data).map_err(|_| Bad)?;
    let mut lines = text.lines().peekable();
    let mut cards = Vec::new();
    let mut current = None;
    let mut version = false;
    let mut named = false;
    while let Some(first) = lines.next() {
        if first.starts_with([' ', '\t']) {
            return Err(Bad);
        }
        let mut line = first.to_owned();
        while let Some(next) = lines.next_if(|s| s.starts_with([' ', '\t'])) {
            line.push_str(&next[1..]);
        }
        if line.chars().any(char::is_control) {
            return Err(Bad);
        }
        if line.eq_ignore_ascii_case("BEGIN:VCARD") {
            if current.is_some() {
                return Err(Bad);
            }
            if cards.len() >= usize::from(limit) {
                return Err(Error::InvalidPage);
            }
            current = Some(Card::default());
            version = false;
            named = false;
        } else if line.eq_ignore_ascii_case("END:VCARD") {
            if !version {
                return Err(Bad);
            }
            cards.push(current.take().ok_or(Bad)?);
        } else if !line.is_empty() {
            let card = current.as_mut().ok_or(Bad)?;
            let (head, value) = line.split_once(':').ok_or(Bad)?;
            let mut fields = head.split(';');
            let name = fields
                .next()
                .ok_or(Bad)?
                .rsplit('.')
                .next()
                .ok_or(Bad)?
                .to_ascii_uppercase();
            if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
                return Err(Bad);
            }
            if fields.any(|p| {
                p.split('=')
                    .next()
                    .is_some_and(|k| k.eq_ignore_ascii_case("ENCODING"))
            }) {
                return Err(Bad);
            }
            match name.as_str() {
                "VERSION" if value == "3.0" && !version => version = true,
                "BEGIN" | "END" | "VERSION" => return Err(Bad),
                "FN" if card.formatted_name.is_none() => {
                    card.formatted_name = components(value, false)?.pop()
                }
                "N" if !named => {
                    named = true;
                    let mut parts = components(value, true)?.into_iter();
                    card.family = parts.next();
                    card.given = parts.next();
                }
                "FN" | "N" => return Err(Bad),
                "TEL" if !value.is_empty() && !value.contains('@') => {
                    card.phones.push(value.into())
                }
                "EMAIL" if include_email && !value.trim().is_empty() => {
                    card.emails.push(value.trim().into())
                }
                _ => (),
            }
        }
    }
    if current.is_some() {
        return Err(Bad);
    }
    if cards.is_empty() {
        return Err(Error::InvalidPage);
    }
    Ok(cards)
}
