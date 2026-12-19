# M2 · Daemon and review evidence

This is the historical single-phone contract. For the current branch use the
[M3 checkpoints](m3-checkpoints.md) and [Arch preview](arch.md).
After a successful explicit connection, startup can now reconnect and
submit previously consented queued work. Pause before maintenance.

[CLI and SDK](cli.md) · [Encrypted history](storage.md) · [Bluetooth provider](bluetooth.md) · [M2 plan](m2.md)

## Running the local service

Build `cargo build --locked -p tuxtd -p tuxt-cli` with a current stable Rust
toolchain, pkg-config, D-Bus development headers, a C compiler and OpenSSL
headers. Run the sibling executables under the same unprivileged Linux user.
Start `tuxtd` in the foreground. Use a local D-Bus session with a persistent
Secret Service default collection. BlueZ and a pairing agent are needed for
the phone workflow. A fresh daemon starts locked until explicit setup. On
subsequent starts it attempts to open existing history without prompting.
Connecting a phone is explicit. No systemd unit or package is installed.

Use the [private CLI procedure](cli.md) for setup and operation. If the
first MAP connection is denied, keep the daemon running, check Show
Notifications on the phone and repeat pairing with the same locator after
permission is granted. Once configured, use connect to reuse the bond.
Changing phones, resetting the store and replacing a lost bond require
separate recovery work. The first implementation assumes a single store
with MAS instance zero. ANCS stays disabled.

## Storage and authorization

- A private, user-owned `$XDG_RUNTIME_DIR` is required. The socket is
  `tuxt/tuxt.sock` beneath it. The data directory is `$XDG_DATA_HOME/tuxt`,
  defaulting to `$HOME/.local/share/tuxt`. Directories use 0700 and private
  files and socket use 0600. A writer lock protects the data directory
  across runtime paths. Use trusted directory ancestors and a single XDG
  configuration. Do not run as root.
- Setup generates 32 random bytes with getrandom and stores them with
  secret-service using its DH session and no replacement. A read back
  precedes database creation. Existing history requires exactly one
  matching key. Unlock may ask the desktop to unlock the item. An existing
  key without a database blocks setup, including after interrupted creation.
  Preserve the original key and files for recovery. There is no automatic
  reset, backup restoration or passphrase fallback.
- The daemon compares fresh noninteractive key reads to an in-memory SHA-256
  fingerprint of the opening key. Failure blocks access until explicit
  unlock. A 15-second monitor also checks idle sessions and closes locked
  history after active operations drain. This polling interval and races
  with an operation already on the wire limit instantaneous revocation.
  Secret Service and application memory must be trusted. Never share dumps.
- The server verifies Unix peer credentials and compares the running peer's
  executable device and inode with the sibling CLI via Linux procfs.
  It checks permissions at admission and before returning results. Reads,
  administration, submissions and watches have separate checks. Only the
  local CLI receives these permissions. The SDK has no third-party grant
  mechanism. Same-user programs can still run the CLI or otherwise interfere
  with this session. A private socket and executable check cannot isolate
  hostile processes running as this user.
- At most 32 connections run concurrently. Each has a 60-second request
  read deadline and a five-second response write deadline. Watches long-poll
  for up to ten seconds. A watch subscribes before checking durable changes
  and re-reads committed state on wakeup. Future or discontinuous cursors
  require resync. No pruning policy is active. Views return up to 100
  history rows and respect the one MiB wire limit. Check `truncated` and
  `content_omitted`. Large views and contact lists lack continuation cursors.
  Search can narrow history offline.

## Dispatch and recovery

The CLI is the only supported caller namespace. Resolve request IDs from
encrypted history even when disconnected. Reject new sends offline. A
fresh intent requires one explicit individual address. There is no implicit
reply, group fan-out or queue for reconnect. The daemon serializes dispatch
against route changes. It checks generation, capability, storage and
cancellation before claiming. The provider checks the daemon's guard after
outbox navigation, immediately before issuing the sole attempt. Both checks
consult the current send grant, even if the original socket has closed. A client
disconnect does not cancel work. A lost response, interrupted claim without
outcome or failed outcome commit cannot authorize another transmission.
Inspect durable state with the original request ID. See [outbox recovery](storage.md#m2-paired-route-and-durable-sends).

On SIGINT or SIGTERM the daemon stops admission, drains active handlers and
closes storage. Forced termination relies on transaction and outbox recovery.

## Offline verification

Run the [workspace checks](m2.md#checks-and-exit-evidence). The daemon tests
require temporary Unix sockets. Two SDK clients share a daemon service with
real SQLCipher files and synthetic key and phone boundaries. Tests cover
view agreement, replay after service restart, lost client response, ambiguous
submission, key replacement, locking after claim, stale observations, watch revocation
and withdrawal of send permission before the external write. Storage tests inject failures at intent, claim and outcome
commits. Provider tests count attempted writes over memory streams.

After building the sibling binaries, run `python3 tests/desktop.py` on Linux
with Python 3, dbus-daemon, dbus-send and gnome-keyring-daemon. This uses a
temporary home, a private D-Bus configuration without activation, a disposable
GNOME Keyring and an unavailable system bus. It exercises the actual CLI,
peer check, setup failure, key creation, daemon process restart, explicit
unlock and loss of Secret Service. It compares two CLI status results before
and after restart and checks that locked reads and synthetic submissions fail.
It never connects to a phone.

**[Hardware checks](../research/hardware.md) passed on one setup.** Existing
bond reuse, Inbox import, two clients, restart and MAP reconnect passed
under process-level IP restrictions. One controlled iMessage submission
was independently confirmed. The live reply appeared before the first
scheduled poll. A separate physical link drop and explicit reconnection
preserved history. Obtain fresh authorization before each real send.
Never replay an uncertain submission.

## Dependencies

The SDK uses serde, serde_json, Tokio, uuid and rustix. The daemon uses async-trait
for injectable boundaries. The provider uses bluer for BlueZ and L2CAP,
[Tuxt's SDP client](bluetooth.md#service-discovery) for channel lookup and
the existing protocol crates for messaging and contacts. The [storage review](storage.md#build-and-distribution-review)
covers native code. The additional Cargo license exception for subtle 2.6.1
is limited to that version. This BSD-3-Clause dependency of the digest stack
requires preserving notices and the disclaimer and observing non-endorsement
terms in distributions. No cloud or bridge provider is linked.
