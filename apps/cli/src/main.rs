// SPDX-License-Identifier: MPL-2.0

#![forbid(unsafe_code)]

use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env,
    io::{self, Read, Write},
};
use tuxt_client::{Client, Error, Method, default_socket};
use uuid::Uuid;

const HELP: &str = "Usage: tuxt COMMAND [--json]
  setup | unlock | status | connect | disconnect
  pair                   read a device locator from stdin
  contacts [--refresh]   read cached contacts or request a refresh
  conversations | messages [--address] | search
                         read address or search query from stdin
  request-id             generate an ID before an authorized send
  send --stdin           read JSON with client_request_id, recipient and text
  cancel                 read a local message ID from stdin
  watch [--after SEQ]    replay changes, then follow commits
All results except help are JSON. End private stdin input with EOF.
A failed response does not imply that a message was not sent.";

const INPUT_LIMIT: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Direct {
    client_request_id: Uuid,
    recipient: String,
    text: String,
}

fn input(reader: impl Read) -> Result<String, Error> {
    let mut s = String::new();
    reader
        .take(INPUT_LIMIT as u64 + 1)
        .read_to_string(&mut s)
        .map_err(|_| Error::Invalid)?;
    if s.len() > INPUT_LIMIT {
        return Err(Error::TooLarge);
    }
    Ok(s)
}

fn line(reader: impl Read) -> Result<String, Error> {
    let mut s = input(reader)?;
    if s.ends_with('\n') {
        s.pop();
        if s.ends_with('\r') {
            s.pop();
        }
    }
    if s.is_empty() || s.trim() != s || s.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    Ok(s)
}

fn method(args: &[&str], reader: impl Read) -> Result<Method, Error> {
    Ok(match args {
        ["setup"] => Method::Setup,
        ["unlock"] => Method::Unlock,
        ["status"] => Method::Status,
        ["connect"] => Method::Connect,
        ["disconnect"] => Method::Disconnect,
        ["pair"] => Method::Pair {
            locator: line(reader)?,
        },
        ["contacts"] => Method::Contacts { refresh: false },
        ["contacts", "--refresh"] => Method::Contacts { refresh: true },
        ["conversations"] => Method::Conversations,
        ["messages"] => Method::Messages { address: None },
        ["messages", "--address"] => Method::Messages {
            address: Some(line(reader)?),
        },
        ["search"] => {
            let query = line(reader)?;
            if query.len() > 4096 {
                return Err(Error::TooLarge);
            }
            Method::Search { query }
        }
        ["send", "--stdin"] => {
            // serde also accepts positional arrays for structs. Private input
            // must name the destination and body explicitly.
            let data = input(reader)?;
            if !data.trim_start().starts_with('{') {
                return Err(Error::Invalid);
            }
            let Direct {
                client_request_id,
                recipient,
                text,
            } = serde_json::from_str(&data).map_err(|_| Error::Invalid)?;
            if client_request_id.is_nil()
                || recipient.is_empty()
                || recipient.trim() != recipient
                || recipient.chars().any(char::is_control)
                || text.trim().is_empty()
            {
                return Err(Error::Invalid);
            }
            if recipient.len() > 254 || text.len() >= 32 * 1024 {
                return Err(Error::TooLarge);
            }
            Method::Send {
                recipient,
                text,
                request_id: client_request_id.to_string(),
            }
        }
        ["cancel"] => Method::Cancel {
            message_id: Uuid::parse_str(&line(reader)?)
                .map_err(|_| Error::Invalid)?
                .to_string(),
        },
        ["watch"] => Method::Watch { after: 0 },
        ["watch", "--after", s] => Method::Watch {
            after: s.parse().ok().filter(|n| *n >= 0).ok_or(Error::Invalid)?,
        },
        _ => return Err(Error::Invalid),
    })
}

fn output(value: Value) -> Result<(), Error> {
    let mut out = io::stdout().lock();
    writeln!(out, "{value}")
        .and_then(|_| out.flush())
        .map_err(|_| Error::Io)
}

async fn run(sending: &mut bool) -> Result<(), Error> {
    let argv = env::args_os().skip(1).collect::<Vec<_>>();
    let args = argv
        .iter()
        .map(|a| a.to_str().ok_or(Error::Invalid))
        .collect::<Result<Vec<_>, _>>()?;
    let args = args.strip_suffix(&["--json"]).unwrap_or(&args);
    match args {
        [] | ["--help"] | ["-h"] => return writeln!(io::stdout(), "{HELP}").map_err(|_| Error::Io),
        ["request-id"] => return output(json!({"client_request_id":Uuid::now_v7().to_string()})),
        _ => (),
    }
    let request = method(args, io::stdin().lock())?;
    let mut client = Client::connect(default_socket()?).await?;
    if let Method::Watch { mut after } = request {
        loop {
            let event = client.call(Method::Watch { after }).await?;
            if event.is_null() {
                continue;
            }
            after = event["sequence"]
                .as_i64()
                .filter(|&n| n > after)
                .ok_or(Error::Invalid)?;
            output(event)?;
        }
    }
    *sending = matches!(request, Method::Send { .. });
    output(client.call(request).await?)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let mut sending = false;
    if let Err(error) = run(&mut sending).await {
        // A denied reply or failed outcome commit can follow an external write.
        let failure = if sending
            && matches!(
                error,
                Error::Uncertain
                    | Error::Unavailable
                    | Error::Internal
                    | Error::Forbidden
                    | Error::Io
            ) {
            json!({"error":error, "status":"unknown", "retry":false})
        } else {
            json!({"error":error})
        };
        eprintln!("{failure}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_input_preserves_request_id_and_body() {
        let id = Uuid::now_v7();
        let marker = Uuid::now_v7().to_string();
        let data = json!({"recipient":marker,"text":marker,"client_request_id":id}).to_string();
        let Method::Send {
            request_id,
            text,
            recipient,
        } = method(&["send", "--stdin"], data.as_bytes()).unwrap()
        else {
            panic!()
        };
        assert!(request_id == id.to_string() && text == marker && recipient == marker);
    }

    #[test]
    fn positional_send_and_oversized_search_are_rejected_locally() {
        let marker = Uuid::now_v7().to_string();
        let positional = json!([marker, marker, marker]).to_string();
        assert!(matches!(
            method(&["send", "--stdin"], positional.as_bytes()),
            Err(Error::Invalid)
        ));
        assert!(method(&["search"], "x".repeat(4096).as_bytes()).is_ok());
        assert!(matches!(
            method(&["search"], "x".repeat(4097).as_bytes()),
            Err(Error::TooLarge)
        ));
    }

    #[test]
    fn reject_extra_arguments_and_bad_input() {
        for args in [
            &["search", "query"][..],
            &["watch", "--after", "-1"],
            &["send", "--stdin"],
            &["cancel"],
        ] {
            assert!(method(args, io::empty()).is_err());
        }
        let marker = Uuid::now_v7().to_string();
        assert!(method(&["pair"], format!("{marker}\n{marker}").as_bytes()).is_err());
        assert!(matches!(
            method(&["search"], io::repeat(b'x')),
            Err(Error::TooLarge)
        ));
    }
}
