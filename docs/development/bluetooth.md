# M2 · One phone over BlueZ

[Provider](../../crates/providers/bluetooth/src/lib.rs) · [M1 protocols](m1.md) · [M0 evidence](../research/m0.md) · [Hardware matrix](../research/hardware.md)

The in-process provider starts idle. The daemon supplies one explicit device
locator and a stable store scope. It must authorize each action, persist the
binding and reject stale observations by generation and scope before writing.
The provider has no database, credential or network service dependency.
The BlueZ adapter and RFCOMM setup derive from the MPL-2.0 M1 runner.

## Connection and permissions

- Use the default powered BlueZ adapter and a canonical Bluetooth address.
  Alias matching is unsupported. Explicit pairing discovers that target if
  necessary. The legacy CLI delegates confirmation to the system agent.
  Connect and recovery require an existing bond. No adapter power changes
  or bond removal.
- For a new GUI bond, register a temporary bluer DisplayYesNo agent on
  the session that owns the target device and calls Pair. Never request
  default status. Accept one numeric comparison for the expected adapter
  and device within 30 seconds. Reject unsupported callbacks, missing
  approval and silent success. Drop the registration on every exit from
  Pair, before MAP setup. Existing bonds skip agent registration. A bond
  appearing during discovery requires separate review.
- Classic shows conditional iPhone guidance after local comparison approval.
  The SDK awaits remote confirmation and returns with messaging paused.
  A paired access refusal offers outbox review. Explicit resume uses
  Connect without a locator, so it cannot initiate Pair. Contact sharing
  is independent. Local blocks and submission refusals keep separate guidance.
- Advertise authenticated MNS with the public browse group before pairing.
  For a new interactive bond, wait for the selected adapter to list MNS
  before pairing discovery, recheck before the final pairing policy checks
  and again before returning the paused result. Each wait allows five
  seconds, including property reads. A read error stops the attempt.
  A bond may already exist if the last check fails. Preserve it.
- For a new interactive bond, open one
  [temporary SDP channel](../../crates/providers/bluetooth/src/permission.rs)
  on Classic PSM 1. Bind to the pairing adapter, require at least medium
  security, verify the peer and check that it remains paired, connected
  and unblocked before and after opening. Allow five seconds total for
  those checks and the open. Send no data until explicit Resume. Avoid generic
  [BlueZ Connect](https://bluez.readthedocs.io/en/latest/device-api/),
  which can activate other profiles. Disconnect, loss or the 120-second
  deadline ends the hold. Never recover a paused route automatically.
- [Permission setup](../research/ios-map-permissions.md) allows one bounded
  MAS channel lookup on that hold and one authenticated RFCOMM connection.
  For an explicitly selected existing bond without a hold it may open one
  SDP channel itself. The 20-second setup budget includes publication,
  discovery and the CONNECT/DISCONNECT exchange. No listener or scan starts.
  Success leaves the remaining hold available for reviewing the switch.
  A failure drops the hold and advertisement. Regular Resume consumes a
  current hold while keeping MNS published through the transition. Check
  scope, suspend state, adapter, peer, bond and local publication first.
- After an ordinary explicit opening on a paired phone, retain the pending profile
  on MAP handshake refusal until disconnect or the next opening
  so the phone can discover the service for Show Notifications. This exception
  excludes recovery, local blocking and openings interrupted by suspend.
  The advertisement alone cannot accept notifications. Start the callback
  listener and request notification registration immediately after MAP
  CONNECT, before selecting the inbox. Refusal during registration or
  subsequent folder navigation drops the listener. Explicit reconnect repeats
  channel discovery and notification registration with a fresh generation.
- Reject blocked bonds. Verify the RFCOMM peer and socket security on
  MAP, PBAP and MNS connections. Check the callback's BlueZ device. MNS
  acknowledges valid reports before attempting to enqueue retrievals.
  Only current NewMessage events for the default MAS and an inbox or missing
  folder are eligible. Overflow of the 32-entry callback queue immediately
  flags a gap. Loss during a scan stays visible until a later full pass. Account for the M2 assumption of one default MAS per phone.
  The SDP client resolves a channel without exposing store identity.
  Callbacks for instances other than zero are ignored. Multiple stores,
  replacement of a bond and detecting store resets remain unsupported.
- Status reports the last known pairing, active MAP session, connected MNS
  callback, successful PBAP refresh in this session and scan uncertainty.
  ANCS stays disabled. PBAP only runs on explicit refresh. A failed refresh
  leaves the daemon's prior snapshot intact. Expanded name and number pairs
  have an 8 MiB aggregate limit and at most 65,536 rows.

## MNS record

The [production XML](../../crates/providers/bluetooth/src/mns.xml)
describes the RFCOMM callback listener. The former MAP 1.2 descriptor
omitted the mandatory direct GOEP L2CAP PSM in
[MAP 1.2 §7.1.2](https://device.report/m/a7a25cb48815ef64039d6a79a1226e1ff47983fc36ab91b11c6f02503dd03a7d.pdf#page=81).
The SDP permission socket on PSM 1 cannot serve OBEX callbacks.
We use the older MAP 1.1 descriptor without the 1.2 feature attribute
or a fictitious PSM. A newer peer may assume legacy feature defaults
when the mask is absent. The application still enforces its own operation
limits. The language base identifies the display name per the
[Core SDP language rules](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-62/out/en/host/service-discovery-protocol--sdp--specification.html).
BlueZ uses [the supplied record](https://github.com/bluez/bluez/blob/master/src/profile.c)
when present. See [peer SDP evidence](m4.md#peer-sdp-discovery-evidence)
for independent checks of what Linux actually returns.

## Service discovery

The [SDP client](../../crates/providers/bluetooth/src/sdp.rs) implements
ServiceSearchAttribute from the [Bluetooth Core specification, Vol 3, Part B](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-60/out/en/host/service-discovery-protocol--sdp--specification.html).
It requests only ProtocolDescriptorList (0x0004) for the MAP Message Access
Server (0x1132) or PBAP Phonebook Access Server (0x112F). It uses the first
RFCOMM channel in the range 1–30 across service records. Duplicate RFCOMM
layers within a single protocol stack are rejected. This retains the
single-store assumption.

The [transport](../../crates/providers/bluetooth/src/transport.rs) opens a
BR/EDR L2CAP sequenced-packet socket on PSM 1 using bluer. Each of up to four
discovery attempts has five seconds for connection and all replies. Each
reply must match its transaction and declared lengths. The client echoes
opaque continuation states of up to 16 bytes on the same socket and collects
at most 32 fragments of 512 bytes each before decoding. Discovery retries
cannot submit messages.

Run `cargo test --locked -p tuxt-bluetooth sdp::` for synthetic packet tests.
In a [read-only hardware comparison](../research/hardware.md#sdp-discovery-comparison)
on one paired phone, both MAP and PBAP channels matched M0.
The M0 probe and M1 runner retain
`bluesdp` for comparison, so it remains in the workspace lockfile.
CI checks both production binaries with
`cargo tree --locked -p tuxtd -p tuxt-cli --edges normal,build --prefix none`.

## M3 listing evidence

The [synthetic MAP exchange](../../protocols/map/tests/client.rs)
checks the GetMessagesListing ParameterMask and a multi-address reply.
The [provider tests](../../crates/providers/bluetooth/src/tests.rs)
cover refusal and evidence that appears only on an earlier page.
The provider requests sender and recipient addressing on the supplemental
page with parameter mask `0x28`. It keeps a multiple-address flag and
discards the recipient field. The overlapping scan also preserves any
such flags supplied by the phone. The original listing and preview calls
retain their masks. If the phone rejects the supplemental request as
unsupported or malformed, use the original listing once. An access
denial stops recovery. Test the supplemental request on each authorized
configuration before relying on it. Missing metadata cannot establish
that an apparent direct message really is one.

## Reconciliation and submission

A 16-command actor owns navigation and all MAP operations. Connection has a
90-second budget. Explicit sync, the initial scan after connect, 60-second
polls and notification work use 45-second operation budgets. PBAP also has
a 45-second budget. MNS runs independently. The actor disconnects on
interrupted MAP I/O. Recovery requires a new connection.

Use the M1 overlapping scan with 32 rows per page, eight pages per pass,
one restart on movement and 128 unique handles. A supplemental listing
supplies sender evidence. Ignore whitespace-only sender candidates. After
a malformed or refused retrieval, flag a gap, finish the scheduled handles
and try unseen supplemental entries within the same 128-handle limit.
The observation channel holds 32 entries. Backpressure beyond one second marks
a gap for the next scan. Scan success covers the visible window only.
Use the numeric handle as eight big-endian bytes within scope. The local
observation time supplies progress, with storage retaining the maximum.
This timestamp cannot establish completeness or justify skipping pages.
Sender disagreements remain ambiguous, service stays unknown and no local
deletion or submission outcome follows from an absent row.

Submit only a single prevalidated destination after the daemon commits a
claim. Verify route and generation again at dispatch. Each folder change
has a 30-second budget. After selecting Outbox, the actor awaits a fresh
daemon authorization and storage check for up to 12 seconds. Denial or
timeout drops the session without a PUT. Use one M1 attempt, retain acceptance across failed
navigation back to the inbox and discard the link on an unknown outcome.
No send retries or reconnect queue.

## Evidence

Run `cargo test --locked -p tuxt-bluetooth`. Tests use in-memory streams
and generated synthetic inputs. They cover stale callbacks, scope checks,
inbox evidence, malformed retrieval recovery, contact size limits, offline
rejection, pre-PUT guard denial and timeout, lost acknowledgements and navigation failures. They do not
establish phone compatibility, permission behavior, MNS registration,
live pairing or operation with Linux IP disabled. Follow the private
hardware validation rules separately and obtain fresh authorization for
every submission.

## Private read-only connection checks

Build with `cargo build --locked -p tuxt-bluetooth --example m2-inbox-check`.
With the daemon stopped, run `tools/m2-inbox-check.bash` for navigation
only or `tools/m2-inbox-size.bash` for the size-only request. Use the hidden
prompt in a private terminal. These checks require a paired, connected,
unblocked device and never start the sync worker or register notifications.

Step 7 follows the [M0 size-only pagination observation](../research/m0.md#inbox-history-and-pagination--2026-12-18).
It asks for zero listing entries and requires one two-byte MessagesListingSize.
The probe accepts zero, suppresses the count and rejects nonempty bodies,
missing or ambiguous sizes and continuation responses. It never falls back
to a listing. A pass describes the visible window only.

Step 8 uses `tools/m2-inbox-listing.bash` to check one bounded listing GET.
Following the [M0 pagination check](../research/m0.md#inbox-history-and-pagination--2026-12-18),
the field mask requests only datetime alongside the required handle.
A zero mask enables all fields in [one other MAP implementation](https://android.googlesource.com/platform/packages/apps/Bluetooth/+/2821eb9d5e09111c988a574aabf8ce3bbe9096e7/src/com/android/bluetooth/map/BluetoothMapContent.java#2222).
The phone may return extra metadata. The helper discards the parsed result
in memory. A valid empty page passes. Missing or malformed handles, excess
rows, continuations and responses exceeding 4096 bytes fail the check.
There is no follow-up message retrieval or notification registration.

Step 9 uses `tools/m2-inbox-overlap.bash` to check the same metadata mask
with the [M0 overlap procedure](../research/m0.md#inbox-history-and-pagination--2026-12-18).
Request up to two entries at offset zero, one at offset one and the leading
page again. Compare numeric identifiers in memory only. A short first page
or a changed leading page is inconclusive. Duplicate leading identifiers
or a missing or mismatched overlap on a stable page require review. There
is no retry, and agreement cannot establish complete history.

Step 10 uses `tools/m2-inbox-sessions.bash` to compare the leading pair of
numeric identifiers in two independent MAP sessions on the same paired peer.
It closes the first session before opening the second. Each session uses
one metadata-only listing with the Step 8 mask. Reordering and equivalent
hexadecimal encodings do not affect the comparison. A short page or a
changed pair is inconclusive. Duplicate identifiers require review.
This follows the [M0 identity observation](../research/m0.md#incoming-imessage-identity-and-duplicate-events--2026-12-18).
It does not test a physical Bluetooth disconnect or lifetime uniqueness.

Step 11 uses `tools/m2-folder-check.bash` to repeat the folder navigation
from the [M1 no-send check](../../tools/m1-check/README.md#no-send-check).
The helper opens Inbox, selects Outbox, returns to Inbox and disconnects.
All SETPATH requests prohibit folder creation. There are no GET or PUT
operations, message submissions, notification registrations or local history
writes. Refusal ends the session. Successful navigation alone cannot
establish permission to submit a message.

## Private notification check

Step 12 uses `tools/m2-mns-check.bash` with the same build, hidden input and
stopped daemon. It temporarily advertises MNS and uses MAP notification
registration and unregistration PUTs. Neither operation submits a message.
The production listener checks the peer and socket security before
accepting the MNS handshake. The probe discards events without starting
the retrieval worker. It waits up to 15 seconds for readiness and requests
unregistration even on callback timeout, then disconnects. Transport
failure or the outer deadline can interrupt cleanup. A pass establishes
callback connectivity only. See the [hardware record](../research/hardware.md).
