# M3 implementation checkpoints

The [first slice](m3.md) was reviewed and published at `9638393` on
`codex/m3`. The remaining checkpoints describe local development
and synthetic validation. Publication, live tests and real sends require
separate authorization.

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
   require separate evidence before declaring the milestone complete.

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

Upgraded routes and newly selected phones start paused. `tuxt connect`
or `tuxt resume` reuses a previously paired phone and clears pause after
success. `tuxt disconnect` or `tuxt pause` persists pause before teardown.
A first successful pairing enables recovery. Check `paused`, `gap` and
`permission_required` independently of MAP and MNS availability.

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
honor these denials. Both the daemon after key validation and the provider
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
  Both archives include reproducible third-party notice bundles. The
  [Arch guide](arch.md) lists one outstanding daemon attribution check.
  The strict distribution check fails pending the bluesdp notice.
- Checkpoint 6 remains open. Complete interactive evaluation of the
  [toolkit fixtures](../decisions/toolkit-preview.md) after the scripted
  keyboard, clipboard, palette, scaling and accessibility checks. The
  private Hangul composition test passed for GTK4 and failed for Iced.
  No Iced AT-SPI application was observed. Spoken output and real desktop
  compatibility remain open. Finish the hardware matrix only
  under fresh authorization. In particular
  do not perform sends, replies, retries or queue creation with real data
  under the current authorization. Confirm the private procedure with the
  maintainer before hardware work. Keep live observations out of logs.
  Older M2 operator scripts assume one phone and no reconnect queue.
  Do not use them on active M3 data without a separate review.
- Schema migration and rollback tests used only temporary encrypted
  synthetic stores. The package upgrade tested retention within schema 4.
  Rehearse update and removal on an isolated Arch login before publication.
  No hosted CI has run for these changes. Publication and a milestone
  change still require maintainer review.

## Hardware validation in progress

The development tree based on `53d24bb` passed 211 locked workspace
tests, a serial rerun of 32 storage tests, formatting, strict Clippy,
dependency license policy, daemon and CLI build, synthetic M2 and M3
operator tests, packaging checks, SDK fixture tests and isolated desktop
smoke. The paused sender and physical recovery rehearsals used synthetic
phones and passed cleanup. The separate strict notice check still
reports a missing copyright notice for bluesdp 0.1.1. The [upstream
review](arch.md) verified the manifest and all Rust sources and added
supplemental MIT terms to the daemon preview.

See the [hardware record](../research/hardware.md#m3-cli-preview--remaining-validation)
for results and limitations on one pairing through Step 32. Follow the
[private submission procedure](m3-daemon-validation.md#31--controlled-individual-submission)
for each separately approved attempt. Never infer consent from a past run.
