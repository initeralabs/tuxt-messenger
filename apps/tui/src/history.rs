// SPDX-License-Identifier: MPL-2.0
use serde_json::{Value, json};
use tokio::net::UnixStream;
use tuxt_client::{Client, Cursor, Error, Method, read_request, write_response};

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Key {
    Direct(String),
    Isolated(String),
}

impl Key {
    fn from(row: &Value) -> Result<Self, Error> {
        if row["read_only"] == false
            && row["ambiguous"] == false
            && row["suspected_group"] == false
            && let Some(address) = row["address"].as_str()
        {
            return Ok(Self::Direct(address.into()));
        }
        Ok(Self::Isolated(id(row)?.into()))
    }
}

fn id(row: &Value) -> Result<&str, Error> {
    row["message_id"].as_str().ok_or(Error::Invalid)
}

pub struct Message {
    pub id: String,
    pub text: String,
}

pub struct Thread {
    pub label: String,
    pub messages: Vec<Message>,
    pub key: Key,
    pub more: More,
}

pub struct View {
    pub cursor: Cursor,
    pub threads: Vec<Thread>,
    pub state: &'static str,
    pub more: More,
    pub configured: bool,
    pub query: String,
}

#[derive(Default, Clone)]
pub struct Request {
    pub cursor: Option<Cursor>,
    pub query: String,
    pub selected: Option<Key>,
    pub reading: bool,
    pub anchor: Option<String>,
    pub below_anchor: usize,
    pub conversations: usize,
    pub messages: usize,
}

pub(crate) fn clean(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\n' => c,
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '�',
            c if c.is_control() => ' ',
            _ => c,
        })
        .collect()
}

fn unlocked(status: &Value) -> Result<Cursor, Error> {
    if status["locked"] != false {
        return Err(Error::Locked);
    }
    Cursor::try_from(status)
}

fn message(row: &Value) -> Result<Message, Error> {
    let status = if row["held"] == true {
        "held"
    } else {
        row["status"].as_str().ok_or(Error::Invalid)?
    };
    let status = clean(status);
    Ok(Message {
        id: id(row)?.into(),
        text: format!(
            "[{status}] {}",
            clean(row["text"].as_str().unwrap_or("Content omitted"))
        ),
    })
}

// Bound reconstruction after a reconnect, including the search for a displaced anchor.
const MAX_PAGES: usize = 16;

#[derive(Clone, Copy, PartialEq)]
pub enum More {
    End,
    Available,
    Limit,
}

async fn pages(
    client: &mut Client,
    cursor: Cursor,
    address: Option<&str>,
    request: &Request,
) -> Result<(Vec<Value>, More), Error> {
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let direct = address.is_some();
    let limit = if direct {
        request.messages
    } else {
        request.conversations
    };
    let mut needed = limit;
    let mut found = if direct {
        request.anchor.is_none()
    } else {
        request.selected.is_none()
    };
    for page_index in 1..=MAX_PAGES {
        let page = client
            .call(Method::History {
                revision: cursor.revision,
                sequence: Some(cursor.sequence),
                address: address.map(str::to_owned),
                offset: rows.len() as i64,
            })
            .await?;
        let more = page["truncated"] == true;
        for row in page["rows"].as_array().ok_or(Error::Invalid)? {
            let message_id = id(row)?;
            if !seen.insert(message_id.to_owned()) {
                return Err(Error::Invalid);
            }
            if direct {
                if request.anchor.as_deref() == Some(message_id) {
                    found = true;
                    // Keep enough trailing rows to avoid clamping a displaced
                    // anchor up the viewport at the new page boundary.
                    needed = needed.max(rows.len() + 1 + request.below_anchor);
                }
            } else {
                found |= request.selected.as_ref() == Some(&Key::from(row)?);
            }
            rows.push(row.clone());
        }
        if !more || (found && rows.len() >= needed) || page_index == MAX_PAGES {
            return Ok((
                rows,
                if !more {
                    More::End
                } else if page_index == MAX_PAGES {
                    More::Limit
                } else {
                    More::Available
                },
            ));
        }
    }
    unreachable!()
}

pub async fn load(client: &mut Client, request: &Request) -> Result<View, Error> {
    let status = client.call(Method::Status).await?;
    let cursor = unlocked(&status)?;
    if !status["configured"].as_bool().ok_or(Error::Invalid)? {
        return Ok(View {
            cursor,
            threads: vec![],
            state: "No phone selected. Select one in Classic.",
            more: More::End,
            configured: false,
            query: String::new(),
        });
    }
    let blank = Request::default();
    let request = if request
        .cursor
        .is_some_and(|old| old.revision == cursor.revision && old.sequence <= cursor.sequence)
    {
        request
    } else {
        &blank
    };
    let (rows, more) = if request.query.is_empty() {
        pages(client, cursor, None, request).await?
    } else {
        let mut result = client
            .call(Method::Search {
                query: request.query.clone(),
            })
            .await?;
        if Cursor::try_from(&result)? != cursor {
            return Err(Error::Expired);
        }
        let more = if result["truncated"].as_bool().ok_or(Error::Invalid)? {
            More::Limit
        } else {
            More::End
        };
        let rows = result["rows"].as_array_mut().ok_or(Error::Invalid)?;
        (std::mem::take(rows), more)
    };
    let mut threads = Vec::new();
    let mut keys = std::collections::HashSet::new();
    for row in &rows {
        let key = Key::from(row)?;
        if !keys.insert(key.clone()) {
            if !request.query.is_empty() {
                continue;
            }
            return Err(Error::Invalid);
        }
        let label = match &key {
            Key::Direct(a) => clean(a).replace('\n', " "),
            Key::Isolated(_) if row["suspected_group"] == true => "Group · read-only".into(),
            Key::Isolated(_) => "Unclear · read-only".into(),
        };
        let (messages, older) = if let Key::Direct(address) = &key
            && request.reading
            && request.selected.as_ref() == Some(&key)
        {
            let mut target = request.clone();
            if !request.query.is_empty() && target.anchor.is_none() {
                target.anchor = Some(id(row)?.into());
            }
            let (history, older) = pages(client, cursor, Some(address), &target).await?;
            if request.query.is_empty()
                && history
                    .first()
                    .is_none_or(|first| first["message_id"] != row["message_id"])
            {
                return Err(Error::Expired);
            }
            if history.is_empty() {
                return Err(Error::Expired);
            }
            (
                history.iter().map(message).collect::<Result<_, _>>()?,
                older,
            )
        } else {
            (vec![message(row)?], More::End)
        };
        threads.push(Thread {
            key,
            label,
            messages,
            more: older,
        });
    }
    let end = client.call(Method::Status).await?;
    if unlocked(&end)? != cursor || end["configured"] != true {
        return Err(Error::Expired);
    }
    let state = if end["paused"] == true {
        "Paused · cached"
    } else if end["map"] != true {
        "Offline · cached"
    } else if end["gap"] == true {
        "History gap"
    } else {
        "Connected"
    };
    Ok(View {
        cursor,
        threads,
        state,
        more,
        configured: true,
        query: request.query.clone(),
    })
}

// Exercise the same negotiation, framing and validation without a filesystem socket.
pub async fn demo() -> Result<Client, Error> {
    let (local, mut peer) = UnixStream::pair().map_err(|_| Error::Io)?;
    tokio::spawn(async move {
        while let Ok(request) = read_request(&mut peer).await {
            let reply = match request.method {
                Method::Hello { version: 2 } => json!({"version":2}),
                Method::Status => {
                    json!({"revision":1,"sequence":4,"locked":false,"configured":true,"map":false})
                }
                Method::Search { query } => {
                    let mut page = sample(None);
                    page["rows"].as_array_mut().unwrap().retain(|row| {
                        ["text", "address"].iter().any(|k| {
                            row[*k]
                                .as_str()
                                .unwrap_or_default()
                                .to_lowercase()
                                .contains(&query.to_lowercase())
                        })
                    });
                    page
                }
                Method::History {
                    revision: 1,
                    sequence: Some(4),
                    address,
                    offset,
                } => {
                    let mut page = sample(address.as_deref());
                    if address.as_deref() == Some("first@example.invalid") {
                        match offset {
                            0 => page["truncated"] = json!(true),
                            2 => {
                                let mut older = page["rows"][1].clone();
                                older["message_id"] = json!("00000000-0000-4000-8000-000000000005");
                                older["text"] = json!("Oldest synthetic entry");
                                page["rows"] = json!([older]);
                            }
                            _ => break,
                        }
                    }
                    page
                }
                Method::WatchScoped {
                    revision: 1,
                    after: 4,
                } => {
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                    Value::Null
                }
                method => {
                    if write_response(&mut peer, request.id, crate::demo::reply(method))
                        .await
                        .is_err()
                    {
                        break;
                    }
                    continue;
                }
            };
            if write_response(&mut peer, request.id, Ok(reply))
                .await
                .is_err()
            {
                break;
            }
        }
    });
    Client::from_stream(local).await
}

fn sample(address: Option<&str>) -> Value {
    let rows: Vec<_> = (1..=4)
        .filter(|i| match address {
            None => *i <= 3,
            Some("first@example.invalid") => matches!(*i, 1 | 4),
            Some("second@example.invalid") => *i == 3,
            _ => false,
        })
        .map(|i| {
            json!({
                "message_id":format!("00000000-0000-4000-8000-{i:012}"),
                "address":if i==3 {"second@example.invalid"} else {"first@example.invalid"},
                "text":if i==4 {"Earlier synthetic entry 4".to_owned()} else {format!("Synthetic entry {i}")},"ambiguous":i==2,"suspected_group":i==2,
                "read_only":i==2,"held":false,"status":if i==2 {"ambiguous"} else {"received"}
            })
        })
        .collect();
    json!({"revision":1,"sequence":4,"truncated":false,"rows":rows})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejects_stale_or_locked_history() {
        let status = json!({"revision":1,"sequence":4,"configured":true,"locked":false});
        for (end, error) in [
            (json!({"locked":true}), Error::Locked),
            (
                json!({"revision":2,"sequence":4,"configured":true,"locked":false}),
                Error::Expired,
            ),
            (
                json!({"revision":1,"sequence":5,"configured":true,"locked":false}),
                Error::Expired,
            ),
        ] {
            let (local, mut peer) = UnixStream::pair().unwrap();
            let replies = [json!({"version":2}), status.clone(), sample(None), end];
            let server = tokio::spawn(async move {
                for response in replies {
                    let request = read_request(&mut peer).await.unwrap();
                    write_response(&mut peer, request.id, Ok(response))
                        .await
                        .unwrap();
                }
            });
            let mut client = Client::from_stream(local).await.unwrap();
            assert_eq!(
                load(&mut client, &Request::default()).await.err(),
                Some(error)
            );
            server.await.unwrap();
        }
    }

    #[test]
    fn filters_terminal_controls() {
        assert!(
            clean("\x1b]52;\x07\r\u{9b}\u{202e}")
                .chars()
                .all(|c| !c.is_control() && c != '\u{202e}')
        );
    }
}
