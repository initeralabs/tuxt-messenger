// SPDX-License-Identifier: MPL-2.0

//! M0 only. Discard each page and expose only fixed diagnostic results.
use crate::obex::Session;
use anyhow::{Result, bail, ensure};
use tokio::io::{AsyncRead, AsyncWrite};

const BOOK: &str = "telecom/pb.vcf";
const PAGE: u16 = 64;

fn parse_size(mut bytes: &[u8]) -> Result<u16> {
    while bytes.len() >= 2 {
        let n = usize::from(bytes[1]);
        ensure!(bytes.len() >= 2 + n, "truncated PBAP parameter");
        if bytes[0] == 8 {
            ensure!(n == 2, "invalid PhonebookSize length");
            return Ok(u16::from_be_bytes([bytes[2], bytes[3]]));
        }
        bytes = &bytes[n + 2..];
    }
    bail!("phonebook size absent")
}

async fn size<T: AsyncRead + AsyncWrite + Unpin>(s: &mut Session<T>) -> Result<u16> {
    let (_, params) = s.get("x-bt/phonebook", Some(BOOK), &[4, 2, 0, 0]).await?;
    parse_size(&params)
}

fn page_params(offset: u16, limit: u16) -> Vec<u8> {
    // PBAP MaxListCount, ListStartOffset, PropertySelector (VERSION, FN, N, TEL), vCard 3.0.
    let mut p = vec![4, 2];
    p.extend(limit.to_be_bytes());
    p.extend([5, 2]);
    p.extend(offset.to_be_bytes());
    p.extend([6, 8, 0, 0, 0, 0, 0, 0, 0, 0x87, 7, 1, 1]);
    p
}

#[derive(Default)]
struct Card {
    fixture: bool,
    original: bool,
    updated: bool,
    named: bool,
    numbered: bool,
}

impl Card {
    fn apply(&mut self, line: &str) {
        let Some((key, value)) = line.split_once(':') else {
            return;
        };
        let key = key
            .split(';')
            .next()
            .unwrap_or("")
            .rsplit('.')
            .next()
            .unwrap_or("");
        if key.eq_ignore_ascii_case("N") {
            let mut parts = value.split(';');
            let family = parts.next().unwrap_or("");
            let given = parts.next().unwrap_or("");
            self.named |= !family.is_empty() || !given.is_empty();
            self.fixture |= family == "Probe" && given == "Tuxt";
        } else if key.eq_ignore_ascii_case("FN") {
            self.named |= !value.trim().is_empty();
            self.fixture |= value == "Tuxt Probe";
        } else if key.eq_ignore_ascii_case("TEL") {
            let digits: String = value.chars().filter(char::is_ascii_digit).collect();
            self.numbered |= !digits.is_empty();
            self.original |= matches!(digits.as_str(), "12025550147" | "2025550147");
            self.updated |= matches!(digits.as_str(), "12025550148" | "2025550148");
        }
    }
}

#[derive(Default)]
struct Summary {
    usable: bool,
    fixture: Option<Card>,
}

impl Summary {
    fn ingest(&mut self, body: &[u8]) -> Result<u16> {
        let text = std::str::from_utf8(body).map_err(|_| anyhow::anyhow!("invalid vCard UTF-8"))?;
        let mut current: Option<Card> = None;
        let mut n = 0u16;
        let mut lines = text.lines().peekable();
        while let Some(first) = lines.next() {
            let mut line = first.to_owned();
            while lines.peek().is_some_and(|s| s.starts_with([' ', '\t'])) {
                if let Some(next) = lines.next() {
                    line.push_str(&next[1..]);
                }
            }
            if line.eq_ignore_ascii_case("BEGIN:VCARD") {
                ensure!(current.is_none(), "nested vCard");
                current = Some(Card::default());
            } else if line.eq_ignore_ascii_case("END:VCARD") {
                let Some(card) = current.take() else {
                    bail!("unexpected vCard terminator")
                };
                self.usable |= card.named && card.numbered;
                if card.fixture {
                    ensure!(
                        self.fixture.is_none(),
                        "multiple test contacts, cannot disambiguate"
                    );
                    self.fixture = Some(card);
                }
                n = n
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("page overflow"))?;
            } else if let Some(card) = &mut current {
                card.apply(&line)
            } else {
                ensure!(line.trim().is_empty(), "unexpected data outside vCard");
            }
        }
        ensure!(current.is_none(), "incomplete vCard");
        Ok(n)
    }
    fn result(&self) -> &'static str {
        match &self.fixture {
            None => "Test contact absent",
            Some(c) if c.original && !c.updated => "Test contact matches original number",
            Some(c) if c.updated && !c.original => "Test contact matches updated number",
            Some(_) => "Test contact present, expected a single matching test number",
        }
    }
}

pub async fn probe<T: AsyncRead + AsyncWrite + Unpin>(
    s: &mut Session<T>,
    sync: bool,
) -> Result<()> {
    let total = size(s).await?;
    println!("Phonebook size returned (count withheld)");
    if !sync {
        return Ok(());
    }
    ensure!(
        total > 0,
        "empty shared phonebook, check Sync Contacts and shared lists"
    );
    let mut summary = Summary::default();
    let mut offset = 0;
    while offset < total {
        let limit = (total - offset).min(PAGE);
        let (page, _) = s
            .get("x-bt/phonebook", Some(BOOK), &page_params(offset, limit))
            .await?;
        let n = summary.ingest(&page)?;
        ensure!(n > 0 && n <= limit, "incomplete or oversized PBAP page");
        offset += n;
    }
    ensure!(
        size(s).await? == total,
        "phonebook size changed mid-scan, repeat when stable"
    );
    ensure!(
        summary.usable,
        "no usable name and phone pair in shared phonebook"
    );
    println!("Paged phonebook read complete. Name and phone parsing verified.");
    println!("{}", summary.result());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata() {
        assert_eq!(parse_size(&[9, 1, 0, 8, 2, 1, 2]).unwrap(), 258);
        assert!(parse_size(&[8, 2, 0]).is_err());
        assert!(parse_size(&[8, 1, 0]).is_err());
        assert_eq!(&page_params(256, 64)[..8], &[4, 2, 0, 64, 5, 2, 1, 0]);
    }
    #[test]
    fn grouped_and_folded() {
        let mut s = Summary::default();
        assert_eq!(s.ingest(b"BEGIN:VCARD\r\nN:Probe;Tuxt;;;\r\nitem1.TEL;TYPE=CELL:+1 (202) 555-\r\n 0147\r\nEND:VCARD\r\n").unwrap(),1);
        assert!(s.usable);
        assert_eq!(s.result(), "Test contact matches original number");
    }
    #[test]
    fn separate_entries() {
        let mut s = Summary::default();
        assert_eq!(s.ingest(b"BEGIN:VCARD\nFN:Other\nTEL:2025550147\nEND:VCARD\nBEGIN:VCARD\nFN:Tuxt Probe\nTEL:2025550148\nEND:VCARD\n").unwrap(),2);
        assert_eq!(s.result(), "Test contact matches updated number");
        assert!(s.ingest(b"BEGIN:VCARD\nFN:Tuxt Probe\nEND:VCARD").is_err());
    }
    #[test]
    fn malformed_content_is_not_echoed() {
        let mut s = Summary::default();
        let err = s.ingest(b"BEGIN:VCARD\nFN:Private").unwrap_err();
        assert!(!err.to_string().contains("Private"));
        assert!(s.ingest(b"END:VCARD").is_err());
    }

    #[tokio::test]
    async fn paginates_and_rechecks_size() -> Result<()> {
        use crate::obex::{PBAP, field, fields, read, write};
        let (client, mut peer) = tokio::io::duplex(8192);
        let server = async {
            let (op, hello) = read(&mut peer).await?;
            assert_eq!(op, 0x80);
            assert_eq!(fields(&hello[4..])?[0].1, PBAP.to_be_bytes());
            write(&mut peer, 0xa0, &[16, 0, 32, 0, 0xcb, 0, 0, 0, 7]).await?;
            for page in [None, Some((0, 64)), Some((64, 1)), None] {
                let (op, packet) = read(&mut peer).await?;
                assert_eq!(op, 0x83);
                let headers = fields(&packet)?;
                assert!(headers.contains(&(0x42, b"x-bt/phonebook\0".as_slice())));
                let mut response = Vec::new();
                if let Some((offset, limit)) = page {
                    let params = page_params(offset, limit);
                    assert!(headers.contains(&(0x4c, params.as_slice())));
                    let cards = "BEGIN:VCARD\r\nFN:Example\r\nTEL:2025550100\r\nEND:VCARD\r\n"
                        .repeat(limit.into());
                    field(&mut response, 0x49, cards.as_bytes())?;
                } else {
                    assert!(headers.contains(&(0x4c, [4, 2, 0, 0].as_slice())));
                    field(&mut response, 0x4c, &[8, 2, 0, 65])?;
                }
                write(&mut peer, 0xa0, &response).await?;
            }
            Ok::<(), anyhow::Error>(())
        };
        let phone = async {
            let mut s = Session::open(client, PBAP).await?;
            probe(&mut s, true).await
        };
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            tokio::try_join!(server, phone)
        })
        .await??;
        Ok(())
    }
}
