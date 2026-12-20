// SPDX-License-Identifier: MPL-2.0

//! Tuxt's local, one-request-at-a-time JSON-RPC client and framing.
#![forbid(unsafe_code)]

use std::{
    env, io,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    time::Duration,
};

use rustix::process::geteuid;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::UnixStream,
    time::timeout,
};

pub const VERSION: u32 = 2;
pub const MAX_FRAME: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(i32)]
pub enum Error {
    Io = -32000,
    Invalid = -32600,
    TooLarge = -32001,
    Version = -32002,
    Forbidden = -32003,
    Locked = -32004,
    Unavailable = -32005,
    Offline = -32006,
    Conflict = -32007,
    Expired = -32008,
    NotFound = -32009,
    Internal = -32603,
    Busy = -32010,
    /// An admitted send may have reached the phone. Do not retry.
    Uncertain = -32011,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
pub enum Method {
    #[serde(rename = "system.hello")]
    Hello { version: u32 },
    #[serde(rename = "system.setup")]
    Setup,
    #[serde(rename = "system.unlock")]
    Unlock,
    #[serde(rename = "system.status")]
    Status,
    /// Renew one session's foreground claim and consume a scoped desktop activation.
    #[serde(rename = "desktop.sync")]
    Desktop {
        revision: i64,
        focus: Option<String>,
        mode: Option<String>,
    },
    #[serde(rename = "devices.list")]
    Devices,
    #[serde(rename = "devices.discover")]
    Discover { scan: bool },
    #[serde(rename = "devices.scan_next")]
    ScanNext { revision: i64 },
    #[serde(rename = "devices.cancel_pair")]
    CancelPair { revision: i64 },
    #[serde(rename = "devices.save")]
    SaveDevice { locator: String },
    #[serde(rename = "devices.select")]
    SelectDevice { device_id: String, revision: i64 },
    #[serde(rename = "devices.pair_interactive")]
    PairInteractive { locator: String, revision: i64 },
    #[serde(rename = "devices.pair_new")]
    PairNew {
        locator: String,
        revision: i64,
        setup_id: String,
    },
    #[serde(rename = "devices.confirm_pair")]
    ConfirmPair {
        revision: i64,
        challenge: String,
        approve: bool,
    },
    #[serde(rename = "devices.pair")]
    Pair { locator: String },
    #[serde(rename = "devices.resume_permission_setup")]
    ResumePermissionSetup { revision: i64, setup_id: String },
    #[serde(rename = "devices.release_setup")]
    ReleaseSetup { revision: i64, setup_id: String },
    #[serde(rename = "devices.connect")]
    Connect,
    #[serde(rename = "devices.disconnect")]
    Disconnect,
    #[serde(rename = "contacts.list")]
    Contacts { refresh: bool },
    #[serde(rename = "contacts.refresh_with_email")]
    RefreshContactsWithEmail { revision: i64 },
    #[serde(rename = "conversations.list")]
    Conversations,
    #[serde(rename = "messages.history")]
    History {
        revision: i64,
        address: Option<String>,
        offset: i64,
        sequence: Option<i64>,
    },
    #[serde(rename = "drafts.list")]
    Drafts { revision: i64 },
    #[serde(rename = "messages.list")]
    Messages { address: Option<String> },
    #[serde(rename = "messages.search")]
    Search { query: String },
    #[serde(rename = "messages.send")]
    Send {
        recipient: String,
        text: String,
        #[serde(rename = "client_request_id")]
        request_id: String,
    },
    #[serde(rename = "messages.send_scoped")]
    SendScoped {
        recipient: String,
        text: String,
        #[serde(rename = "client_request_id")]
        request_id: String,
        revision: i64,
    },
    #[serde(rename = "messages.outbox")]
    Outbox {
        revision: i64,
        offset: i64,
        sequence: Option<i64>,
    },
    /// Inspect a local outcome without admitting or dispatching a request.
    #[serde(rename = "messages.receipt")]
    Receipt {
        #[serde(rename = "client_request_id")]
        request_id: String,
        revision: i64,
    },
    #[serde(rename = "messages.queue")]
    Queue {
        recipient: String,
        text: String,
        #[serde(rename = "client_request_id")]
        request_id: String,
        revision: i64,
        consent: bool,
    },
    #[serde(rename = "drafts.get")]
    Draft { recipient: String, revision: i64 },
    #[serde(rename = "drafts.update")]
    UpdateDraft {
        recipient: String,
        revision: i64,
        draft_revision: i64,
        // Require an explicit null for deletion.
        #[serde(deserialize_with = "Option::deserialize")]
        text: Option<String>,
    },
    #[serde(rename = "messages.cancel")]
    Cancel { message_id: String },
    #[serde(rename = "events.next")]
    Watch { after: i64 },
    #[serde(rename = "events.next_scoped")]
    WatchScoped { after: i64, revision: i64 },
}

/// Resume from a scoped snapshot, never from the sequence alone.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub revision: i64,
    pub sequence: i64,
}

impl TryFrom<&Value> for Cursor {
    type Error = Error;

    fn try_from(value: &Value) -> Result<Self, Error> {
        let field = |name: &str| {
            value[name]
                .as_i64()
                .filter(|n| *n >= 0)
                .ok_or(Error::Invalid)
        };
        Ok(Self {
            revision: field("revision")?,
            sequence: field("sequence")?,
        })
    }
}

impl Cursor {
    pub fn watch(self) -> Method {
        Method::WatchScoped {
            after: self.sequence,
            revision: self.revision,
        }
    }
}

pub struct Request {
    pub id: u64,
    pub method: Method,
}

#[derive(Serialize, Deserialize)]
#[serde(try_from = "String")]
enum Rpc {
    #[serde(rename = "2.0")]
    V2,
}

impl TryFrom<String> for Rpc {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value == "2.0" {
            Ok(Self::V2)
        } else {
            Err("invalid JSON-RPC version")
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    jsonrpc: Rpc,
    id: u64,
    #[serde(flatten)]
    method: Method,
}

#[derive(Serialize, Deserialize)]
struct Fault {
    code: i32,
    #[serde(deserialize_with = "fault_message")]
    message: Error,
    // As for receipts, require a JSON object and reject additional fields.
    #[serde(flatten, skip_serializing)]
    extra: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
}

// Serde also accepts a single-key object for an enum unit variant.
// A malformed fault must never turn an uncertain send into a definite denial.
fn fault_message<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Error, D::Error> {
    let name = String::deserialize(d)?;
    Error::deserialize(serde::de::value::StringDeserializer::new(name))
}

#[derive(Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Response<T = Value> {
    Success { jsonrpc: Rpc, id: u64, result: T },
    Failure { jsonrpc: Rpc, id: u64, error: Fault },
}

// Deserialize before converting to Value so duplicate fields cannot mask a
// contradictory outcome. An invalid receipt is indistinguishable from a lost one.
#[derive(Serialize, Deserialize)]
struct Receipt {
    message_id: String,
    status: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    revision: Option<i64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    held: Option<bool>,
    // Require a map, excluding serde's positional struct representation.
    #[serde(flatten, skip_serializing)]
    extra: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
}

// Explicit null must never be treated as an omitted receipt field.
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn valid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|id| !id.is_nil())
}

#[derive(Clone, Copy)]
enum ReceiptKind {
    Immediate,
    Delayed,
    Lookup(i64),
    Cancel(Option<uuid::Uuid>),
}

async fn read_receipt(
    stream: &mut (impl AsyncRead + Unpin),
    kind: ReceiptKind,
) -> Result<Response, Error> {
    let revision = match kind {
        ReceiptKind::Lookup(revision) => Some(revision),
        _ => None,
    };
    match read::<Response<Receipt>>(stream).await? {
        Response::Success {
            jsonrpc,
            id,
            result,
        } if result.extra.is_empty()
            && result.revision == revision
            && result.held.is_some() == revision.is_some()
            && (result.held != Some(true) || result.status == "queued")
            && valid_id(&result.message_id)
            && match kind {
                ReceiptKind::Cancel(expected) => {
                    result.status == "cancelled"
                        && uuid::Uuid::parse_str(&result.message_id).ok() == expected
                }
                _ => match result.status.as_str() {
                    "queued" => !matches!(kind, ReceiptKind::Immediate),
                    "pending" => !matches!(kind, ReceiptKind::Delayed),
                    "submitting" | "accepted" | "unknown" | "cancelled" | "failed" => true,
                    _ => false,
                },
            } =>
        {
            Ok(Response::Success {
                jsonrpc,
                id,
                result: serde_json::to_value(result).map_err(|_| Error::Invalid)?,
            })
        }
        Response::Failure { jsonrpc, id, error } => Ok(Response::Failure { jsonrpc, id, error }),
        _ => Err(Error::Invalid),
    }
}

// Deserialize page and row objects before converting to Value, which
// otherwise silently keeps only the last occurrence of each JSON key.
#[derive(Serialize, Deserialize)]
struct SnapshotPage {
    revision: i64,
    sequence: i64,
    truncated: bool,
    rows: Vec<SnapshotRow>,
    #[serde(flatten, deserialize_with = "unique_fields")]
    extra: serde_json::Map<String, Value>,
}

#[derive(Serialize, Deserialize)]
struct SnapshotRow {
    message_id: String,
    status: String,
    held: bool,
    #[serde(flatten, deserialize_with = "unique_fields")]
    content: serde_json::Map<String, Value>,
}

// Check keys before conversion to Value can overwrite a cursor or display field.
fn unique_fields<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<serde_json::Map<String, Value>, D::Error> {
    struct Fields;
    impl<'de> serde::de::Visitor<'de> for Fields {
        type Value = serde_json::Map<String, Value>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("unique fields")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut fields = serde_json::Map::new();
            while let Some((key, value)) = map.next_entry()? {
                if fields.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom("duplicate field"));
                }
            }
            Ok(fields)
        }
    }
    d.deserialize_map(Fields)
}

// An idle poll must be an explicit null. Decode event maps before converting
// to Value so contradictory fields cannot silently advance either watch mode.
#[derive(Deserialize)]
#[serde(untagged)]
enum WatchReply {
    Idle,
    Event(#[serde(deserialize_with = "unique_fields")] serde_json::Map<String, Value>),
}

async fn read_unique_object_or_null(
    stream: &mut (impl AsyncRead + Unpin),
) -> Result<Response, Error> {
    match read::<Response<WatchReply>>(stream).await? {
        Response::Success {
            jsonrpc,
            id,
            result,
        } => Ok(Response::Success {
            jsonrpc,
            id,
            result: match result {
                WatchReply::Idle => Value::Null,
                WatchReply::Event(fields) => Value::Object(fields),
            },
        }),
        Response::Failure { jsonrpc, id, error } => Ok(Response::Failure { jsonrpc, id, error }),
    }
}

enum PageKind {
    Outbox,
    History(Option<String>),
}

impl PageKind {
    fn accepts(&self, row: &SnapshotRow) -> bool {
        let status = row.status.as_str();
        let active = matches!(status, "pending" | "queued" | "submitting" | "unknown");
        let Self::History(expected) = self else {
            return active;
        };
        let content = &row.content;
        let Some(ambiguous) = content.get("ambiguous").and_then(Value::as_bool) else {
            return false;
        };
        let Some(group) = content.get("suspected_group").and_then(Value::as_bool) else {
            return false;
        };
        if content.get("read_only").and_then(Value::as_bool) != Some(ambiguous || group)
            || (status == "ambiguous") != ambiguous
            || !(active
                || matches!(
                    status,
                    "accepted" | "failed" | "cancelled" | "received" | "ambiguous"
                ))
        {
            return false;
        }
        if expected.is_some() && (ambiguous || group) {
            return false;
        }
        let address = content.get("address");
        if content.get("content_omitted") == Some(&Value::Bool(true)) {
            return address == Some(&Value::Null) && content.get("text") == Some(&Value::Null);
        }
        content.get("text").is_some_and(Value::is_string)
            && (ambiguous
                || address.and_then(Value::as_str).is_some_and(|a| {
                    !a.trim().is_empty() && expected.as_deref().is_none_or(|target| target == a)
                }))
    }
}

async fn read_page(
    stream: &mut (impl AsyncRead + Unpin),
    revision: i64,
    sequence: Option<i64>,
    kind: PageKind,
) -> Result<Response, Error> {
    match read::<Response<SnapshotPage>>(stream).await? {
        Response::Success {
            jsonrpc,
            id,
            result,
        } => {
            if result.revision < 0 || result.sequence < 0 {
                return Err(Error::Invalid);
            }
            if revision != result.revision || sequence.is_some_and(|seq| seq != result.sequence) {
                return Err(Error::Expired);
            }
            if (result.truncated && result.rows.is_empty()) || result.rows.len() > 100 {
                return Err(Error::Invalid);
            }
            let mut seen = std::collections::BTreeSet::new();
            for row in &result.rows {
                let id = uuid::Uuid::parse_str(&row.message_id).map_err(|_| Error::Invalid)?;
                if id.is_nil()
                    || !seen.insert(id)
                    || !kind.accepts(row)
                    || (row.held && row.status != "queued")
                {
                    return Err(Error::Invalid);
                }
            }
            Ok(Response::Success {
                jsonrpc,
                id,
                result: serde_json::to_value(result).map_err(|_| Error::Invalid)?,
            })
        }
        Response::Failure { jsonrpc, id, error } => Ok(Response::Failure { jsonrpc, id, error }),
    }
}

async fn read<T: DeserializeOwned>(stream: &mut (impl AsyncRead + Unpin)) -> Result<T, Error> {
    let len = stream.read_u32().await.map_err(|_| Error::Io)? as usize;
    if len > MAX_FRAME {
        return Err(Error::TooLarge);
    }
    let mut body = vec![0; len];
    stream.read_exact(&mut body).await.map_err(|_| Error::Io)?;
    // This protocol has no positional or batch frames. Serde can otherwise
    // interpret an array as a struct in declaration order.
    if body.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(Error::Invalid);
    }
    serde_json::from_slice(&body).map_err(|_| Error::Invalid)
}

struct Bounded(Vec<u8>);

impl io::Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_FRAME - self.0.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

async fn write(stream: &mut (impl AsyncWrite + Unpin), frame: impl Serialize) -> Result<(), Error> {
    let mut body = Bounded(Vec::new());
    serde_json::to_writer(&mut body, &frame).map_err(|_| Error::TooLarge)?;
    stream
        .write_u32(body.0.len() as u32)
        .await
        .map_err(|_| Error::Io)?;
    stream.write_all(&body.0).await.map_err(|_| Error::Io)
}

pub async fn read_request(stream: &mut (impl AsyncRead + Unpin)) -> Result<Request, Error> {
    let Frame { id, method, .. } = read(stream).await?;
    Ok(Request { id, method })
}

pub async fn write_response(
    stream: &mut (impl AsyncWrite + Unpin),
    id: u64,
    result: Result<Value, Error>,
) -> Result<(), Error> {
    let jsonrpc = Rpc::V2;
    let frame = match result {
        Ok(result) => Response::Success {
            jsonrpc,
            id,
            result,
        },
        Err(message) => Response::Failure {
            jsonrpc,
            id,
            error: Fault {
                code: message as i32,
                extra: Default::default(),
                message,
            },
        },
    };
    write(stream, frame).await
}

fn check(path: &Path, socket: bool) -> Result<(), Error> {
    let meta = path.symlink_metadata().map_err(|_| Error::Unavailable)?;
    let valid = if socket {
        meta.file_type().is_socket() && meta.mode() & 0o7777 == 0o600
    } else {
        meta.is_dir() && meta.mode() & 0o7777 == 0o700
    };
    if !valid || meta.uid() != geteuid().as_raw() {
        return Err(Error::Forbidden);
    }
    Ok(())
}

pub fn default_socket() -> Result<PathBuf, Error> {
    let runtime = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").ok_or(Error::Unavailable)?);
    if !runtime.is_absolute() {
        return Err(Error::Forbidden);
    }
    check(&runtime, false)?;
    let dir = runtime.join("tuxt");
    check(&dir, false)?;
    let socket = dir.join("tuxt.sock");
    check(&socket, true)?;
    Ok(socket)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairOutcome {
    PairedPaused,
    Connected,
}

pub struct Client<S = UnixStream> {
    stream: Option<S>,
    next: u64,
}

impl Client {
    pub async fn connect(path: impl AsRef<Path>) -> Result<Self, Error> {
        let stream = timeout(TIMEOUT, UnixStream::connect(path))
            .await
            .map_err(|_| Error::Io)?
            .map_err(|_| Error::Unavailable)?;
        Self::from_stream(stream).await
    }

    pub async fn from_stream(stream: UnixStream) -> Result<Self, Error> {
        if stream.peer_cred().map_err(|_| Error::Forbidden)?.uid() != geteuid().as_raw() {
            return Err(Error::Forbidden);
        }
        Self::negotiate(stream).await
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Client<S> {
    async fn negotiate(stream: S) -> Result<Self, Error> {
        let mut client = Self {
            stream: Some(stream),
            next: 1,
        };
        let hello = client.call(Method::Hello { version: VERSION }).await?;
        if hello["version"] != VERSION {
            return Err(Error::Version);
        }
        Ok(client)
    }

    /// Own the socket for one attempt. Dropping this future cancels the
    /// exchange. An interrupted reply cannot establish whether a bond exists.
    pub async fn pair_interactive<F: Future<Output = bool>>(
        self,
        revision: i64,
        locator: String,
        decide: impl FnOnce(String) -> F,
    ) -> Result<PairOutcome, Error> {
        self.pair_exchange(
            revision,
            Method::PairInteractive { revision, locator },
            decide,
        )
        .await
    }

    /// New bonds only. Never fall back to a method that could open an
    /// existing phone if discovery became stale before the request.
    pub async fn pair_new<F: Future<Output = bool>>(
        self,
        revision: i64,
        locator: String,
        setup_id: String,
        decide: impl FnOnce(String) -> F,
    ) -> Result<(), Error> {
        match self
            .pair_exchange(
                revision,
                Method::PairNew {
                    revision,
                    locator,
                    setup_id,
                },
                decide,
            )
            .await?
        {
            PairOutcome::PairedPaused => Ok(()),
            PairOutcome::Connected => Err(Error::Invalid),
        }
    }

    async fn pair_exchange<F: Future<Output = bool>>(
        mut self,
        revision: i64,
        method: Method,
        decide: impl FnOnce(String) -> F,
    ) -> Result<PairOutcome, Error> {
        let mut result = self.call(method).await?;
        if result["revision"] != revision {
            return Err(Error::Expired);
        }
        let prompted = result.get("challenge").is_some();
        if prompted {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Prompt {
                revision: i64,
                challenge: String,
                code: String,
            }
            let prompt: Prompt = serde_json::from_value(result).map_err(|_| Error::Invalid)?;
            if prompt.revision != revision
                || !valid_id(&prompt.challenge)
                || prompt.code.len() != 6
                || !prompt.code.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(Error::Invalid);
            }
            let stream = self.stream.as_mut().ok_or(Error::Io)?;
            let approve = tokio::select! {
                biased;
                _ = stream.read_u8() => return Err(Error::Expired),
                _ = tokio::time::sleep(Duration::from_secs(30)) => return Err(Error::Expired),
                decision = decide(prompt.code) => decision,
            };
            result = self
                .call(Method::ConfirmPair {
                    revision,
                    challenge: prompt.challenge,
                    approve,
                })
                .await?;
            if !approve {
                return Err(Error::Offline);
            }
        }
        if result["revision"] != revision || result.as_object().is_none_or(|v| v.len() != 2) {
            return Err(Error::Invalid);
        }
        if result["connected"] == true {
            Ok(PairOutcome::Connected)
        } else if prompted && result["paired_paused"] == true {
            Ok(PairOutcome::PairedPaused)
        } else {
            Err(Error::Invalid)
        }
    }

    /// Interruption, timeouts and malformed responses discard the connection.
    /// Delivery is uncertain after losing a response. Never resend automatically.
    pub async fn call(&mut self, method: Method) -> Result<Value, Error> {
        let mut stream = self.stream.take().ok_or(Error::Io)?;
        let id = self.next;
        self.next = id.checked_add(1).ok_or(Error::Expired)?;
        let receipt = match method {
            Method::Receipt { revision, .. } => Some(ReceiptKind::Lookup(revision)),
            Method::Cancel { ref message_id } => {
                Some(ReceiptKind::Cancel(uuid::Uuid::parse_str(message_id).ok()))
            }
            Method::Send { .. } | Method::SendScoped { .. } => Some(ReceiptKind::Immediate),
            Method::Queue { .. } => Some(ReceiptKind::Delayed),
            _ => None,
        };
        let sending = matches!(receipt, Some(ReceiptKind::Immediate | ReceiptKind::Delayed));
        let page = match method {
            Method::Outbox {
                revision, sequence, ..
            } => Some((revision, sequence, PageKind::Outbox)),
            Method::History {
                revision,
                sequence,
                ref address,
                ..
            } => Some((revision, sequence, PageKind::History(address.clone()))),
            _ => None,
        };
        let cursor = match method {
            Method::Watch { after } => Some((after, None)),
            Method::WatchScoped { after, revision } => Some((after, Some(revision))),
            _ => None,
        };
        let pairing = matches!(
            method,
            Method::PairInteractive { .. } | Method::PairNew { .. } | Method::ConfirmPair { .. }
        );
        let interrupted = |error| if sending { Error::Uncertain } else { error };
        let response: Response = timeout(TIMEOUT, async {
            write(
                &mut stream,
                Frame {
                    jsonrpc: Rpc::V2,
                    id,
                    method,
                },
            )
            .await?;
            if let Some(kind) = receipt {
                read_receipt(&mut stream, kind).await
            } else if let Some((revision, sequence, kind)) = page {
                read_page(&mut stream, revision, sequence, kind).await
            } else if cursor.is_some() || pairing {
                read_unique_object_or_null(&mut stream).await
            } else {
                read(&mut stream).await
            }
        })
        .await
        .map_err(|_| interrupted(Error::Io))?
        .map_err(interrupted)?;
        let result = match response {
            Response::Success {
                id: got, result, ..
            } if got == id => Ok(result),
            Response::Failure { id: got, error, .. }
                if got == id && error.extra.is_empty() && error.code == error.message as i32 =>
            {
                Err(error.message)
            }
            _ => return Err(interrupted(Error::Invalid)),
        };
        if let (Some((after, revision)), Ok(event)) = (cursor, &result)
            && !event.is_null()
        {
            let sequence = event["sequence"].as_i64().ok_or(Error::Invalid)?;
            if !event["message_id"].as_str().is_some_and(valid_id) {
                return Err(Error::Invalid);
            }
            if after.checked_add(1) != Some(sequence)
                || revision.is_some_and(|r| event["revision"].as_i64() != Some(r))
            {
                return Err(Error::Expired);
            }
        }
        self.stream = Some(stream);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test(start_paused = true)]
    async fn interactive_prompts_reject_malformed_stale_and_expired_data() {
        let challenge = uuid::Uuid::from_u128(1).to_string();
        let code = format!("{:06}", 7);
        for reply in [
            json!({"revision":2,"paired_paused":true}),
            json!({"revision":1,"challenge":challenge,"code":code}),
            json!({"revision":2,"challenge":challenge,"code":"invalid"}),
            json!({"revision":2,"challenge":challenge,"code":code,"connected":true}),
            json!({"revision":2,"challenge":"","code":code}),
            json!({"revision":2,"challenge":challenge,"code":code}),
        ] {
            let valid = reply["revision"] == 2
                && reply["challenge"] == challenge
                && reply["code"] == code
                && reply.get("connected").is_none();
            let (local, mut peer) = tokio::io::duplex(512);
            let server = tokio::spawn(async move {
                let request = read_request(&mut peer).await.unwrap();
                write_response(&mut peer, request.id, Ok(reply))
                    .await
                    .unwrap();
                assert!(read_request(&mut peer).await.is_err());
            });
            let sdk = Client {
                stream: Some(local),
                next: 1,
            };
            let result = sdk
                .pair_interactive(2, String::new(), |_| async {
                    assert!(valid);
                    std::future::pending().await
                })
                .await;
            assert!(matches!(result, Err(Error::Expired | Error::Invalid)));
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn malformed_and_oversized_frames_are_rejected() {
        assert!(matches!(
            read_request(&mut &u32::MAX.to_be_bytes()[..]).await,
            Err(Error::TooLarge)
        ));
        assert!(matches!(
            read_request(&mut &[0, 0, 0, 3, 1][..]).await,
            Err(Error::Io)
        ));
        for data in [
            r#"{}"#,
            r#"{"jsonrpc":{"2.0":null},"id":2,"method":"system.status"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"messages.send","params":{"client_request_id":"","recipient":"","recipient":"","text":""}}"#,
            r#"{"jsonrpc":"1.0","id":2,"method":"system.status"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"other"}"#,
            r#"{"jsonrpc":"2.0","id":2,"id":3,"method":"system.status"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"system.status","extra":true}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"system.hello","params":{"version":1,"extra":true}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"messages.send","params":{"recipient":null}}"#,
        ] {
            let frame = [
                (data.len() as u32).to_be_bytes().as_slice(),
                data.as_bytes(),
            ]
            .concat();
            assert!(matches!(
                read_request(&mut &frame[..]).await,
                Err(Error::Invalid)
            ));
        }
        let mut out = Vec::new();
        let large = Value::String("x".repeat(MAX_FRAME));
        assert_eq!(
            write_response(&mut out, 1, Ok(large)).await,
            Err(Error::TooLarge)
        );
        assert!(out.is_empty());
    }

    #[tokio::test]
    async fn negotiate_then_handle_null_and_typed_faults() {
        let (local, mut stream) = tokio::io::duplex(512);
        let server = tokio::spawn(async move {
            let hello = read_request(&mut stream).await.unwrap();
            assert!(matches!(hello.method, Method::Hello { version: VERSION }));
            write_response(&mut stream, hello.id, Ok(json!({"version":VERSION})))
                .await
                .unwrap();
            for result in [Err(Error::Locked), Ok(Value::Null)] {
                let r = read_request(&mut stream).await.unwrap();
                assert!(matches!(r.method, Method::Watch { after: 0 }));
                write_response(&mut stream, r.id, result).await.unwrap();
            }
            let request = read_request(&mut stream).await.unwrap();
            assert!(matches!(request.method, Method::Status));
            write_response(&mut stream, request.id + 1, Ok(Value::Null))
                .await
                .unwrap();
        });
        let mut client = Client::negotiate(local).await.unwrap();
        assert_eq!(
            client.call(Method::Watch { after: 0 }).await,
            Err(Error::Locked)
        );
        assert!(
            client
                .call(Method::Watch { after: 0 })
                .await
                .unwrap()
                .is_null()
        );
        assert_eq!(client.call(Method::Status).await, Err(Error::Invalid));
        assert_eq!(client.call(Method::Status).await, Err(Error::Io));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn no_version_downgrade() {
        let (local, mut stream) = tokio::io::duplex(512);
        let server = tokio::spawn(async move {
            let hello = read_request(&mut stream).await.unwrap();
            write_response(&mut stream, hello.id, Ok(json!({"version":VERSION+1})))
                .await
                .unwrap();
        });
        assert!(matches!(
            Client::negotiate(local).await,
            Err(Error::Version)
        ));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn lost_reply_discards_stream_without_replaying_send() {
        let (local, mut stream) = tokio::io::duplex(512);
        let server = tokio::spawn(async move {
            let hello = read_request(&mut stream).await.unwrap();
            write_response(&mut stream, hello.id, Ok(json!({"version":VERSION})))
                .await
                .unwrap();
            let request = read_request(&mut stream).await.unwrap();
            let Method::Send {
                request_id,
                recipient,
                text,
            } = request.method
            else {
                panic!("unexpected method")
            };
            assert!(request_id == recipient && text == request_id);
            stream.shutdown().await.unwrap();
            assert!(matches!(read_request(&mut stream).await, Err(Error::Io)));
        });
        let mut client = Client::negotiate(local).await.unwrap();
        let marker = format!("{:?}", std::time::Instant::now());
        let request = Method::Send {
            request_id: marker.clone(),
            recipient: marker.clone(),
            text: marker,
        };
        assert_eq!(client.call(request).await, Err(Error::Uncertain));
        assert_eq!(client.call(Method::Status).await, Err(Error::Io));
        server.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn timeout_and_conflicting_replies_leave_send_uncertain() {
        for stall in [false, true] {
            let (local, mut server) = tokio::io::duplex(512);
            let mut client = Client {
                stream: Some(local),
                next: 1,
            };
            if !stall {
                let both = json!({"jsonrpc":"2.0","id":1,"result":null,"error":{"code":-32004,"message":"locked"}});
                write(&mut server, both).await.unwrap();
            }
            let marker = format!("{:?}", std::time::Instant::now());
            let send = Method::Send {
                request_id: marker.clone(),
                recipient: marker.clone(),
                text: marker,
            };
            assert_eq!(client.call(send).await, Err(Error::Uncertain));
            assert_eq!(client.call(Method::Status).await, Err(Error::Io));
        }
    }

    #[tokio::test]
    async fn positional_faults_and_responses_cannot_confirm_a_submission() {
        let id = uuid::Uuid::from_u128(1).to_string();
        for frame in [
            json!({"jsonrpc":"2.0","id":1,"error":[-32007,"conflict"]}),
            json!({"jsonrpc":"2.0","id":1,"error":{"code":-32007,"message":"conflict","extra":false}}),
            json!({"jsonrpc":"2.0","id":1,"error":{"code":-32007,"message":{"conflict":null}}}),
            json!(["2.0",1,{"message_id":id,"status":"accepted"}]),
            json!(["2.0",1,{"code":-32007,"message":"conflict"}]),
        ] {
            let (local, mut server) = tokio::io::duplex(512);
            let mut client = Client {
                stream: Some(local),
                next: 1,
            };
            write(&mut server, frame).await.unwrap();
            let send = Method::Send {
                request_id: id.clone(),
                recipient: id.clone(),
                text: id.clone(),
            };
            assert_eq!(client.call(send).await, Err(Error::Uncertain));
            assert_eq!(client.call(Method::Status).await, Err(Error::Io));
        }
    }

    #[tokio::test]
    async fn send_receipts_preserve_all_durable_states() {
        let id = uuid::Uuid::from_u128(1).to_string();
        for status in [
            "queued",
            "pending",
            "submitting",
            "accepted",
            "unknown",
            "cancelled",
            "failed",
        ] {
            let (local, mut server) = tokio::io::duplex(512);
            let mut client = Client {
                stream: Some(local),
                next: 1,
            };
            let receipt = json!({"message_id":id,"status":status});
            write_response(&mut server, 1, Ok(receipt.clone()))
                .await
                .unwrap();
            let send = if status == "queued" {
                Method::Queue {
                    request_id: id.clone(),
                    recipient: id.clone(),
                    text: id.clone(),
                    consent: true,
                    revision: 1,
                }
            } else {
                Method::Send {
                    request_id: id.clone(),
                    recipient: id.clone(),
                    text: id.clone(),
                }
            };
            assert_eq!(client.call(send).await, Ok(receipt));
        }
    }

    #[tokio::test]
    async fn contradictory_consent_states_are_uncertain() {
        let id = uuid::Uuid::from_u128(1).to_string();
        for (method, status) in [
            (
                Method::Queue {
                    request_id: id.clone(),
                    recipient: id.clone(),
                    text: id.clone(),
                    consent: true,
                    revision: 1,
                },
                "pending",
            ),
            (
                Method::SendScoped {
                    request_id: id.clone(),
                    recipient: id.clone(),
                    text: id.clone(),
                    revision: 1,
                },
                "queued",
            ),
            (
                Method::Send {
                    request_id: id.clone(),
                    recipient: id.clone(),
                    text: id.clone(),
                },
                "queued",
            ),
        ] {
            let (local, mut server) = tokio::io::duplex(512);
            let mut client = Client {
                stream: Some(local),
                next: 1,
            };
            write_response(&mut server, 1, Ok(json!({"message_id":id,"status":status})))
                .await
                .unwrap();
            assert_eq!(client.call(method).await, Err(Error::Uncertain));
            assert_eq!(client.call(Method::Status).await, Err(Error::Io));
        }
    }

    #[tokio::test]
    async fn cancellation_must_confirm_the_requested_item() {
        let id = uuid::Uuid::from_u128(1).to_string();
        for (actual, status, ok) in [
            (id.clone(), "cancelled", true),
            (id.clone(), "queued", false),
            (uuid::Uuid::from_u128(2).to_string(), "cancelled", false),
        ] {
            let (local, mut server) = tokio::io::duplex(512);
            let mut client = Client {
                stream: Some(local),
                next: 1,
            };
            let response = json!({"message_id":actual,"status":status});
            write_response(&mut server, 1, Ok(response.clone()))
                .await
                .unwrap();
            let outcome = client
                .call(Method::Cancel {
                    message_id: id.clone(),
                })
                .await;
            if ok {
                assert!(outcome == Ok(response));
            } else {
                assert!(matches!(outcome, Err(Error::Invalid)));
                assert_eq!(client.call(Method::Status).await, Err(Error::Io));
            }
        }
    }

    #[tokio::test]
    async fn direct_history_rejects_wrong_thread_or_unsafe_rows() {
        let target = uuid::Uuid::from_u128(2).to_string();
        for (address, ambiguous, group, ok) in [
            (target.clone(), false, false, true),
            (target.clone(), true, false, false),
            (target.clone(), false, true, false),
            (uuid::Uuid::from_u128(3).to_string(), false, false, false),
        ] {
            let (local, mut server) = tokio::io::duplex(1024);
            let mut client = Client {
                stream: Some(local),
                next: 1,
            };
            let row = json!({"message_id":uuid::Uuid::from_u128(1).to_string(),"status":if ambiguous{"ambiguous"}else{"received"},"held":false,"address":address,"text":target,"ambiguous":ambiguous,"suspected_group":group,"read_only":ambiguous||group});
            let page = json!({"revision":1,"sequence":3,"rows":[row],"truncated":false});
            write_response(&mut server, 1, Ok(page.clone()))
                .await
                .unwrap();
            let result = client
                .call(Method::History {
                    revision: 1,
                    address: Some(target.clone()),
                    offset: 0,
                    sequence: None,
                })
                .await;
            if ok {
                assert!(result == Ok(page));
            } else {
                assert!(matches!(result, Err(Error::Invalid)));
            }
        }
    }

    #[test]
    fn omitted_history_content_requires_a_marker() {
        let mut row=SnapshotRow {message_id:uuid::Uuid::from_u128(1).to_string(),status:"received".into(),held:false,
            content:json!({"text":null,"address":null,"ambiguous":false,"read_only":false,"suspected_group":false}).as_object().unwrap().clone()};
        let kind = PageKind::History(Some(uuid::Uuid::from_u128(2).to_string()));
        assert!(!kind.accepts(&row));
        row.content
            .insert("content_omitted".into(), Value::Bool(true));
        assert!(kind.accepts(&row));
    }

    #[tokio::test]
    async fn outbox_preserves_review_fields() {
        let (local, mut server) = tokio::io::duplex(1024);
        let mut client = Client {
            stream: Some(local),
            next: 1,
        };
        let row = json!({"message_id":uuid::Uuid::from_u128(1).to_string(),"status":"queued","held":true,
            "read_only":false,"text":null,"address":null,"content_omitted":true});
        let page = json!({"revision":1,"sequence":3,"rows":[row],"truncated":true});
        write_response(&mut server, 1, Ok(page.clone()))
            .await
            .unwrap();
        let request = Method::Outbox {
            revision: 1,
            offset: 1,
            sequence: Some(3),
        };
        assert!(client.call(request).await == Ok(page));
    }

    #[tokio::test]
    async fn outbox_never_accepts_stale_or_unusable_pages() {
        for (page, error) in [
            (
                json!({"revision":2,"sequence":3,"rows":[],"truncated":false}),
                Error::Expired,
            ),
            (
                json!({"revision":1,"sequence":4,"rows":[],"truncated":false}),
                Error::Expired,
            ),
            (
                json!({"revision":1,"sequence":3,"rows":[],"truncated":true}),
                Error::Invalid,
            ),
            (
                json!({"revision":1,"sequence":3,"rows":[{}],"truncated":false}),
                Error::Invalid,
            ),
            (json!({"revision":1,"sequence":3}), Error::Invalid),
        ] {
            let (local, mut server) = tokio::io::duplex(512);
            let mut client = Client {
                stream: Some(local),
                next: 1,
            };
            write_response(&mut server, 1, Ok(page)).await.unwrap();
            let method = Method::Outbox {
                revision: 1,
                offset: 1,
                sequence: Some(3),
            };
            assert_eq!(client.call(method).await, Err(error));
            assert_eq!(client.call(Method::Status).await, Err(Error::Io));
        }
    }

    #[tokio::test]
    async fn outbox_rejects_duplicate_fields_and_repeated_items() {
        let id = uuid::Uuid::from_u128(1);
        let row = format!(r#"{{"message_id":"{id}","status":"queued","held":false}}"#);
        for fields in [
            r#""revision":2,"rows":[]"#.to_string(),
            r#""rows":[{}],"rows":[]"#.to_string(),
            format!(
                r#""rows":[{{"message_id":"{id}","status":"unknown","status":"queued","held":false}}]"#
            ),
            format!(
                r#""rows":[{{"message_id":"{id}","status":"queued","held":false,"address":null,"address":null}}]"#
            ),
            format!(r#""rows":[{row},{row}]"#),
        ] {
            let (local, mut server) = tokio::io::duplex(1024);
            let mut client = Client {
                stream: Some(local),
                next: 1,
            };
            let frame = format!(
                r#"{{"jsonrpc":"2.0","id":1,"result":{{{fields},"revision":1,"sequence":3,"truncated":false}}}}"#
            );
            server.write_u32(frame.len() as u32).await.unwrap();
            server.write_all(frame.as_bytes()).await.unwrap();
            let method = Method::Outbox {
                revision: 1,
                offset: 0,
                sequence: None,
            };
            assert!(matches!(client.call(method).await, Err(Error::Invalid)));
            assert_eq!(client.call(Method::Status).await, Err(Error::Io));
        }
    }

    #[tokio::test]
    async fn lookup_requires_exact_scope_and_consistent_held_state() {
        let id = uuid::Uuid::from_u128(1).to_string();
        for fields in [
            r#""status":"accepted","revision":2,"held":false"#,
            r#""status":"accepted","revision":1,"held":true"#,
            r#""status":"unknown","revision":1"#,
            r#""status":"unknown","revision":1,"held":null"#,
            r#""status":"unknown","status":"accepted","revision":1,"held":false"#,
            r#""status":"queued","revision":1,"held":true,"held":false"#,
        ] {
            let (local, mut server) = tokio::io::duplex(512);
            let mut client = Client {
                stream: Some(local),
                next: 1,
            };
            let reply =
                format!(r#"{{"jsonrpc":"2.0","id":1,"result":{{"message_id":"{id}",{fields}}}}}"#);
            server.write_u32(reply.len() as u32).await.unwrap();
            server.write_all(reply.as_bytes()).await.unwrap();
            let lookup = Method::Receipt {
                request_id: id.clone(),
                revision: 1,
            };
            assert_eq!(client.call(lookup).await, Err(Error::Invalid));
            assert_eq!(client.call(Method::Status).await, Err(Error::Io));
        }
    }

    #[tokio::test]
    async fn malformed_receipts_are_uncertain_and_discard_the_stream() {
        let id = uuid::Uuid::from_u128(1).to_string();
        for body in [
            "null".to_string(),
            format!(r#"["{id}","accepted"]"#),
            format!(r#"{{"message_id":"{id}","status":"accepted","extra":true}}"#),
            format!(r#"{{"message_id":"{id}","status":"delivered"}}"#),
            format!(r#"{{"message_id":"{id}","status":"failed","status":"accepted"}}"#),
            r#"{"message_id":"invalid","status":"accepted"}"#.to_string(),
        ] {
            let (local, mut server) = tokio::io::duplex(512);
            let mut client = Client {
                stream: Some(local),
                next: 1,
            };
            let reply = format!(r#"{{"jsonrpc":"2.0","id":1,"result":{body}}}"#);
            server.write_u32(reply.len() as u32).await.unwrap();
            server.write_all(reply.as_bytes()).await.unwrap();
            let send = Method::Send {
                request_id: id.clone(),
                recipient: id.clone(),
                text: id.clone(),
            };
            assert_eq!(client.call(send).await, Err(Error::Uncertain));
            assert_eq!(client.call(Method::Status).await, Err(Error::Io));
        }
    }

    #[tokio::test]
    async fn watch_never_advances_across_a_gap_or_malformed_event() {
        let id = uuid::Uuid::from_u128(1).to_string();
        for (event, error) in [
            (json!({"sequence":3,"message_id":id}), Error::Expired),
            (json!({"sequence":2}), Error::Invalid),
        ] {
            let (local, mut server) = tokio::io::duplex(512);
            let mut client = Client {
                stream: Some(local),
                next: 1,
            };
            write_response(&mut server, 1, Ok(event)).await.unwrap();
            assert_eq!(client.call(Method::Watch { after: 1 }).await, Err(error));
            assert_eq!(client.call(Method::Status).await, Err(Error::Io));
        }
    }

    #[tokio::test]
    async fn watch_rejects_duplicate_fields_even_when_last_values_match() {
        let id = uuid::Uuid::from_u128(1);
        for duplicate in [
            r#""sequence":99"#,
            r#""revision":9"#,
            r#""message_id":null"#,
        ] {
            for scoped in [false, true] {
                let (local, mut server) = tokio::io::duplex(512);
                let mut client = Client {
                    stream: Some(local),
                    next: 1,
                };
                let frame = format!(
                    r#"{{"jsonrpc":"2.0","id":1,"result":{{{duplicate},"sequence":2,"revision":1,"message_id":"{id}"}}}}"#
                );
                server.write_u32(frame.len() as u32).await.unwrap();
                server.write_all(frame.as_bytes()).await.unwrap();
                let method = if scoped {
                    Method::WatchScoped {
                        after: 1,
                        revision: 1,
                    }
                } else {
                    Method::Watch { after: 1 }
                };
                assert_eq!(client.call(method).await, Err(Error::Invalid));
                assert_eq!(client.call(Method::Status).await, Err(Error::Io));
            }
        }
    }

    #[tokio::test]
    async fn idle_watch_keeps_the_cursor_and_connection() {
        let (local, mut server) = tokio::io::duplex(512);
        let mut client = Client {
            stream: Some(local),
            next: 1,
        };
        let cursor = Cursor {
            revision: 1,
            sequence: 3,
        };
        let event =
            json!({"revision":1,"sequence":4,"message_id":uuid::Uuid::from_u128(1).to_string()});
        write_response(&mut server, 1, Ok(Value::Null))
            .await
            .unwrap();
        write_response(&mut server, 2, Ok(event.clone()))
            .await
            .unwrap();
        assert_eq!(client.call(cursor.watch()).await, Ok(Value::Null));
        assert_eq!(client.call(cursor.watch()).await, Ok(event));
    }

    #[tokio::test]
    async fn scoped_watch_expires_even_if_sequence_continues() {
        let (local, mut server) = tokio::io::duplex(512);
        let mut client = Client {
            stream: Some(local),
            next: 1,
        };
        let snapshot = json!({"revision":2,"sequence":4});
        let cursor = Cursor::try_from(&snapshot).unwrap();
        let event =
            json!({"revision":3,"sequence":5,"message_id":uuid::Uuid::from_u128(1).to_string()});
        write_response(&mut server, 1, Ok(event)).await.unwrap();
        assert_eq!(client.call(cursor.watch()).await, Err(Error::Expired));
        assert_eq!(client.call(Method::Status).await, Err(Error::Io));
        assert!(Cursor::try_from(&json!({"sequence":5})).is_err());
    }

    #[test]
    fn deleting_a_draft_requires_explicit_null() {
        let mut update = json!({"method":"drafts.update","params":{"revision":1,"recipient":uuid::Uuid::from_u128(1).to_string(),"draft_revision":0}});
        assert!(serde_json::from_value::<Method>(update.clone()).is_err());
        update["params"]["text"] = Value::Null;
        assert!(matches!(
            serde_json::from_value::<Method>(update),
            Ok(Method::UpdateDraft { text: None, .. })
        ));
    }
}
