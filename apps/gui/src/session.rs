// SPDX-License-Identifier: MPL-2.0
//! A single Tokio worker owns the SDK sockets. Only owned snapshots cross into GTK.
use serde_json::Value;
use std::{collections::HashMap, future::Future, sync::OnceLock, time::Duration};
use tuxt_client::{Client, Cursor, Error, Method};

pub type Result<T> = std::result::Result<T, Error>;

pub fn run<T: Send + 'static>(
    job: impl Future<Output = Result<T>> + Send + 'static,
    done: impl FnOnce(Result<T>) + 'static,
) {
    static WORKER: OnceLock<tokio::runtime::Handle> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("SDK runtime");
        let handle = runtime.handle().clone();
        std::thread::spawn(move || runtime.block_on(std::future::pending::<()>()));
        handle
    });
    let task = worker.spawn(job);
    gtk4::glib::spawn_future_local(async move { done(task.await.unwrap_or(Err(Error::Internal))) });
}

#[cfg(not(test))]
pub(crate) async fn client() -> Result<Client> {
    Client::connect(tuxt_client::default_socket()?).await
}

/// A scan owns a dedicated socket. Dropping the GTK receiver cancels
/// even an outstanding request, without waiting for the next snapshot.
pub fn scan(revision: i64) -> tokio::sync::mpsc::Receiver<Result<Value>> {
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    run(
        async move {
            let read = async {
                let mut sdk = client().await?;
                loop {
                    let value = sdk.call(Method::ScanNext { revision }).await?;
                    if value["revision"] != revision {
                        return Err(Error::Expired);
                    }
                    match value["finished"].as_bool() {
                        Some(true) => return Ok(()),
                        Some(false) => tx.send(Ok(value)).await.map_err(|_| Error::Offline)?,
                        None => return Err(Error::Invalid),
                    }
                }
            };
            tokio::select! {
                biased;
                _ = tx.closed() => (),
                result = read => if let Err(e) = result { let _ = tx.send(Err(e)).await; }
            }
            Ok(())
        },
        |_| {},
    );
    rx
}

pub async fn call(revision: Option<i64>, method: Method) -> Result<Value> {
    let mut sdk = client().await?;
    if let Some(expected) = revision {
        let status = sdk.call(Method::Status).await?;
        if status["revision"] != expected {
            return Err(Error::Expired);
        }
    }
    sdk.call(method).await
}

#[derive(Clone, PartialEq)]
pub struct Snapshot {
    pub query: String,
    pub status: Value,
    pub devices: Vec<Value>,
    pub rows: Vec<Value>,
    pub contacts: HashMap<String, String>,
    pub drafts: Vec<String>,
    pub truncated: bool,
    pub partial: bool,
}

impl Snapshot {
    pub fn revision(&self) -> i64 {
        self.status["revision"].as_i64().expect("validated cursor")
    }
    pub fn selected(&self) -> Option<&str> {
        self.devices
            .iter()
            .find(|d| d["selected"] == true)?
            .get("device_id")?
            .as_str()
    }
    pub fn name(&self, address: &str) -> String {
        self.contacts
            .get(address)
            .cloned()
            .unwrap_or_else(|| address.to_string())
    }
}

pub fn array<'a>(v: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    v[key].as_array().ok_or(Error::Invalid)
}

pub async fn snapshot(limit: usize, query: String) -> Result<Snapshot> {
    let mut sdk = client().await?;
    let status = sdk.call(Method::Status).await?;
    if status["locked"] != false {
        return Err(Error::Locked);
    }
    let cursor = Cursor::try_from(&status)?;
    let revision = cursor.revision;
    let devices = sdk.call(Method::Devices).await?;
    if devices["revision"] != revision {
        return Err(Error::Expired);
    }
    let mut view = Snapshot {
        query: query.clone(),
        status,
        devices: array(&devices, "devices")?.clone(),
        rows: vec![],
        contacts: HashMap::new(),
        drafts: vec![],
        truncated: false,
        partial: false,
    };
    if view.selected().is_none() {
        return Ok(view);
    }
    let contacts = sdk.call(Method::Contacts { refresh: false }).await?;
    for c in array(&contacts, "contacts")? {
        if let (Some(a), Some(n)) = (c["address"].as_str(), c["name"].as_str())
            && !n.trim().is_empty()
        {
            view.contacts.insert(a.into(), n.into());
        }
    }
    let drafts = sdk.call(Method::Drafts { revision }).await?;
    view.partial = contacts["truncated"] == true || drafts["truncated"] == true;
    for a in array(&drafts, "recipients")?
        .iter()
        .filter_map(Value::as_str)
    {
        if view.name(a).to_lowercase().contains(&query.to_lowercase()) || a.contains(&query) {
            view.drafts.push(a.to_owned());
        }
    }
    (view.rows, view.truncated) = if query.is_empty() {
        pages(&mut sdk, revision, None, limit, false).await?
    } else {
        let page = sdk.call(Method::Search { query }).await?;
        (array(&page, "rows")?.clone(), page["truncated"] == true)
    };
    Ok(view)
}

// Pin every subsequent offset to the first page. Expiry requires a fresh snapshot.
async fn pages(
    sdk: &mut Client,
    revision: i64,
    address: Option<String>,
    limit: usize,
    outbox: bool,
) -> Result<(Vec<Value>, bool)> {
    let mut rows = Vec::new();
    let mut sequence = None;
    loop {
        let offset = rows.len() as i64;
        let method = if outbox {
            Method::Outbox {
                revision,
                offset,
                sequence,
            }
        } else {
            Method::History {
                revision,
                address: address.clone(),
                offset,
                sequence,
            }
        };
        let page = sdk.call(method).await?;
        let cursor = Cursor::try_from(&page)?;
        if cursor.revision != revision || sequence.is_some_and(|n| n != cursor.sequence) {
            return Err(Error::Expired);
        }
        sequence = Some(cursor.sequence);
        let batch = array(&page, "rows")?;
        rows.extend_from_slice(batch);
        let more = page["truncated"].as_bool().ok_or(Error::Invalid)?;
        if !more || batch.is_empty() || rows.len() >= limit {
            return Ok((rows, more));
        }
    }
}

pub async fn outbox(revision: i64, limit: usize) -> Result<(Vec<Value>, bool, bool)> {
    let mut sdk = client().await?;
    let (rows, more) = pages(&mut sdk, revision, None, limit, true).await?;
    let status = sdk.call(Method::Status).await?;
    if status["revision"] != revision {
        return Err(Error::Expired);
    }
    Ok((rows, more, status["paused"] == true))
}

pub async fn history(revision: i64, address: String, limit: usize) -> Result<(Vec<Value>, bool)> {
    pages(&mut client().await?, revision, Some(address), limit, false).await
}

pub async fn watch(cursor: Cursor) -> Result<Option<String>> {
    let mut sdk = client().await?;
    // Even idle polls refresh status, which can change without a message event.
    let event = tokio::time::timeout(Duration::from_secs(12), sdk.call(cursor.watch()))
        .await
        .map_err(|_| Error::Unavailable)??;
    Ok(event["message_id"].as_str().map(str::to_owned))
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Address(String),
    Isolated(String),
}

impl Target {
    pub fn from_row(row: &Value) -> Option<Self> {
        if row["ambiguous"] == false
            && row["suspected_group"] == false
            && let Some(address) = row["address"].as_str().filter(|a| !a.trim().is_empty())
        {
            Some(Self::Address(address.into()))
        } else {
            Some(Self::Isolated(row["message_id"].as_str()?.into()))
        }
    }

    pub fn recipient(&self, rows: &[Value]) -> Option<String> {
        let Self::Address(a) = self else { return None };
        (tuxt_core::individual_address(a)
            && rows.iter().all(|row| {
                row["address"] == *a
                    && row["read_only"] == false
                    && row["ambiguous"] == false
                    && row["suspected_group"] == false
            }))
        .then(|| a.clone())
    }
}

pub fn explain(error: Error) -> &'static str {
    match error {
        Error::Forbidden => "Access denied. Check permissions and the installed application.",
        Error::Locked => "History locked. Unlock the desktop keyring and try again.",
        Error::Expired => "The phone or history changed. Refresh before continuing.",
        Error::Conflict => "Conflicting change. Reload before continuing.",
        Error::Invalid | Error::TooLarge => "Check the destination and content size.",
        Error::Offline => "Phone offline or paused. Your draft can be saved locally.",
        Error::Uncertain => "Outcome unknown. Check the receipt and phone. Do not resend.",
        Error::Version => "Update the daemon and application together.",
        Error::NotFound => "No matching record found.",
        Error::Busy => "The service is busy. Try again later.",
        _ => "Service unavailable. Check the daemon, keyring and phone permissions.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn untrusted_or_ambiguous_rows_cannot_enable_composition() {
        let address = "draft@example.invalid";
        let mut row = json!({"address":address,"read_only":false,"ambiguous":false,"suspected_group":false,"message_id":"a"});
        let target = Target::from_row(&row).unwrap();
        assert!(target.recipient(&[row.clone()]).is_some());
        for key in ["ambiguous", "suspected_group", "read_only"] {
            row[key] = Value::Bool(true);
            assert!(target.recipient(&[row.clone()]).is_none());
            row[key] = Value::Bool(false);
        }
        row["ambiguous"] = Value::Bool(true);
        assert!(Target::from_row(&row).unwrap().recipient(&[]).is_none());
        assert!(target.recipient(&[Value::Null]).is_none());
    }
}

// The test binary never connects to the user's daemon, including for desktop leases.
#[cfg(test)]
pub(crate) async fn client() -> Result<Client> {
    if fixture::DOWN.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(Error::Unavailable);
    }
    let (local, remote) = tokio::net::UnixStream::pair().map_err(|_| Error::Io)?;
    tokio::spawn(fixture::serve(remote));
    Client::from_stream(local).await
}

#[cfg(test)]
pub(crate) mod fixture {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

    pub static ACTIVATE: AtomicBool = AtomicBool::new(false);
    pub static SYNC_INBOX: AtomicBool = AtomicBool::new(false);
    pub static INBOX_READS: AtomicUsize = AtomicUsize::new(0);
    pub static RELEASE_INBOX: tokio::sync::Notify = tokio::sync::Notify::const_new();
    pub static ACCESS_DENIED: AtomicBool = AtomicBool::new(false);
    pub static DOWN: AtomicBool = AtomicBool::new(false);
    pub static EXPIRE_LIST: AtomicBool = AtomicBool::new(false);
    pub static EXPIRE_THREAD: AtomicBool = AtomicBool::new(false);
    pub static SUBMISSIONS: AtomicUsize = AtomicUsize::new(0);
    pub static RECEIPTS: AtomicUsize = AtomicUsize::new(0);
    pub static CANCELS: AtomicUsize = AtomicUsize::new(0);
    pub static SAVES: AtomicUsize = AtomicUsize::new(0);
    pub static SEARCH_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    pub static SEARCH_STARTED: AtomicBool = AtomicBool::new(false);
    pub static SCAN_WAITING: AtomicUsize = AtomicUsize::new(0);
    pub static SCAN_GATE: tokio::sync::Notify = tokio::sync::Notify::const_new();
    pub static SETUP_HANDSHAKES: AtomicUsize = AtomicUsize::new(0);
    pub static SETUP_RELEASES: AtomicUsize = AtomicUsize::new(0);
    pub static RESUMES: AtomicUsize = AtomicUsize::new(0);
    pub static FINISH_PAIR: tokio::sync::Notify = tokio::sync::Notify::const_new();
    pub static PAIRS: AtomicUsize = AtomicUsize::new(0);
    pub static APPROVALS: AtomicUsize = AtomicUsize::new(0);
    pub static STOP_PAIR: AtomicUsize = AtomicUsize::new(0);
    pub static REVISION: AtomicUsize = AtomicUsize::new(1);
    static IMPORTED: AtomicUsize = AtomicUsize::new(0);
    static REQUEST: OnceLock<String> = OnceLock::new();
    const ADDRESS: &str = "test@example.invalid";
    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn expiry(thread: bool) -> &'static AtomicBool {
        if thread { &EXPIRE_THREAD } else { &EXPIRE_LIST }
    }

    pub async fn serve(mut peer: tokio::net::UnixStream) {
        let mut step = 0;
        while let Ok(request) = tuxt_client::read_request(&mut peer).await {
            let rev = REVISION.load(SeqCst);
            let result = match request.method {
                Method::Hello { .. } => json!({"version":tuxt_client::VERSION,"revision":rev}),
                Method::Status if ACCESS_DENIED.load(SeqCst) => json!({
                    "locked":false,"revision":rev,"sequence":0,"paused":true,
                    "paired":true,"permission_required":true,"denial_stage":"notifications"
                }),
                Method::Status => json!({"locked":false,"revision":rev,"sequence":0,"paused":true}),
                Method::Devices if rev == 2 => json!({"revision":rev,"devices":[]}),
                Method::ScanNext { revision: 3 } if rev == 3 => {
                    step += 1;
                    if step <= 2 {
                        json!({"revision":rev,"finished":false,"devices":[
                            {"name":"Test","locator":"Fixture","paired":step == 2,"device_id":ID}
                        ]})
                    } else {
                        json!({"revision":rev,"finished":true})
                    }
                }
                Method::ScanNext { revision: 2 } if rev == 2 => {
                    step += 1;
                    if step == 1 {
                        json!({"revision":rev,"finished":false,"devices":[{"name":"Early","locator":"Fixture","paired":true}]})
                    } else if step == 2 {
                        let round = SCAN_WAITING.fetch_add(1, SeqCst);
                        SCAN_GATE.notified().await;
                        if round == 0 {
                            json!({"revision":rev,"finished":false,"devices":[{"name":"Late","locator":"Old","paired":false}]})
                        } else {
                            json!({"revision":rev,"finished":false,"incomplete":true,"devices":[
                                {"name":"Test","locator":"Fixture","paired":false,"signal":true,"phone_class":true,"device_id":null},
                                {"name":"Test","locator":"Other","paired":false,"signal":false,"device_id":null},
                                {"name":"","locator":"Saved","paired":true,"device_id":null}
                            ]})
                        }
                    } else {
                        json!({"revision":rev,"finished":true})
                    }
                }
                Method::SaveDevice { locator } if locator == "Fixture" && rev == 2 => {
                    json!({"revision":rev,"device_id":ID})
                }
                Method::SelectDevice {
                    device_id,
                    revision: 2,
                } if device_id == ID => {
                    REVISION.store(3, SeqCst);
                    json!({"revision":3,"device_id":ID})
                }
                Method::ReleaseSetup { revision: 3, .. } if rev == 3 => {
                    SETUP_RELEASES.fetch_add(1, SeqCst);
                    json!({"connected":false})
                }
                Method::ResumePermissionSetup { revision: 3, .. } if rev == 3 => {
                    match SETUP_HANDSHAKES.fetch_add(1, SeqCst) {
                        0 => json!({"revision":3, "handshake":true, "paused":true}),
                        1 => return,
                        _ => {
                            assert!(tuxt_client::read_request(&mut peer).await.is_err());
                            return;
                        }
                    }
                }
                Method::Connect if rev == 3 => {
                    RESUMES.fetch_add(1, SeqCst);
                    ACCESS_DENIED.store(false, SeqCst);
                    json!({"revision":rev,"connected":true})
                }
                Method::Outbox { revision: 3, .. } => {
                    json!({"revision":3,"sequence":0,"truncated":false,"rows":[]})
                }
                Method::PairNew {
                    setup_id: _,
                    locator,
                    revision: 3,
                } if rev == 3 && locator == "Fixture" => {
                    let attempt = PAIRS.fetch_add(1, SeqCst);
                    if attempt == 3 {
                        return;
                    }
                    if attempt == 4 {
                        let _ =
                            tuxt_client::write_response(&mut peer, request.id, Err(Error::Expired))
                                .await;
                        return;
                    }
                    if attempt == 5 {
                        json!({"revision":3,"connected":true})
                    } else {
                        let challenge = uuid::Uuid::now_v7().to_string();
                        let prompt =
                            json!({"revision":3,"challenge":challenge,"code":format!("{:06}",7)});
                        if tuxt_client::write_response(&mut peer, request.id, Ok(prompt))
                            .await
                            .is_err()
                        {
                            return;
                        }
                        if let Ok(reply) = tuxt_client::read_request(&mut peer).await {
                            if matches!(reply.method,Method::ConfirmPair{revision:3,approve:true,challenge:ref token} if *token==challenge)
                            {
                                APPROVALS.fetch_add(1, SeqCst);
                                FINISH_PAIR.notified().await;

                                let _ = tuxt_client::write_response(
                                    &mut peer,
                                    reply.id,
                                    Ok(json!({"revision":3,"paired_paused":true})),
                                )
                                .await;
                            }
                        } else {
                            STOP_PAIR.fetch_add(1, SeqCst);
                        }
                        return;
                    }
                }
                Method::Devices => {
                    json!({"revision":rev,"devices":[{"device_id":ID,"selected":true,"name":"Test"}]})
                }
                Method::RefreshContactsWithEmail { revision: 1 } => {
                    IMPORTED.store(1, SeqCst);
                    json!({"revision":1,"contacts":[{"name":"Fixture","address":ADDRESS}]})
                }
                Method::Contacts { refresh: false } => {
                    if IMPORTED.load(SeqCst) == 1 {
                        json!({"contacts":[{"name":"Fixture","address":ADDRESS}]})
                    } else {
                        json!({"contacts":[]})
                    }
                }
                Method::Drafts { .. } => json!({"recipients":[]}),
                Method::Search { query } if query == "group" => {
                    SEARCH_STARTED.store(true, SeqCst);
                    let _guard = SEARCH_GATE.lock().await;
                    json!({"truncated":false,"rows":[{
                        "message_id":ID,"status":"received","read_only":true,
                        "ambiguous":false,"suspected_group":true
                    }]})
                }
                Method::Search { .. } => json!({"truncated":false,"rows":[]}),
                Method::Desktop { .. } if ACTIVATE.swap(false, SeqCst) => {
                    json!({"revision":rev,"mode":"private","activation":ADDRESS})
                }
                Method::Desktop { .. } => json!({"revision":rev,"mode":"private"}),
                Method::History {
                    address,
                    offset,
                    sequence,
                    ..
                } if expiry(address.is_some()).load(SeqCst) => {
                    if offset == 100 && sequence == Some(0) {
                        expiry(address.is_some()).store(false, SeqCst);
                        let _ =
                            tuxt_client::write_response(&mut peer, request.id, Err(Error::Expired))
                                .await;
                        return;
                    }
                    assert_eq!((offset, sequence), (0, None));
                    let rows = (1..=100).map(|i| json!({
                        "message_id":format!("00000000-0000-4000-8000-{i:012}"),
                        "status":"received","held":false,"read_only":false,
                        "address":address.clone().unwrap_or_else(|| format!("fixture{i}@example.invalid")),
                        "text":"demo","ambiguous":false,"suspected_group":false
                    })).collect::<Vec<_>>();
                    json!({"revision":rev,"sequence":0,"truncated":true,"rows":rows})
                }
                Method::History { address: None, .. } if SYNC_INBOX.load(SeqCst) => {
                    INBOX_READS.fetch_add(1, SeqCst);
                    RELEASE_INBOX.notified().await;
                    let rows = (1..=100)
                        .map(|i| {
                            json!({
                                "message_id":format!("00000000-0000-4000-8000-{i:012}"),
                                "status":"ambiguous","held":false,"read_only":true,"address":null,"text":"demo",
                                "ambiguous":true,"suspected_group":false
                            })
                        })
                        .collect::<Vec<_>>();
                    json!({"revision":rev,"sequence":0,"truncated":false,"rows":rows})
                }
                Method::History { .. } => {
                    json!({"revision":rev,"sequence":0,"truncated":false,"rows":[{
                        "message_id":ID,"status":"received","held":false,"read_only":false,
                        "address":ADDRESS,"text":"demo","ambiguous":false,"suspected_group":false
                    }]})
                }
                Method::WatchScoped { .. } => {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    Value::Null
                }
                Method::Draft { .. } => json!({"draft_revision":0,"text":null}),
                Method::UpdateDraft {
                    draft_revision,
                    text,
                    ..
                } => {
                    SAVES.fetch_add(1, SeqCst);
                    json!({"draft_revision":draft_revision+1,"text":text})
                }
                Method::Queue {
                    consent: true,
                    revision: 1,
                    ..
                } => {
                    SUBMISSIONS.fetch_add(1, SeqCst);
                    json!({"message_id":ID,"status":"queued"})
                }
                Method::Outbox { revision: 1, .. } => {
                    json!({"revision":1,"sequence":0,"truncated":false,
                    "rows":[{"message_id":ID,"held":false,"status":"queued","address":ADDRESS}]})
                }
                Method::Cancel { message_id } if message_id == ID => {
                    CANCELS.fetch_add(1, SeqCst);
                    json!({"message_id":ID,"status":"cancelled"})
                }
                Method::SendScoped {
                    request_id,
                    revision: 1,
                    ..
                } => {
                    SUBMISSIONS.fetch_add(1, SeqCst);
                    let _ = REQUEST.set(request_id);
                    return; // lose the acknowledgement after admission
                }
                Method::Receipt {
                    revision: 1,
                    request_id,
                } if REQUEST.get() == Some(&request_id) => {
                    RECEIPTS.fetch_add(1, SeqCst);
                    json!({"revision":1,"message_id":ID,"status":"unknown","held":false})
                }
                _ => return,
            };
            if tuxt_client::write_response(&mut peer, request.id, Ok(result))
                .await
                .is_err()
            {
                return;
            }
        }
    }
}
