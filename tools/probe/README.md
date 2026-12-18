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
