// SPDX-License-Identifier: MPL-2.0

mod mns;
mod obex;
use anyhow::{Context, Result, bail, ensure};
use bluer::{
    Address,
    rfcomm::{Security, SecurityLevel, Socket, SocketAddr, Stream},
};
use bluesdp::{Uuid16, query_rfcomm_channel};
use clap::{Parser, Subcommand};
use obex::Session;
use quick_xml::{Reader, events::Event};
use tokio::time::{Duration, timeout};

#[derive(Parser)]
#[command(about = "Tuxt M0 • local iPhone Bluetooth diagnostics")]
struct Args {
    /// Use an already verified MAP RFCOMM channel if SDP is intermittent
    #[arg(long,value_parser=clap::value_parser!(u8).range(1..=30))]
    channel: Option<u8>,
    /// Exact paired name (straight or curly apostrophe) or Bluetooth address
    #[arg(long)]
    device: String,
    #[command(subcommand)]
    action: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Advertise MNS during iPhone setup, then release it
    Advertise,
    /// Subscribe to redacted MAP events for up to 3 minutes
    Watch,
    /// Discover MAP and PBAP channels, without opening either profile
    Discover,
    /// Check MAP and list only standard folders
    Folders,
    /// List up to 10 message handles without sender, subject or body
    List {
        #[arg(default_value="inbox",value_parser=["inbox","sent","outbox","deleted"])]
        folder: String,
    },
    /// Retrieve one test message by handle and compare a marker without printing the body
    Check { handle: String, marker: String },
    /// Disambiguate recent event handles via short inbox previews, then check only a unique marker
    Match {
        marker: String,
        #[arg(required = true)]
        handles: Vec<String>,
    },
    /// Request only PBAP phonebook size
    Contacts,
    /// Submit a single synthetic marker to one test recipient after interactive confirmation
    Send {
        marker: String,
        /// Address a single iMessage email via vCard EMAIL (experimental, no SMTP)
        #[arg(long)]
        email: bool,
        /// Subscribe to MNS during submission and wait for a reply
        #[arg(long)]
        watch: bool,
    },
}
async fn paired(s: &bluer::Session, id: &str) -> Result<Address> {
    let a = s.default_adapter().await?;
    ensure!(a.is_powered().await?, "Bluetooth adapter off");
    let mut found = None;
    for addr in a.device_addresses().await? {
        let d = a.device(addr)?;
        if !d.is_paired().await? {
            continue;
        }
        if addr.to_string().eq_ignore_ascii_case(id)
            || d.alias().await?.replace('’', "'") == id.replace('’', "'")
        {
            ensure!(found.is_none(), "multiple paired matches, specify address");
            found = Some(addr);
        }
    }
    found.context("no matching paired device on default adapter")
}
async fn channel(addr: Address, profile: Uuid16) -> Result<Option<u8>> {
    // Only idempotent SDP lookups are retried, never an OBEX send.
    for attempt in 0..4 {
        match query_rfcomm_channel(&addr.to_string(), profile).await {
            Err(_) if attempt < 3 => tokio::time::sleep(Duration::from_millis(250)).await,
            result => return Ok(result?),
        }
    }
    unreachable!()
}
async fn connect(addr: Address, phonebook: bool, manual: Option<u8>) -> Result<Session<Stream>> {
    let (profile, target) = if phonebook {
        (Uuid16::PBAP, obex::PBAP)
    } else {
        (Uuid16::MAP, obex::MAP)
    };
    let ch = match manual.filter(|_| !phonebook) {
        Some(n) => n,
        None => channel(addr, profile)
            .await?
            .context("profile absent, check sharing and reconnect")?,
    };
    let sock = Socket::new()?;
    sock.bind(SocketAddr::any())?;
    sock.set_security(Security {
        level: SecurityLevel::Medium,
        key_size: 0,
    })?;
    let stream = sock
        .connect(SocketAddr::new(addr, ch))
        .await
        .context("RFCOMM connect")?;
    let session = Session::open(stream, target)
        .await
        .context("OBEX handshake")?;
    println!(
        "{} connected on RFCOMM {ch}",
        if phonebook { "PBAP" } else { "MAP" }
    );
    Ok(session)
}

fn attr(xml: &[u8], tag: &[u8], key: &[u8]) -> Result<Vec<String>> {
    let mut r = Reader::from_reader(xml);
    let mut out = vec![];
    loop {
        match r
            .read_event()
            .map_err(|_| anyhow::anyhow!("invalid listing XML"))?
        {
            Event::Start(t) | Event::Empty(t) if t.name().as_ref() == tag => {
                for a in t.attributes() {
                    let a = a.map_err(|_| anyhow::anyhow!("invalid attribute"))?;
                    if a.key.as_ref() == key {
                        out.push(
                            String::from_utf8(a.value.into_owned())
                                .map_err(|_| anyhow::anyhow!("invalid UTF-8"))?,
                        );
                    }
                }
            }
            Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

// Evaluate subject and handle on the same element, even when an attribute is missing.
fn match_marker(xml: &[u8], handles: &[String], marker: &str) -> Result<String> {
    let mut reader = Reader::from_reader(xml);
    let mut found = None;
    loop {
        match reader
            .read_event()
            .map_err(|_| anyhow::anyhow!("invalid listing XML"))?
        {
            Event::Start(t) | Event::Empty(t) if t.name().as_ref() == b"msg" => {
                let mut handle = None;
                let mut matches = false;
                for a in t.attributes() {
                    let a = a.map_err(|_| anyhow::anyhow!("invalid attribute"))?;
                    match a.key.as_ref() {
                        b"handle" => {
                            handle = handles
                                .iter()
                                .find(|h| h.as_bytes().eq_ignore_ascii_case(a.value.as_ref()))
                        }
                        b"subject" => matches = a.value.as_ref() == marker.as_bytes(),
                        _ => {}
                    }
                }
                if matches && let Some(h) = handle {
                    ensure!(found.is_none(), "multiple matching entries, stopped");
                    found = Some(h.clone());
                }
            }
            Event::Eof => {
                return found.context("no unique marker preview for these events, no body fetched");
            }
            _ => {}
        }
    }
}

fn valid_handle(h: &str) -> bool {
    (1..=16).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit())
}
fn validate_marker(m: &str) -> Result<()> {
    ensure!(
        m.starts_with("TUXT-") && (6..=80).contains(&m.len()) && !m.chars().any(char::is_control),
        "use TUXT- followed by a short single-line marker"
    );
    Ok(())
}
fn encode(phone: &str, m: &str) -> Result<Vec<u8>> {
    validate_marker(m)?;
    ensure!(
        phone.starts_with('+')
            && (9..=16).contains(&phone.len())
            && phone[1..].bytes().all(|b| b.is_ascii_digit())
            && !phone.starts_with("+0"),
        "expected + and 8–15 digits"
    );
    envelope(&format!("TEL:{phone}"), m)
}

// Deliberately accept only simple ASCII test addresses. No display names,
// alternate recipients, vCard separators or control characters.
fn encode_email(address: &str, m: &str) -> Result<Vec<u8>> {
    validate_marker(m)?;
    let (local, domain) = address
        .split_once('@')
        .context("expected one iMessage email address")?;
    ensure!(
        address.len() <= 254
            && (1..=64).contains(&local.len())
            && local.split('.').all(|part| !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b)))
            && domain.contains('.')
            && domain
                .split('.')
                .all(|label| (1..=63).contains(&label.len())
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')),
        "expected one simple iMessage email address"
    );
    envelope(&format!("EMAIL:{address}"), m)
}

fn envelope(recipient: &str, m: &str) -> Result<Vec<u8>> {
    let msg = format!("BEGIN:MSG\r\n{m}\r\nEND:MSG\r\n");
    let length = msg.len();
    // Keep the originator empty. iOS selects the sending line and service.
    let envelope = [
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
        recipient,
        "END:VCARD",
        "BEGIN:BBODY",
        "CHARSET:UTF-8",
        &format!("LENGTH:{length}"),
    ]
    .join("\r\n");
    Ok(format!("{envelope}\r\n{msg}END:BBODY\r\nEND:BENV\r\nEND:BMSG\r\n").into_bytes())
}
fn confirm(m: &str, email: bool) -> Result<Vec<u8>> {
    validate_marker(m)?;
    if email {
        eprintln!("Enter one iMessage email address (experimental MAP addressing):");
    } else {
        eprintln!("Enter one controlled test number in international format (+ and digits):");
    }
    let mut input = String::new();
    std::io::stdin().read_line(&mut input)?;
    let dest = input.trim_end_matches(['\r', '\n']);
    let data = if email {
        encode_email(dest, m)?
    } else {
        encode(dest, m)?
    };
    if email {
        eprintln!(
            "Submit {m:?} once to the entered email via iPhone Messages? Type SEND to confirm."
        );
    } else {
        eprintln!(
            "Send {m:?} once to number ending {}? Carrier charges may apply. Type SEND to confirm.",
            &dest[dest.len() - 4..]
        );
    }
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    ensure!(answer.trim() == "SEND", "cancelled");
    Ok(data)
}
async fn check<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    s: &mut Session<T>,
    h: &str,
    m: &str,
) -> Result<()> {
    ensure!(valid_handle(h), "invalid MAP handle");
    validate_marker(m)?;
    let (data, _) = s.get("x-bt/message", Some(h), &[20, 1, 1]).await?;
    let text = std::str::from_utf8(&data).context("expected UTF-8 bMessage")?;
    let body = text
        .split_once("BEGIN:MSG\r\n")
        .and_then(|(_, v)| v.split_once("\r\nEND:MSG"))
        .context("missing message body")?
        .0;
    ensure!(body == m, "body retrieved, marker did not match");
    println!("Retrieved exact marker match");
    Ok(())
}

async fn submit(s: &mut Session<Stream>, body: &[u8]) -> Result<()> {
    s.enter("telecom/msg/outbox").await?;
    println!("Attempting one PUT. If interrupted, verify on the phone before retrying.");
    s.send(body).await?;
    println!("Phone accepted message with a handle. Verify delivery on recipient device.");
    Ok(())
}

async fn run(
    session: &bluer::Session,
    addr: Address,
    manual: Option<u8>,
    action: Action,
    send: Option<Vec<u8>>,
) -> Result<()> {
    if matches!(action, Action::Discover) {
        let mut map_found = false;
        for (k, id) in [("PBAP", Uuid16::PBAP), ("MAP", Uuid16::MAP)] {
            match channel(addr, id).await {
                Ok(Some(n)) => {
                    map_found |= id == Uuid16::MAP;
                    println!("{k}: RFCOMM {n}");
                }
                Ok(None) => println!("{k}: not advertised"),
                Err(e) => println!("{k}: {e}"),
            }
        }
        ensure!(map_found, "MAP channel unavailable");
        return Ok(());
    }
    if matches!(
        action,
        Action::Advertise | Action::Watch | Action::Send { watch: true, .. }
    ) {
        let h = mns::register(session).await?;
        let mut listener = Box::pin(mns::listen(h, addr));
        if matches!(action, Action::Advertise) {
            tokio::select! { r=&mut listener=>return r,_=tokio::signal::ctrl_c()=>return Ok(()),_=tokio::time::sleep(Duration::from_secs(300))=>return Ok(())}
        }
        let watch = async {
            let mut s = connect(addr, false, manual).await?;
            s.notify(true).await?;
            println!("Notifications enabled, waiting for events");
            if let Some(body) = send {
                submit(&mut s, &body).await?;
            }
            tokio::select! {_=tokio::signal::ctrl_c()=>{},_=tokio::time::sleep(Duration::from_secs(180))=>{}}
            s.notify(false).await?;
            s.close().await
        };
        tokio::select! { r=&mut listener=>return r,r=watch=>return r}
    }
    let mut s = connect(addr, matches!(action, Action::Contacts), manual).await?;
    match action {
        Action::Folders => {
            s.enter("telecom/msg").await?;
            let (xml, _) = s.get("x-obex/folder-listing", None, &[]).await?;
            let folders = attr(&xml, b"folder", b"name")?;
            for name in ["inbox", "sent", "outbox", "deleted", "draft"] {
                println!(
                    "{name}: {}",
                    folders.iter().any(|v| v.eq_ignore_ascii_case(name))
                )
            }
        }
        Action::List { folder } => {
            s.enter(&format!("telecom/msg/{folder}")).await?;
            let (xml, _) = s
                .get(
                    "x-bt/MAP-msg-listing",
                    Some(""),
                    &[1, 2, 0, 10, 16, 4, 0, 0, 0, 2],
                )
                .await?;
            let handles = attr(&xml, b"msg", b"handle")?;
            println!("{folder}: {} listed", handles.len());
            for h in handles.iter().take(10).filter(|h| valid_handle(h)) {
                println!("handle {h}")
            }
        }
        Action::Match { marker, handles } => {
            validate_marker(&marker)?;
            ensure!(
                marker
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                "use a plain alphanumeric test marker"
            );
            ensure!(
                handles.iter().all(|h| valid_handle(h)),
                "invalid event handle"
            );
            s.enter("telecom/msg/inbox").await?;
            let params = [
                1,
                2,
                0,
                10,
                16,
                4,
                0,
                0,
                0,
                1,
                19,
                1,
                marker.len() as u8 + 1,
            ];
            let (xml, _) = s.get("x-bt/MAP-msg-listing", Some(""), &params).await?;
            let h = match_marker(&xml, &handles, &marker)?;
            check(&mut s, &h, &marker).await?;
        }
        Action::Check { handle, marker } => {
            s.enter("telecom/msg/inbox").await?;
            check(&mut s, &handle, &marker).await?;
        }
        Action::Contacts => {
            let (_, mut p) = s
                .get("x-bt/phonebook", Some("telecom/pb.vcf"), &[4, 2, 0, 0])
                .await?;
            while p.len() >= 2 {
                let len = usize::from(p[1]);
                ensure!(p.len() >= len + 2, "invalid PBAP parameters");
                if p[0] == 8 && len == 2 {
                    println!("Phonebook size returned (count withheld)");
                    break;
                }
                p.drain(..len + 2);
            }
            ensure!(p.starts_with(&[8, 2]), "phonebook size absent")
        }
        Action::Send { .. } => {
            submit(&mut s, &send.context("no confirmation")?).await?;
        }
        _ => bail!("unsupported command"),
    }
    let _ = timeout(Duration::from_secs(2), s.close()).await;
    Ok(())
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();
    let session = bluer::Session::new().await?;
    let addr = paired(&session, &args.device).await?;
    let body = if let Action::Send { marker, email, .. } = &args.action {
        Some(confirm(marker, *email)?)
    } else {
        None
    };
    let limit = match args.action {
        Action::Advertise => 305,
        Action::Watch | Action::Send { watch: true, .. } => 220,
        _ => 35,
    };
    timeout(
        Duration::from_secs(limit),
        run(&session, addr, args.channel, args.action, body),
    )
    .await
    .context("probe timeout, check phone before repeating any send")?
}

#[cfg(test)]
mod tests;
