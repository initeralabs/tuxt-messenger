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
  setup | unlock | status | connect (resume) | disconnect (pause)
  connect | pause [--revision N]   optionally require the selected revision
  devices                list saved device IDs and selection revision
  pair | save-device     read a device locator from stdin
  select-device --revision N   read a saved device ID from stdin
  contacts [--refresh]   read cached contacts or request a refresh
  conversations | messages [--address] | search
                         read address or search query from stdin
  request-id             generate an ID before an authorized send
  send --stdin           read JSON with client_request_id, recipient and text
                         include revision for multiple devices
  queue --stdin          use send JSON with revision and consent set to true
  draft --revision N     read recipient from stdin
  update-draft --stdin   JSON with recipient, revision, draft_revision, text
                         set text to null to delete
  outbox --revision N [--offset COUNT --sequence SEQ]
                         review pending, queued, submitting and unknown items
  receipt --revision N   inspect a request ID from stdin without sending
  cancel                 read a local message ID from stdin
  watch [--after SEQ [--revision N]]   replay changes, then follow commits
All results except help are JSON. End private stdin input with EOF.
A failed response does not imply that a message was not sent.";

const INPUT_LIMIT: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Direct {
    client_request_id: Uuid,
    recipient: String,
    text: String,
    #[serde(default, deserialize_with = "revision_field")]
    revision: Option<i64>,
    #[serde(default, deserialize_with = "consent_field")]
    consent: Option<bool>,
}

fn consent_field<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    bool::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    recipient: String,
    revision: i64,
    draft_revision: i64,
    #[serde(deserialize_with = "Option::deserialize")]
    text: Option<String>,
}

// Absence requests legacy single-phone behavior. Null must never downgrade.
fn revision_field<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    i64::deserialize(d).map(Some)
}

fn counter(s: &str) -> Result<i64, Error> {
    s.parse().ok().filter(|n| *n >= 0).ok_or(Error::Invalid)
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

fn object<T: serde::de::DeserializeOwned>(reader: impl Read) -> Result<T, Error> {
    // Positional arrays must never substitute for explicit private fields.
    let data = input(reader)?;
    if !data.trim_start().starts_with('{') {
        return Err(Error::Invalid);
    }
    serde_json::from_str(&data).map_err(|_| Error::Invalid)
}

fn method(args: &[&str], reader: impl Read) -> Result<Method, Error> {
    Ok(match args {
        ["setup"] => Method::Setup,
        ["unlock"] => Method::Unlock,
        ["status"] => Method::Status,
        ["devices"] => Method::Devices,
        ["save-device"] => Method::SaveDevice {
            locator: line(reader)?,
        },
        ["select-device", "--revision", n] => {
            let device = Uuid::parse_str(&line(reader)?).map_err(|_| Error::Invalid)?;
            if device.is_nil() {
                return Err(Error::Invalid);
            }
            Method::SelectDevice {
                device_id: device.to_string(),
                revision: counter(n)?,
            }
        }
        #[cfg(debug_assertions)]
        ["validation-permission-setup"] => Method::ResumePermissionSetup {
            revision: 1,
            setup_id: Uuid::now_v7().to_string(),
        },
        ["connect" | "resume"] => Method::Connect,
        ["disconnect" | "pause"] => Method::Disconnect,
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
        ["draft", "--revision", n] => Method::Draft {
            recipient: line(reader)?,
            revision: counter(n)?,
        },
        ["update-draft", "--stdin"] => {
            let Edit {
                recipient,
                revision,
                draft_revision,
                text,
            } = object(reader)?;
            if revision < 0 || draft_revision < 0 || recipient.trim().is_empty() {
                return Err(Error::Invalid);
            }
            Method::UpdateDraft {
                recipient,
                revision,
                draft_revision,
                text,
            }
        }
        [command @ ("send" | "queue"), "--stdin"] => {
            let Direct {
                client_request_id,
                recipient,
                text,
                revision,
                consent,
            } = object(reader)?;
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
            let request_id = client_request_id.to_string();
            match (*command, revision, consent) {
                ("queue", Some(revision), Some(true)) if revision >= 0 => Method::Queue {
                    recipient,
                    text,
                    request_id,
                    revision,
                    consent: true,
                },
                ("send", Some(revision), None) if revision >= 0 => Method::SendScoped {
                    recipient,
                    text,
                    request_id,
                    revision,
                },
                ("send", None, None) => Method::Send {
                    recipient,
                    text,
                    request_id,
                },
                _ => return Err(Error::Invalid),
            }
        }
        ["outbox", "--revision", n] => Method::Outbox {
            revision: counter(n)?,
            offset: 0,
            sequence: None,
        },
        [
            "outbox",
            "--revision",
            n,
            "--offset",
            offset,
            "--sequence",
            seq,
        ] => Method::Outbox {
            revision: counter(n)?,
            offset: counter(offset)?,
            sequence: Some(counter(seq)?),
        },
        ["receipt", "--revision", n] => Method::Receipt {
            request_id: line(reader)?,
            revision: counter(n)?,
        },
        ["cancel"] => Method::Cancel {
            message_id: Uuid::parse_str(&line(reader)?)
                .map_err(|_| Error::Invalid)?
                .to_string(),
        },
        ["watch"] => Method::Watch { after: 0 },
        ["watch", "--after", s] => Method::Watch { after: counter(s)? },
        ["watch", "--after", s, "--revision", n] => Method::WatchScoped {
            after: counter(s)?,
            revision: counter(n)?,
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

fn selection<'a>(args: &'a [&'a str]) -> Result<(&'a [&'a str], Option<i64>), Error> {
    match args {
        [
            "connect" | "resume" | "disconnect" | "pause",
            "--revision",
            n,
        ] => Ok((&args[..1], Some(counter(n)?))),
        _ => Ok((args, None)),
    }
}

fn check_selection(registry: &Value, revision: i64) -> Result<(), Error> {
    let devices = registry["devices"].as_array().ok_or(Error::Invalid)?;
    if registry["revision"].as_i64() != Some(revision)
        || devices.iter().filter(|d| d["selected"] == true).count() != 1
    {
        return Err(Error::Expired);
    }
    Ok(())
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
    let (args, revision) = selection(args)?;
    let request = method(args, io::stdin().lock())?;
    let mut client = Client::connect(default_socket()?).await?;
    if let Some(revision) = revision {
        // Devices and the action share a socket. The daemon rejects a
        // selection change between the two calls on this pinned session.
        check_selection(&client.call(Method::Devices).await?, revision)?;
    }
    let cursor = match request {
        Method::Watch { after } => Some((after, None)),
        Method::WatchScoped { after, revision } => Some((after, Some(revision))),
        _ => None,
    };
    if let Some((mut after, revision)) = cursor {
        loop {
            let event = client
                .call(match revision {
                    Some(revision) => Method::WatchScoped { after, revision },
                    None => Method::Watch { after },
                })
                .await?;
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
    *sending = matches!(
        request,
        Method::Send { .. } | Method::SendScoped { .. } | Method::Queue { .. }
    );
    let listing = matches!(request, Method::Devices);
    let mut response = client.call(request).await?;
    if listing {
        omit_device_names(&mut response);
    }
    output(response)
}

// Keep Bluetooth aliases out of the CLI's machine-readable device inventory.
fn omit_device_names(registry: &mut Value) {
    if let Some(devices) = registry["devices"].as_array_mut() {
        for device in devices.iter_mut().filter_map(Value::as_object_mut) {
            device.remove("name");
        }
    }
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
    fn device_inventory_omits_bluetooth_names() {
        let mut registry = json!({"revision":7,"devices":[
            {"device_id":"one","selected":true,"name":"Test phone"},
            {"device_id":"two","selected":false}
        ]});
        omit_device_names(&mut registry);
        assert!(
            registry
                == json!({"revision":7,"devices":[
                    {"device_id":"one","selected":true},
                    {"device_id":"two","selected":false}
                ]})
        );
    }

    #[test]
    fn scoped_connection_commands_require_the_expected_selection() {
        for verb in ["connect", "resume", "disconnect", "pause"] {
            let args = [verb, "--revision", "7"];
            assert_eq!(selection(&args).unwrap(), (&args[..1], Some(7)));
            assert!(selection(&[verb, "--revision", "-1"]).is_err());
            assert_eq!(selection(&args[..1]).unwrap(), (&args[..1], None));
        }
        let mut registry = json!({"revision":7,"devices":[{"selected":true},{"selected":false}]});
        check_selection(&registry, 7).unwrap();
        assert!(matches!(check_selection(&registry, 6), Err(Error::Expired)));
        registry["devices"][0]["selected"] = json!(false);
        assert!(check_selection(&registry, 7).is_err());
        registry["devices"] = json!([{"selected":true},{"selected":true}]);
        assert!(check_selection(&registry, 7).is_err());
    }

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

    #[test]
    fn queue_requires_revision_and_explicit_consent() {
        let id = Uuid::now_v7();
        let mut data = json!({"recipient":id,"text":id,"client_request_id":id});
        let parse = |command: &str, data: &Value| {
            method(&[command, "--stdin"], data.to_string().as_bytes())
        };
        assert!(parse("queue", &data).is_err());
        data["revision"] = Value::Null;
        assert!(parse("send", &data).is_err());
        data["revision"] = json!(2);
        assert!(matches!(
            parse("send", &data),
            Ok(Method::SendScoped { revision: 2, .. })
        ));
        assert!(parse("queue", &data).is_err());
        data["consent"] = json!(false);
        assert!(parse("queue", &data).is_err());
        data["consent"] = json!(true);
        assert!(parse("send", &data).is_err());
        assert!(matches!(
            parse("queue", &data),
            Ok(Method::Queue {
                revision: 2,
                consent: true,
                ..
            })
        ));
    }

    #[test]
    fn select_requires_valid_revision_and_device() {
        let id = Uuid::now_v7().to_string();
        assert!(matches!(
            method(&["select-device", "--revision", "4"], id.as_bytes()),
            Ok(Method::SelectDevice { revision: 4, .. })
        ));
        assert!(method(&["select-device", "--revision", "-1"], id.as_bytes()).is_err());
        assert!(method(&["select-device"], id.as_bytes()).is_err());
    }
}
