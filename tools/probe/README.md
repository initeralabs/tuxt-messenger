# Tuxt M0 Bluetooth probe

A disposable Linux CLI for a **paired, controlled test phone**. No background service, cloud connection or message database. Run as your desktop user. A running BlueZ service, Classic Bluetooth adapter, Rust toolchain, pkg-config and D-Bus development files are required. On Arch the native dependencies include `bluez`, `bluez-utils`, `dbus` and `pkgconf`.

## Setup

From the repository root, pair in the desktop Bluetooth settings and use the exact paired alias or address. Straight and curly apostrophes are interchangeable.

```bash
cargo build --locked -p tuxt-probe
phone="My iPhone"
probe=(target/debug/tuxt-probe --device "$phone")
"${probe[@]}" discover
"${probe[@]}" advertise
```

While the five-minute advertisement runs, disconnect and reconnect **just this computer** from the phone, then open Settings → Bluetooth → ⓘ next to the computer. Enable **Show Notifications**. Stop the advertisement with Ctrl+C before running `watch`. If the switch is missing, verify that `bluetoothctl show` lists UUID 00001133 during advertisement. If necessary close another MNS listener. Avoid repeatedly unpairing devices.

```bash
"${probe[@]}" folders
"${probe[@]}" list inbox
"${probe[@]}" list sent
"${probe[@]}" watch
```

`list` asks for at most ten entries and displays only handles. Treat these as sensitive metadata. Empty Sent does not prove the folder is unsupported. If SDP fails intermittently, use `--channel N` before the subcommand only with a MAP channel already discovered on this device. Do not assume the same channels across devices.

## Exchange

1. Wait for **MNS connected**. Have a controlled recipient send exactly `TUXT-41`. Look for a new `MNS NewMessage` event during the three-minute window. Note its hexadecimal handle. Stop with Ctrl+C. A concurrent unrelated text can also generate an event.
2. Run `"${probe[@]}" check HANDLE TUXT-41` using the specific test handle. This fetches one inbox body into memory and reports only whether it matches. Do not bulk-check unrelated entries. Test handles may expire on reconnect.
3. For a **real outbound text**, run `"${probe[@]}" send TUXT-42`. Enter one controlled recipient's international number locally, check the suffix and type SEND only if correct. Your terminal may echo input. Carrier charges can apply. Verify the other device received exactly one matching message and record the actual service on the phones.
4. Repeat the watch and check steps for a reply. Disconnect, reconnect and repeat both directions using fresh markers. Use [the hardware matrix](../../docs/research/hardware.md) and record only sanitized results.

The send command issues one PUT with a single recipient and never retries it. An accepted handle is not proof of delivery. If a timeout, rejection or missing handle occurs, inspect both devices before deciding whether to try again. Markers start with `TUXT-`, are at most 80 UTF-8 bytes and cannot include controls. No group or arbitrary message sending.

## Multiple messages during a test

If several events arrive, stop the listener and use `"${probe[@]}" match TUXT-44 HANDLE1 HANDLE2` with the observed handles. This requests short subject previews for up to ten recent messages. It compares them in memory and fetches a body only when exactly one supplied handle has a matching preview. The phone controls what metadata is returned. No match, missing previews or duplicate matches stop the test. Use an ASCII marker with letters, digits and hyphens. Do not share raw handles.

## Optional checks and limits

With phone book access explicitly enabled, `contacts` requests PBAP size only and withholds the count. No contact export or ANCS support in this probe. Discovery uses the default adapter. The profile uses local RFCOMM channel 17 and accepts the selected paired peer. Only one watch or advertisement should be active. Close other MAP clients during a run.

The probe implements a bounded OBEX subset with single-packet outbound requests. It does not change read flags explicitly. Tests use synthetic duplex streams. Run `cargo test --locked`, `cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings`.

## Experimental iMessage email exchange

Use a controlled address registered for iMessage. Check that a new one-to-one conversation to that exact address says iMessage on the phone. Start with the phone connected and no separate probe listener. From the shell with the `probe` array above, run:

```bash
"${probe[@]}" send --email --watch TUXT-52
```

Enter the address at the prompt and type SEND only after verifying it. The experimental path changes the recipient vCard field to EMAIL while keeping the same MAP text envelope. It never uses SMTP or retries via a phone number. Only simple ASCII addresses are supported. The terminal may echo input. Do not publish addresses or event handles.

The optional `--watch` flag on either send path starts an MNS subscription before the single submission. Leave it running while the recipient checks the destination and replies TUXT-51. Stop with Ctrl+C, then use `match` with the reply marker and observed NewMessage handles. Reconnect the Bluetooth link, verify a fresh MAP session and repeat with TUXT-53 outbound and TUXT-54 inbound. Each send requires its own consent.

For a self-addressed conversation check the original marker against incoming events. Record this as loopback only. A SendingSuccess event or local echo cannot establish independent recipient delivery or service routing. On ambiguous results check the actual conversation before any further test.

## Private PBAP refresh test

On the iPhone, enable **Sync Contacts** for the paired computer and share the list containing the synthetic test entry. Use the shell array from Setup above. No messaging listener or outgoing text is needed.

- `"${probe[@]}" contacts` requests only the phonebook size and withholds the count. A response alone does not establish access to any entries.
- `"${probe[@]}" contacts --sync` reads the shared phonebook in memory. Each call opens a fresh PBAP session. It requests vCard 3.0 name and telephone fields in pages of up to 64, rechecks the size, and reports fixed results only. The phone controls which records and fields it returns. No contact records or counts are printed or saved. Avoid Bluetooth packet captures during private tests.

1. Create a temporary contact with first name **Tuxt**, last name **Probe**, and mobile **+1 202 555 0147**. Run the sync command and check for an original-number match.
2. Replace the number with **+1 202 555 0148** on the same contact. Save and repeat. The updated number should match without the original.
3. Delete only the temporary contact and repeat. Expect an absent result while other shared name/number pairs remain readable. An empty or unavailable phonebook is inconclusive. Never clear a contact cache on that evidence alone.
4. Restore the previous sharing setting if desired. If a change is missing, allow iOS to refresh, verify the shared lists, then retry.

This tests on-demand snapshots, not automatic notifications or persistent storage. The parser handles simple vCard fields, folded lines and grouped TEL properties for this fixture. It is not a general address-book importer. A stable count cannot rule out concurrent edits.
