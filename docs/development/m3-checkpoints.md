# M3 implementation checkpoints

**Closed at [limited-compatibility preview scope](m3-preview.md).**
The initial storage slice reached `codex/m3` at `9638393`. The historical
reviews below describe different builds. See the [local exit review](#local-exit-review-after-d51a5d4)
for the final changes. Publication and live testing require separate approval.

## Review gates

1. **Selection** — validate RPC v2 session revisions, two-client races,
   stale watches with equal numeric cursors, drained claims, compatibility
   with single-phone v1 and failed connections.
2. **Recovery** — validate durable pause, no pairing during recovery,
   missed notifications, permission denial, adapter loss, resume and
   bounded backoff. Keep the sync gap independent of profile state.
3. **Drafts and consent** — validate schema 4 upgrades, stale edits and
   deletion tombstones, explicit queue consent, immutable request replay,
   cancellation before claim, switching, revocation and unknown outcomes.
4. **Groups and access** — verify sticky group evidence, private previews,
   no inline replies, no alerts on scans, executable rights and revocation.
5. **Arch preview** — verify the split packages and service lifecycle in
   isolation. Review the [Arch guide](arch.md), locked dependency licenses,
   native notices, recovery, retention and version negotiation.
6. **Exit review** — independent review, full [checks](m3.md#baseline-and-review-checks),
   serial storage tests and `python3 -I -B tests/packaging.py`. Keep
   simulated observations separate from [hardware evidence](../research/hardware.md).
   A hardware matrix and the [GTK4 and Iced comparison](../product/design.md#toolkit-decision)
   have separate evidence and documented limits in the preview record.

## Operator contract

The new daemon accepts v1 with a single phone. Updated clients negotiate
v2. Use `tuxt devices` for opaque local IDs and the current revision.
`tuxt save-device` reads one locator from private stdin. Saving an existing
bond does not verify ownership. Use `tuxt select-device --revision N`
with one local device ID on stdin. A switch disconnects the previous
session. Explicitly connect the selected device to resume. Selection
does not grant consent to transfer or submit queued work.

Pin clients to the selection revision. On `expired`, discard the old
view and subscription, open a new connection and fetch a fresh snapshot.
Resume with `Cursor::try_from(&snapshot)?.watch()` or
`tuxt watch --after SEQ --revision N`. A numeric sequence alone cannot
identify the phone. Changes are retained without compaction. A sequence
gap requires a fresh snapshot. Never change a send's revision to make a
failed replay succeed.

Use `tuxt draft --revision N` with a single direct recipient on stdin.
`tuxt update-draft --stdin` reads a JSON object with `revision`,
`recipient`, `draft_revision` and `text`. Start at draft revision zero.
An explicit null deletes and advances the revision. Reload after a conflict.
Use private stdin for every payload. With multiple phones include
`revision` in the normal `send --stdin` object. Only `queue --stdin`
accepts delayed consent, requiring the same fields plus `revision` and
`consent` set to true. Queued work can run when already online. A switch
holds it even on return. Cancel held work before any separate new intent.
A lost response or interrupted claim never authorizes an automatic retry.

## Recovery

Migration to schema 4 pauses existing routes. Newly selected phones start paused. `tuxt connect`
or `tuxt resume` reuses a previously paired phone and clears pause after
success. `tuxt disconnect` or `tuxt pause` persists pause before teardown.
A first successful pairing enables recovery. Check `paused`, `gap` and
`permission_required` independently of MAP and MNS availability.
Before the first recovery tick, an unpaused selected phone with no
matching MAP session reports a gap. An unrelated session cannot clear it.
A provider gap stays visible even when the selected session has MAP.

Every three seconds the worker checks the selected unpaused route.
Recovery reuses the bond without initiating pairing. The Linux provider
samples the difference between BOOTTIME and MONOTONIC before opening.
An increase over 50 ms masks profile readiness, marks a gap and invalidates
the old link at the next actor operation. This includes handshakes that
span suspend. Sampling jitter and suspends below the threshold can evade
detection. A suspend during a write cannot establish whether it reached
the phone. Never retry an uncertain result. Each connection attempt renews
the MNS registration because a BlueZ restart can invalidate the previous one.
Adapter failures surface through BlueZ checks and bounded periodic scans.
Polling also covers missed MNS callbacks.

On a connected device with `ServicesResolved=false`, automatic recovery
gives BlueZ 30 seconds from the first unresolved sample. This local
grace period cannot establish iOS readiness. The actor returns immediately
and the existing backoff determines when the next attempt runs. Only
automatic attempts on the same scope can share this timer. A disconnect
sample, resolved sample, read error during the readiness check, explicit
connection, pause, detected suspend or successful connection clears it.

Once the grace period expires, a still-unresolved sample permits a direct
MAP service lookup over SDP. A disconnected paired phone can still come
up during SDP. Every attempt requires a fresh MAP channel, the expected
RFCOMM peer and at least medium link security. Before OBEX, recovery
rechecks pairing, block, connection and service state. A missing property
or disconnection stops that attempt. If opening the secure stream
brings a disconnected phone up with unresolved services, retain that
stream and sample readiness once a second for up to 30 seconds within
the existing opening timeout. This avoids dropping the connection that
may keep discovery alive. Check for suspend before starting OBEX.
An already resolved link that becomes unresolved during open defers
to a subsequent attempt. Recovery never
forces a Bluetooth reconnect, changes the pairing or resets the adapter.
Explicit connect and pairing retain their existing transport policy.

A blocked device or explicit
unauthorized or forbidden MAP connection or listing response stops retries
until user action. Notification registration and folder navigation also
honor these denials. This includes entering Outbox and returning to
Inbox during submission. An unauthorized or forbidden PUT closes the link
and commits the failed receipt and route pause together. Other queued items
remain queued until explicit resume. Refusal before writing prevents the submission.
Refusal after a write cannot change its outcome or authorize a retry.
Both the daemon after key validation and the provider
when dequeuing recovery recheck the selected scope for a late denial.
A failed connection cannot transfer a previous phone’s denial to the
selected phone. Disconnect cleanup preserves the scoped denial until
recovery can persist the pause. Other transport failures back off from five seconds
to 160 seconds with up to 50 percent jitter. An individual refused retrieval
keeps the history gap visible. No profile proves complete sync.

Queued attempts require the original scope and selection revision, verified
access to storage, the local send grant and a live generation. The claim
commits before provider I/O. A failed final check cannot release an attempt.
If authorization disappears after admission, the daemon withholds the
receipt. The SDK reports uncertainty even if the phone already accepted
the write. Verify the selected device and use `tuxt receipt --revision N`
with the private request UUID on stdin. This read-only lookup never
creates a send. Any authorized replay must use
the original request identity and selection revision. If no intent was
saved, replay could create one.
Restart recovers an interrupted claim as unknown. A row with `held` set
after a switch remains cancellable but cannot be claimed.

## Desktop and access

The default alert has no private text. Only a new insertion from a matching
live MNS event qualifies. Scans, duplicates, enrichment and replay never
produce alerts. The daemon requests transient alerts with no actions and
leaves Do Not Disturb to the notification server. Set `TUXT_NOTIFICATIONS`
to `off`, `private`, `sender` or `full` in the daemon environment. The last
two expose private data to the desktop only after the screensaver interface
reports inactive before loading and again before delivery, and evidence
is unambiguous. Missing or unknown state uses
the private mode. A screensaver signal is not a guarantee that a compositor
is unlocked. Keep private mode on shared systems. Desktop delivery is
best effort with a 400 ms deadline. No inline replies are provided.

Multiple originator or recipient cards and multi-address evidence can
indicate a group. MAP listing rows retain a multiple-address flag across
overlapping pages, even if the final page lacks those fields. Listing
recipients are discarded. These rows are read-only, separate from direct threads.
The API accepts no thread-based reply or fan-out. A private message must
start as a separate direct compose to one validated recipient. Groups
indistinguishable from a direct message remain an unresolved Bluetooth limit.

An optional single integration grant lives in the private data directory
as `integration`, a user-owned regular 0600 file with exactly one line.
Write the level, one space, then an absolute trusted executable path.
Use `status` for service state, `read` to add cached messages and contacts,
or `watch` to add event access. Restart the daemon to grant rights.
Removal, content changes or file replacement revoke the grant on the next
check, including checks before returning a watch response. The peer UID
and executable inode must match. Do not grant interpreters or general
launchers. The grant covers whichever phone is selected. No third-party
drafts, sending, selection or administration. This does not isolate hostile
same-user code. The daemon uses the already locked MIT-licensed zbus crate
directly for notifications. The Bluetooth provider uses the existing
rustix time feature for Linux clocks. Neither change adds a locked package.

## Offline exit review

These observations cover the development tree based on `9638393`.
Repeat the checks against the exact revision proposed for publication.

- Checkpoints 1–4 are implemented offline. The release build, serial
  storage tests (32), locked workspace tests (200), synthetic operator
  checks, formatting, strict Clippy, license policy and disposable desktop
  smoke passed locally. The desktop test exercises two saved phones,
  scoped draft edits, queue holds, copied CLI grants, in-place changes and
  revocation during a watch. A private D-Bus test checks notification payloads.
  A synthetic SDK test covers late group discovery, rejected fan-out and
  separate direct compose. The disposable desktop run also passed with
  process-level IPv4 and IPv6 socket creation blocked. A socket-only trace
  of that run recorded zero IP socket attempts. No live radio was involved.
- Independent review caught an in-place grant downgrade, a disconnect
  racing first pairing, early backoff reset before a failed inbox scan
  and an unbounded readiness probe. The fixes recheck file contents,
  look up the route under the session lock, wait for a successful scan
  to reset backoff and bound only the status loop before one setup call.
  Further review covered revocation before and after the simulated write,
  retained permission denials during asynchronous key checks, renewal of
  stale MNS registrations and raw v1 RPC rejection after a second save.
  The [outbox view](cli.md) supports full review before resuming, with
  selection revision and sequence checks across pages.
  Reopening locked history now revalidates stale clients before recovery.
  The SDK rejects contradictory submission states and malformed lookup
  receipts. Additional tests exercise screen locking during preview load,
  address lists on upgrade and group evidence after scan overflow.
- Checkpoint 5 produced both unsigned Arch archives. Disposable pacman
  install, upgrade from 0.1.0-1 to 0.1.0-2, reinstall and removal, unit link
  toggles and packaged daemon and CLI smoke passed. The upgrade used two
  local package revisions. The new binaries reopened the old synthetic
  encrypted database with the same disposable key and preserved the draft,
  queued receipt, selection and pause. The closed databases remained
  byte-identical after reinstall and removal. No system
  packages or user services were changed.
  Both archives include reproducible third-party notice bundles. That
  build still required a bluesdp copyright notice. See the later
  [production dependency review](arch.md#distribution-review).
- Checkpoint 6 closed at limited scope after the local review below.
  Real desktop and additional hardware checks carry forward. Older M2
  helpers assume one phone and no reconnect queue. Keep them away from
  active M3 stores.
- Schema migration and rollback tests used only temporary encrypted
  synthetic stores. The package upgrade tested retention within schema 4.
  Validate a real Arch login before distribution.

## Hardware validation history

The development tree based on `53d24bb` passed 211 locked workspace
tests, a serial rerun of 32 storage tests, formatting, strict Clippy,
dependency license policy, daemon and CLI build, synthetic M2 and M3
operator tests, packaging checks, SDK fixture tests and isolated desktop
smoke. The paused sender and physical recovery rehearsals used synthetic
phones and passed cleanup. On `d51a5d4` both hosted workflows passed
([Rust](https://github.com/initeralabs/tuxt-messenger/actions/runs/50516535193)
and [Dependency licenses](https://github.com/initeralabs/tuxt-messenger/actions/runs/50516535191)).
That check did not cover the subsequent local SDP integration.

See the [hardware record](../research/hardware.md#m3-cli-preview--remaining-validation)
for results and limitations on one pairing through Step 33. Follow the
[private submission procedure](m3-daemon-validation.md#31--controlled-individual-submission)
for each separately approved attempt. Never infer consent from a past run.

## Local exit review after d51a5d4

The local integration adapts [PR 1](https://github.com/initeralabs/tuxt-messenger/pull/1)
at `44d375f` to M3 recovery. The production dependency trees now exclude
bluesdp. Strict notice generation passed for the CLI (24 dependencies)
and daemon (131). Both the package recipe and staging test require it.
The original probe and validation runner remain separate research tools.
Earlier hardware results used the provider available at each run.

Review found two recovery problems. A restarted daemon could report a
clear gap before its first connection, and folder errors during submission
could lose a scoped sharing denial. Regression tests exercise two clients
before recovery, a different scope, all navigation stages in both
directions, transport loss and lost acknowledgements.

Final review also rejected multiple RFCOMM descriptors within one SDP
protocol stack. Separate records retain the first-channel policy.
When submission navigation reports a scoped permission refusal, the
daemon commits pause and the original outcome in one transaction.
Restart after that commit preserves any accepted receipt and leaves
the next queued item pending. A crash before commit recovers an
interrupted claim as unknown. It cannot guarantee a durable pause
for a refusal that was never recorded. The local suite passed 221
workspace tests and a serial rerun of 32 storage tests.

### Isolated service recovery

After building both debug binaries, run
`python3 -I -B tests/systemd_recovery.py` as a normal user on a host with
a running systemd user manager. Run separately from other daemon rehearsals.
This starts a uniquely named transient service with a temporary home,
synthetic phone, private bus and disposable keyring. It checks the packaged
restart settings and restricts the daemon to Unix sockets. A safety timer
and a two-start limit bound the rehearsal. No installed service, login
setting or personal database is changed.

The manager restarted the synthetic daemon once after a forced process
exit. The replacement reopened encrypted storage and two clients agreed
on the paused selection and empty outbox. Explicit stop removed the
socket and the service stayed down beyond the restart interval.
This checks supervision within an existing login. Startup at login,
keyring availability during login and logout behavior need a separate
disposable desktop session.

### Package upgrade and profile evidence

The [Arch lifecycle checks](arch.md#cross-schema-rehearsal) passed for
a clean 0.1.0-3 install and two upgrades in disposable roots. A fixture
built with the historical M2 binaries migrated an unpaired encrypted
schema 2 store to schema 4. The new selection and draft survived restart.
The previous M3 package from `d51a5d4` retained its selection, pause,
draft and queued receipt after upgrade from 0.1.0-2. Reinstall, removal
and offline unit toggles passed. No host packages were installed.

[Step 33](../research/hardware.md#m3-receive-only-check-with-tuxt-sdp)
passed a single authorized receive-only session after manual reconnection.
No outgoing attempt was made with the new discovery code.

### Remaining evidence

- The [toolkit comparison](../decisions/toolkit-preview.md#decision-015)
  led to GTK4 selection for M4. Neither fixture demonstrated automatic
  draft focus restoration after a group view. A physical desktop with a
  screen reader is still needed for spoken output and visual checks.
- Only one phone is available. Keep the second physical phone, consented
  group observations, RCS and fallback marked unverified. Queue isolation
  and crash tests use synthetic submissions. A protocol comparison alone
  does not validate a complete session.
- Do not infer permission for new sends, publication or hardware access.
