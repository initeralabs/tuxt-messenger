# M3 isolated daemon validation

[Diagnostic observations](../research/hardware.md#m3-diagnostic-observations--one-existing-bond) · [Recovery](m3-checkpoints.md#recovery) · [Outbox and receipts](cli.md#private-operation)

## 17A · Preparation only

Use the reviewed checkout and its matching sibling debug binaries. Run
`bash tools/m3-daemon-check.bash --check-only` for binary metadata,
dependencies and writable tmpfs. This does not prove binary provenance.
Run `python3 -I -B tests/m3_daemon_check.py` for simulated outcomes.
Neither command starts the daemon, opens a database or contacts a keyring.

Never start a normal desktop daemon to inspect its queue. Startup attempts
to open existing storage and recovery can dispatch prior consent before
the first status call. An alternate runtime directory alone leaves the
data path and desktop keyring shared. Do not use the M2 send helpers.

## 17B · Disposable offline run, separate approval required

Only after explicit approval for temporary encrypted storage, disposable
Secret Service and daemon startup, run
`bash tools/m3-daemon-check.bash --disposable-offline` from the repository
in a private terminal. No phone action is needed.

- The wrapper creates a fresh private directory on tmpfs, replaces HOME,
  XDG paths and temporary storage, starts a private session bus without
  activation and supplies a random disposable keyring password over stdin.
  The system bus points at a nonexistent socket. No personal database,
  desktop keyring, phone selector or integration grant is imported.
- Verify locked startup and empty setup. Save and select one synthetic
  route. Require two CLI clients to agree, the selection to be paused,
  profiles inactive and the scoped outbox empty and complete. Stop on
  any row, partial page, stale revision or unexpected response.
- Stop the daemon, check private permissions and reject a plaintext SQLite
  header. Reopen the same disposable database with the same disposable
  keyring. Wait across a recovery interval and recheck the selection,
  pause, sequence and outbox. A header check alone cannot prove encryption.
- Stop owned processes and remove the disposable directory. Exit 0 means
  the requested mode passed, 1 means incomplete validation and 2 means
  invalid invocation or unmet prerequisites. Report only fixed outcomes.
  On interruption confirm cleanup privately before proceeding. A forced
  kill can bypass cleanup. Tmpfs may swap. Use only synthetic data for 17B.

This isolates paths and bus endpoints under a trusted local account.
It does not isolate hostile same-user code or enforce a network sandbox.
The offline modes never pair, connect, submit or open a personal store.

### Offline evidence · Step 17B

One authorized run on the M3 checkout at `53d24bb` with local wrappers
passed using the real daemon and CLI, a disposable Secret Service and
one synthetic route. Locked startup, initial setup, private socket and
database permissions, and the database header check passed. Both clients
agreed before and after restart. Selection, revision, sequence and pause
persisted, profiles stayed inactive at both observations and the scoped
outbox was empty and complete. Both daemon instances exited cleanly and
temporary cleanup completed. This run exercised no real phone, personal
store, queue dispatch or live Bluetooth recovery.

## 18 · Cached bond, offline daemon

With separate approval, `bash tools/m3-daemon-check.bash --cached-bond`
uses the same disposable workflow. Only the wrapper reads the BlueZ
object cache without activation. Require one adapter and one paired MAP
candidate with an intact bond and no block. Pass the locator privately
over stdin. Verify that saving alone leaves the route unselected, then
select its local ID at the initial revision. The daemon still has an
unavailable system bus. No connection or synchronization is requested.

One authorized run passed. Two clients agreed on the paused selection
and the scoped outbox was empty and complete before and after restart.
Profiles remained inactive at both observations. Cleanup removed the
temporary store and binding. This establishes local behavior for the
unique cached candidate. It cannot authenticate the physical phone or
establish the state of a personal outbox.

## 19A · Offline rehearsal

Run `bash tools/m3-daemon-check.bash --rehearse` for a synthetic device
under the receive-only daemon policy. This mode restricts new sockets
to Unix, leaves the system bus unavailable, skips the BlueZ cache and
never requests a connection. One rehearsal passed with the real daemon,
disposable storage and a private keyring. Both CLI clients agreed, the
selection stayed paused, the outbox was empty and cleanup completed.
This provides no evidence about live connectivity or synchronization.

## 19B · Receive-only validation

**Stop before running this step.** Obtain fresh permission for one cached
bond lookup, a disposable SQLCipher store and private keyring, one MAP
connection, temporary MNS registration and Inbox synchronization. Connection
starts retrieval immediately. There is no metadata-only daemon handshake.

### Operator checks

1. Follow the [hardware matrix](../research/hardware.md#m3-cli-preview--remaining-validation).
   Use a dedicated test login and controlled test phone with synthetic
   conversations. The personal phone used in earlier probes is outside
   that default. Any exception needs a separate decision covering private
   message retrieval. A locked screen does not prevent it.
2. In a private, unrecorded terminal confirm the intended phone is the only
   paired MAP device on the sole adapter, already connected. All live modes
   use the bounded discovery check described in Step 24. Check locally for pending phone sends. Keep unrelated clients
   and auto-start units stopped. Do not open personal Tuxt storage to inspect
   it. A unique cache entry alone cannot verify ownership.
3. Use matching binaries built from the reviewed checkout. Run the 17A
   checks first. Require systemd user services with address family restrictions,
   writable tmpfs and a trusted host with cgroup v2 swap controls. Keep
   tracing, Bluetooth capture, desktop previews and debug logs off.
4. Only after approval, invoke `bash tools/m3-daemon-check.bash --live-inbox`
   once from the repository. This flag is the live action. Do not launch
   the daemon directly.

### Isolation and data flow

- A transient user unit limits new sockets to Unix and Bluetooth and
  disables core dumps. Both rehearsal and live modes require the unit
  to report a zero swap limit before any device lookup. The wrapper
  checks that IPv4 and IPv6 socket creation fail before reading BlueZ. This controls the test processes
  only. A private session bus without activation, fresh tmpfs home,
  disposable keyring and SQLCipher database isolate desktop data. CLI
  and keyring processes retain an unavailable system bus. The wrapper
  reads the system cache and the daemon uses the system bus for Bluetooth.
- Pass the locator only on stdin. Verify the same cached bond, pause,
  selection revision and complete empty outbox before connection. Stop on
  any mismatch, queued or held work, partial page, active daemon or existing
  MNS advertisement. The validation daemon skips opening existing storage,
  integrations and the recovery worker. Its RPC allowlist excludes pairing,
  contacts, history queries, drafts, submissions and queue operations.
  It accepts at most one connect attempt. Ordinary daemon startup still
  supports recovery and queued dispatch.
- The production provider requests Inbox listings and may retrieve up to
  128 messages per scan, including text, sender details and identifiers.
  New-message events and scheduled polls can trigger additional retrieval.
  There is no total item limit for the session. Plaintext exists in process
  memory. The unit limit does not cover other host services. Isolation
  assumes trusted same-user processes
  and system services. The wrapper reports only fixed outcomes.
- Wait up to 50 seconds after connection for MAP, MNS and a cleared scan
  gap. Request pause even on a lost response. Check inactive profiles,
  the same selection, two agreeing clients and a complete empty outbox.
  Stop the daemon, remove temporary resources and verify the local MNS
  advertisement is gone. Report only whether the change sequence advanced.
  A clear gap and sequence change cannot prove that every message was
  retrieved or committed. The wrapper never requests message rows.
  This run does not test automatic recovery or delivery.

### Observed result

The [authorized live run](../research/hardware.md#m3-receive-only-daemon)
passed on one existing bond. The operator explicitly approved the personal phone
exception. Verify current authorization before running further checks.

### Failure boundary

On any incomplete result stop. The phone may already have been read.
Do not rerun automatically. A timeout, forced termination or power loss
can interrupt cleanup. Check privately for leftover test processes,
temporary files and MNS registration before authorizing further work.
Never start an ordinary daemon on the disposable store. Report sanitized
outcomes only. Obtain fresh explicit consent for every real send, manual
reply, retry or dispatchable queue entry. Never retry uncertain submissions.

## 20 · Encrypted restart and repeat scan

Follow the Step 19 privacy and operator checks. Use
`bash tools/m3-daemon-check.bash --rehearse-restart` for a Unix-only
synthetic rehearsal. The live action, `bash tools/m3-daemon-check.bash --live-restart`,
requires authorization for two Inbox scans on the same verified device.
It creates a fresh private environment. Never reuse a personal store.

The first receive-only process starts empty. Require a nonempty set
of committed observations, pause, clean shutdown and MNS teardown.
A second receive-only process reopens the same temporary database with
the disposable keyring. The recovery worker remains disabled. The wrapper
verifies the paused selection, revision, sequence, empty outbox and
identity comparison before requesting the second connection. A changed
candidate, partial check or mismatch stops the workflow. No automatic retry.

The validation daemon compares the distinct local IDs returned by storage
during each process with a bounded paused history snapshot. The wrapper
compares SHA-256 digests of sorted local IDs in memory and requires an
unchanged sequence across reopen and rescan. It never prints the digests,
IDs or message rows. The snapshot is bounded by the storage byte budget
and the check rejects 256 or more returned rows. Equality checks cover
processed observations only. A changing Inbox can invalidate the comparison
without indicating a duplicate. Treat any incomplete run as inconclusive.

See the [hardware evidence](../research/hardware.md#m3-encrypted-restart-and-repeat-scan).

## 21 · Scheduled poll and crash recovery

Use `bash tools/m3-daemon-check.bash --rehearse-recovery` to exercise
interruption and stale socket replacement with a paused synthetic device.
The corresponding `--live-recovery` mode requires permission for an initial
scan, a scheduled poll and a single automatic recovery on the same phone.
Apply the Step 19 isolation and operator checks to all live modes.

The wrapper checks for a successful timer-driven scan with unchanged
sequence and local ID set before killing only its own disposable daemon.
The database and private Secret Service survive. After confirming MNS
teardown, check the cached bond again. The replacement daemon accepts
the expected locator over private stdin. It checks for one matching
unpaused selection and an empty scoped outbox. It rejects explicit
connect and route changes. After one normal tick interval it runs the
production recovery decision once without starting queue dispatch.
Verify the repeated observations and sequence, pause and check teardown.
Never restart a personal daemon to substitute for this check.

## 22 · One live route and one synthetic route

Use `--rehearse-switch` for two synthetic routes and `--live-switch`
for one authorized Inbox session. Switch away while the first route is
active. The synthetic route is never connected. The validation daemon
refuses connection when more than one route is saved and clears its
in-memory observation set on selection. Check both revisions, stale
read denial, profile teardown, empty synthetic history, scoped outboxes
and paused return with the first route's original IDs. This is partial
evidence for the physical two-phone matrix.

## 23 · Disposable keyring loss

Use `--rehearse-lock` offline or `--live-lock` for one authorized session.
The wrapper stops only its own private Secret Service child. Check that
status no longer exposes selection evidence and device and outbox reads
return locked. The live test waits beyond the monitor interval and
verifies MNS removal independently while the daemon is running. A locked
status alone masks readiness. No unlock or reconnection follows.
The outbox can only be verified empty before the keyring exits.

See [sanitized observations](../research/hardware.md#m3-poll-crash-recovery-selection-and-key-loss).

## 24 · Physical link recovery

Run `bash tools/m3-daemon-check.bash --rehearse-physical` with Unix
sockets and a synthetic paused route before the separately authorized
`--live-physical` check. Start connected. The live mode uses one daemon
and one explicit connect. It runs normal recovery ticks and backoff with
queue dispatch disabled. Each reconnect checks for a single route and
an empty outbox and clears the validation observation set.

Wait for `physical_baseline=ready` before disconnecting only the computer
from the phone. Leave the pairing saved and adapter powered. Wait for
`physical_disconnect=confirmed` and `sync_gap=observed` before restoring
the existing link. If already restored, leave it connected. Never re-pair
or manually issue a second daemon connect. The monitor allows 150 seconds
for loss and 210 seconds after confirmed loss. Recovery may wait for the
next scheduled poll to detect a stale transport.

The daemon and MAP runners and the passive link check share a discovery
gate. An explicitly false discovery flag starts up to 30 seconds of cache
sampling, ending early on resolution. The passive check first takes three
samples over ten seconds. Its zero exit means the link is eligible for
verification. It never opens a profile. Record `link_readiness=resolved`
or `link_readiness=direct_verification_required` separately from live results.
A failed gate stops the check. Do not restart BlueZ or re-pair to change it.
 Recheck the same connected, bonded,
unblocked MAP phone on the sole powered adapter before the single explicit
connection. Missing or malformed discovery state fails closed. Require
secure MAP, MNS, a clear gap and a matched initial scan before any fault.
Never force a preparatory disconnect to clear the flag. After loss, record the physical
connection and BlueZ discovery state separately. A sampled
`direct_map_lookup=attempted` means the provider began the direct lookup
after the [discovery grace period](m3-checkpoints.md#recovery). It does
not prove that the lookup succeeded. A short attempt may evade sampling.
Record `services_at_rescan` independently. An unresolved cache is acceptable
at rescan and teardown only when the live profile and identity
checks pass. Teardown still requires a connected, unblocked, bonded
candidate, a boolean discovery state and no local MNS advertisement.

Require the same cached bond, a newer session generation, MAP and MNS
readiness, cleared gap, matching reprocessed ID set and stable sequence.
Check pause, scoped outbox and cleanup. Stop on incomplete results. Changes
during the outage can make the comparison inconclusive. See the
[hardware record](../research/hardware.md#m3-physical-link-recovery).

## 25 · Sharing revocation and recovery

Apply the Step 19 safeguards. Obtain authorization for both receive-only
sessions and coordinate the phone setting with the operator. Start
`bash tools/m3-daemon-check.bash --live-sharing` with Show Notifications
enabled. Wait for `sharing_baseline=ready` before disabling it. Keep the
bond and Bluetooth enabled. Observe callback loss separately from the
result of the next scheduled poll. A transport closure alone cannot
identify the cause. The monitor stops after a poll, loss of MAP, explicit
denial or timeout. It requests pause and checks teardown without running
the recovery worker.

Restore Show Notifications even on an incomplete result. After confirming
restoration and clean teardown, use one authorized `--live-inbox` run in
a fresh environment to check MAP, MNS and synchronization. Never infer
automatic resumption from an explicit connection. See the
[hardware record](../research/hardware.md#m3-sharing-revocation-and-recovery).

## 26 · iPhone restart

Apply the Step 19 safeguards and obtain authorization for a phone restart.
Run `bash tools/m3-daemon-check.bash --live-reboot`. Wait for
`physical_baseline=ready` before asking the operator to restart the phone.
Keep the pairing and leave the phone at the lock screen until the monitor
confirms physical loss and a synchronization gap. Then unlock privately
and wait for automatic recovery without tapping Connect. The monitor
allows 150 seconds for loss and 420 seconds after confirmed loss.

Apply the Step 24 recovery and cleanup criteria. A Connected indicator
alone cannot establish service resolution, MAP and MNS readiness or a
stable rescan. On incomplete results stop, check teardown and use
`bash tools/m3-link-check.bash` for passive cache checks. When emitted,
`monitor_stop` identifies the failed guard without raw diagnostics.
The physical monitor requires a boolean permission flag. Missing or
malformed flags stop as `status_or_scope`. Only a true flag can produce
`monitor_stop=permission_required`. When available, `denial_stage` reports
one of `blocked`, `handshake`, `navigation`, `notifications` or `listing`.
The stage is also available to trusted administrative clients in normal
unlocked v2 status for the selected phone. `services_at_stop` is
the cache sample taken before that status request. Neither observation
establishes phone unlock timing or the cause of a refusal.

On `monitor_stop=permission_required`, preserve the stop even if the
phone subsequently unlocks. Use `bash tools/m3-preflight.bash` to check
`daemon=stopped` and `validation_storage=absent` separately from its
clean-tree requirement. Verify the local MNS advertisement is absent
with the link check. Coordinate any manual reconnection separately. After service resolution,
an authorized fresh `--live-inbox` check can establish assisted readiness
only. See the [hardware record](../research/hardware.md#m3-iphone-restart).

## 27 · Linux suspend and resume

Apply the Step 19 privacy safeguards and Step 24 receive-only checks.
Obtain authorization for host suspend. Save work first. Use normal
suspend to RAM only. Avoid hibernation, hybrid sleep and shutdown.
The monitor never suspends the host or changes power settings.

Run `bash tools/m3-daemon-check.bash --live-suspend`. Wait for
`physical_baseline=ready`, then ask the operator to suspend Linux within
150 seconds. Give the wake instructions before sleep since the local
agent may be suspended too. After about 30 seconds asleep, wake normally
and unlock the desktop privately. Leave the phone and Bluetooth alone.

Require a rise of at least five seconds in BOOTTIME relative to MONOTONIC,
a sampled post-resume gap and a newer session with MAP, MNS and a stable
rescan. The monitor allows 420 awake seconds after detecting resume.
A continuous cached connection does not prove that the old session survived.
A gap that clears between samples can leave the check inconclusive.
Apply Step 24 teardown checks. On any interruption check cleanup before
further work and never automatically repeat the live test.

## 28 · Adapter power cycle

Obtain authorization to switch off the local Bluetooth adapter. Apply
the Step 19 privacy safeguards and Step 24 physical recovery criteria.
Use `bash tools/m3-link-check.bash` to check the cached link and other
connections. Keep independent input available. The test can interrupt
Bluetooth peripherals. Run `bash tools/m3-daemon-check.bash --live-adapter`
only when authorized. This wrapper alone controls adapter power.

After the baseline, require one powered adapter, no discovery and no
other connected devices. Schedule an independent transient user timer to
restore power after 20 seconds. Recheck the adapter and phone before one
power-off request. Verify power loss and disconnection, then power return.
On failure during the cycle the wrapper also requests power on directly.
Check power independently after teardown. The timer depends on a working
user manager and BlueZ. If needed restore power manually, preserving the
pairing. Never repeat a failed run automatically.

Allow 420 seconds after power returns for automatic recovery. Require
a sampled gap, a newer session, restored profiles, stable rescan and
clean teardown. A cache-only readiness check may still report unresolved
services even when the profile checks pass.

## 29 · BlueZ restart

Apply the same admission, privacy and recovery checks as Step 28. A
service restart affects the whole machine. Confirm no other Bluetooth
clients depend on it. The optional `bash tools/m3-bluez-check.bash`
checks noninteractive authorization without restarting anything. An
unknown result may reflect policy restrictions on querying details.

Run `bash tools/m3-daemon-check.bash --live-bluez` with authorization.
After sync the wrapper tries one noninteractive system service restart.
Only on `bluez_restart=operator_required` may the operator run
`sudo systemctl try-restart bluetooth.service` once in a private terminal
within 180 seconds. Never pass credentials to Tuxt. Require a changed
BlueZ bus owner and the same saved phone before monitoring recovery.
A service restart alone does not prove a fresh profile session.

## 30 · One connection with sharing disabled

Obtain operator consent for one connection with Show Notifications off
and one separate receive-only recovery check after restoration. The phone
may still allow private Inbox retrieval. Keep Bluetooth on. After the
operator confirms the switch is off, run
`bash tools/m3-daemon-check.bash --live-denial` once. This uses the
single-attempt receive-only policy with no recovery worker. Distinguish
a classified denial from an offline transport or continued access.
Require pause and cleanup. Restore Show Notifications even if the test
fails. Verify teardown before running the authorized fresh
`--live-inbox` check. Never infer automatic resumption from this step.

## 31 · Controlled individual submission

Run `python3 -I -B tests/m3_send_check.py` with synthetic inputs, then
`bash tools/m3-send-check.bash --rehearse` for an isolated paused route
with only Unix sockets. Neither test establishes delivery.
Run the rehearsal after the desktop and package tests exit. It checks
for any same-user `tuxtd`, including disposable test daemons. Do not
stop a personal daemon as part of this check.

Obtain fresh approval for **one** real attempt with the intended phone,
one consenting individual recipient and temporary Inbox synchronization.
Use a private, unrecorded terminal with the reviewed binaries, no other
daemon and only the intended paired MAP phone. Verify the destination
independently. The phone chooses the service and fallback may incur fees.
If fallback is unacceptable, stop before connecting.

1. Only after approval, run `bash tools/m3-send-check.bash --one-send`
   once. The normal daemon uses a fresh disposable encrypted store and
   keyring. It can reconnect. No existing queue should be present.
2. Enter the international number with leading plus or email twice,
   then one unique, neutral line. Inputs are hidden. Never put these
   values in command arguments, reports or chat.
3. Type `CONNECT` to allow synchronization. The helper verifies the
   selected route, revision, profiles, completed scan and empty outbox.
   Type `SEND ONCE` only to confirm the approved attempt. Enter cancels.
   The helper rechecks the route before one immediate submission over
   stdin, requests pause and checks the scoped receipt without resending.
4. Report only submission outcome, cleanup result and independent
   recipient observations of service, fallback if known and copy count.
   Acceptance alone cannot establish delivery. Do not request a reply.
   A missing result, interruption or inconsistent evidence means stop.
   Never rerun to resolve uncertainty. The temporary receipt is lost
   when the store is removed. Confirm cleanup privately after interruption.
   Each additional send, reply, retry or queue entry needs separate approval.
