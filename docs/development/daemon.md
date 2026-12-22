# M2 · Daemon and review evidence

This is the historical single-phone contract. For the current branch use the
[M3 checkpoints](m3-checkpoints.md), [M4 plan](m4.md), [M5 checkpoints](m5.md) and [Arch preview](arch.md).
After a successful explicit connection, startup can now reconnect and
submit previously consented queued work. Pause before maintenance.

[CLI and SDK](cli.md) · [Encrypted history](storage.md) · [Bluetooth provider](bluetooth.md) · [M2 plan](m2.md)

## M5 terminal permissions

In ordinary mode the daemon checks the `tuxt-tui` sibling with the same
ownership, inode, peer and revocation rules as Classic. The terminal uses
a method allowlist because drafts and receipt lookup share a permission
mask with administration. It can negotiate v2, read status and scoped
history, search, watch from a scoped cursor, read and edit drafts, submit
a scoped message, explicitly queue, check a receipt or cancel a known item.
The daemon excludes pairing, setup, unlock, device control, desktop leases
and contact imports from that grant. Validation modes exclude the TUI.
TUI receipt checks share the existing local caller identity.

Dropping a scoped watch connection stops the long poll. Dropping a client
after submitting cannot withdraw an admitted request. Review the
[terminal controls and limits](m5.md) before using private history.

## M4 daemon decisions

In normal mode, trust installed sibling executables `tuxt` and `tuxt-gui`
independently. The GUI can run without the CLI. Both require a matching
Unix peer UID and matching executable device and inode at admission and
reply. A sibling must be a regular file owned by root or the current user
with no group or other write permissions. Symlinks fail this check.
A package replacement invalidates the old executable on the next check.
The M3 validation modes still admit only the designated CLI. The separate
`--validation-gui` mode admits the sibling GUI in a disposable session for
cached history and one connect attempt. It denies pairing, submissions and
queue creation, disables recovery and uses a fresh private keyring.

Both first-party clients administer devices and can read local content,
update drafts, authorize submissions and review or cancel queued work.
The GUI uses API v2 with scoped sends and watches. Preserve the historical
`local-cli` request namespace across both clients so a receipt can be
reconciled from either after restart. Accepted delayed intent survives
client exit and binary upgrades. Removing a frontend does not cancel
queued work. The [integration grant](m3-checkpoints.md#desktop-and-access)
remains read-only. Trusted directory ancestors and a trusted user session
are essential.

`devices.list` may include a display-only `name` for each saved phone.
The Classic sidebar and Phones menu use the paired Bluetooth alias, falling
back to the device name when available. Selection still uses the local ID.
The CLI omits these names from `tuxt devices` output.

`devices.discover` with `scan=false` lists existing unblocked bonds.
An explicit scan requests a 20-second Classic inquiry. The provider
deadline is 35 seconds for a scan and 15 seconds for the passive list.
Tuxt checks at most 256 devices from the final snapshot, prioritizing
addresses absent from the initial cache. The reply marks truncated or
partially unreadable lists as incomplete. Other devices may appear.
Treat remote names as untrusted display data. Verify the phone and matching
agent codes before pairing. Saving and selecting a route leaves it paused.
Explicit Pair accepts only a matching locator on the selected route or
the first phone on an empty registry. It can establish a new bond and
resume the queue. Connect and background recovery only reuse a bond.
Do not attach a replacement phone to an old route based on a matching
locator. Check the selected phone and queue before any resume.

The GUI uses a dedicated v2 admin connection for [interactive pairing](cli.md).
Only the saved, selected locator at the reviewed revision is eligible.
The daemon serializes the opening with dispatch, holds the selection
stable and persists a pause before requesting the provider. It checks
the vault and peer again before revealing a challenge, approving it and
completing the exchange. Classic requires a new bond for this RPC and
rejects stale unpaired rows. A new bond keeps the persisted pause and MNS
advertisement while the user enables notifications. Only explicit resume
after outbox review opens MAP. Shutdown, lost ownership and failed comparison leave the route
paused. A completed connection can win a race with late cancellation.
Check both connection and bond state after interruption. No prompt is
stored or broadcast. Validation modes and integrations have no access.

The separate [permission setup operation](../research/ios-map-permissions.md)
requires v2 admin access, the selected revision, a paused route and an
empty outbox. The daemon excludes new intents and ordinary connection
requests during the handshake. This operation never clears the pause,
installs an active session or authorizes recovery. A fresh outbox review,
permission confirmation and ordinary Resume are separate GUI actions.

The debug-only `--validation-permission-setup` mode requires an isolated
temporary root. It allows the sibling CLI to provision a paused selection,
check status and outbox, request setup once at revision 1 and disconnect.
It starts no recovery worker. The [private runner](m4.md#existing-bond-permission-setup--switch-appeared)
handles target verification, confirmation and cleanup.

For the legacy CLI flow a second v2 socket can cancel an explicit
Pair at its current selection revision. The daemon discards the opening
attempt and pauses the saved route when cancellation wins. Dropping an
active BlueZ pairing request asks BlueZ to cancel. A completed bond
can remain. Check status and paired devices before another attempt.

## Running the local service (historical M2)

Build `cargo build --locked -p tuxtd -p tuxt-cli` with a current stable Rust
toolchain, pkg-config, D-Bus development headers, a C compiler and OpenSSL
headers. Run the sibling executables under the same unprivileged Linux user.
Start `tuxtd` in the foreground. Use a local D-Bus session with a persistent
Secret Service default collection. BlueZ and a pairing agent are needed for
the phone workflow. A fresh daemon starts locked until explicit setup. On
subsequent starts it attempts to open existing history without prompting.
Connecting a phone is explicit. No systemd unit or package is installed.

Use the [private CLI procedure](cli.md) for setup and operation. If the
first MAP connection is denied, preserve the bond. Check Show Notifications
on the verified phone privately. Review the selection and outbox before
any explicit reconnect. If the CLI did not save the route, save and select
the existing bond first. Use Connect to reuse it.

Unlocked v2 status for an administrative client can include a fixed
`denial_stage` for the selected phone while `permission_required` is true.
Status-only integrations get the permission flag alone. The stage is a
current observation and can be absent after restart. See the
[M4 diagnostic guide](m4.md#interactive-pairing-validation) for receive
stages. For `submission`, inspect the original receipt before taking
any action. A refusal does not establish the outcome of a send.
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
- The daemon serializes noninteractive key checks so concurrent clients
  don't open overlapping Secret Service sessions. Each check compares a
  fresh read to an in-memory SHA-256 fingerprint of the opening key.
  Waiting for other checks and fetching the key share one ten-second
  deadline. Expiry or failure blocks access until explicit unlock.
  A 15-second monitor also checks idle sessions and closes locked history
  after active operations drain. This polling interval and races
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

## M4 disposable composition checks

The separate `--validation-gui-offline` and `--validation-gui-once` flags
require the same fresh tmpfs paths and private bus as the receive check.
Both disable automatic recovery, deny pairing and restrict the submission
to the sibling GTK client at selection revision one. The CLI can prepare a
draft and inspect history. A single atomic admission is consumed before
handling the request even if that request fails. Offline mode allows one
consented queue request and cancellation, denying connection and immediate
send. Once mode allows one connection and one immediate submission, denying
queue creation. The receive-only validation digest excludes outbound rows,
so these modes use ordinary history and outbox snapshots instead. The
runner disables notifications and does not send or queue via the CLI.

### Contact privacy

The v2 method `contacts.refresh_with_email` takes the selected device
revision and requires read and administration rights. The GTK action
**Refresh including email addresses** requests the PBAP EMAIL field for
one refresh. The selector follows the [PBAP field mapping](https://android.googlesource.com/platform/packages/apps/Bluetooth/%2B/8a4d25c29e685cd58171aee24326a9c307e295b3/src/com/android/bluetooth/pbap/BluetoothPbapVcardManager.java).
The existing `contacts.list` refresh requests names and telephone numbers
only and ignores unsolicited email fields. Successful refreshes replace
the selected phone's encrypted contact cache. An unsuccessful refresh
preserves it. Clients with contact read access, including authorized
integrations, can see cached email addresses until replacement.

Common visual separators are removed from explicit international contact
numbers when the result is a valid individual number. No region is inferred.
Conflicting names for the same shared address are omitted from lookup.
The original MAP sender, conversation identity and send destination stay
unchanged. Email matching uses the exact shared address. An email match
does not identify which messaging service the phone will use.

The separate `--validation-gui-delayed` mode allows one scoped GUI queue
entry in a fresh paused store and denies immediate send. The GTK process
cannot connect. Only a trusted sibling CLI can issue the single connection
request after queue admission. After explicit approval the runner writes
the reviewed message ID to a private file in the temporary directory.
Before connecting, the daemon consumes that file and checks that the ID
matches the sole unheld queued item on the original paused selection.
An absent or mismatched approval blocks connection. A successful connection runs the
ordinary queued dispatch routine once. Background recovery is disabled.
The operator runner checks the original bond, sole daemon, unchanged single
unheld item and paused selection before releasing it. This exercises
explicit resume after window exit. It does not test automatic recovery.
