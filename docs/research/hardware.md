# Hardware validation plan

[Roadmap](../roadmap.md) · [Research background](prior-art.md)

**[M0 passed](m0.md) on one setup.** SMS and email-addressed iMessage passed reconnect. RCS passed an individual exchange with delayed retrieval. See the [probe walkthrough](../../tools/probe/README.md). No device combination is certified. Copy the record below for each run. Label observations by OS build, adapter and carrier. Repeat after major iOS or Bluetooth stack changes.

## M4 evidence scope

The [permission guidance candidate](../development/m4.md#classic-candidate-verification)
now has [ordinary installed reception evidence](#m4-ordinary-installed-reception). The earlier first pairing reached a bond at
87 seconds and refusal at 88 seconds. Its separate successful profile check
used the existing bond. Neither measures a first launch to composer.
Preserve both working bonds. No unpaired fixture was authorized for this candidate.

The following observations cover development builds on one existing
bond. The final review added daemon-side approval checks for the exact
queued item and suppressed conflicting contact names. Those changes were
verified with synthetic fixtures only. The following recovery checks
used the reviewed M4 development build and a disposable encrypted store.

## M4 Orca and keyboard check

On 2026-12-19 the operator tested a build based on 8518226 with local
accessibility changes. GNOME Orca 51.2, Speech Dispatcher 0.12.1 and
eSpeak NG 1.52 ran from verified Arch packages on a private accessibility
bus. Both windows used synthetic data. No host reader settings, history,
Bluetooth service or real phone were involved.

- In the demo, F8 spoke the draft, conversation and synthetic destination.
  Enter inserted a newline. Ctrl+F, Tab and Space identified the search
  field, result and read-only explanation. The group had no editor.
  Both lines survived switching back. Shift+Tab and Tab moved visible
  focus and returned to the draft with usable speech.
- In a separate window using production GTK status widgets and a simulated
  SDK session, the operator heard Connected, Offline with a history gap
  warning, then Connected again. Queued, Accepted by phone and Unknown
  outcome with the do-not-resend warning were clear. These were displayed
  examples. The fixture counted zero submissions.

Separately, headless testing detected missing status speech and a race
when Enter preceded search results. Window announcements and waiting for
matching results passed repeat synthetic checks. This covers the tested
flows on one desktop. It does not establish screen reader coverage of
pairing, every dialog, real phone events or other desktop environments.

## M4 automatic reconnect

On 2026-12-19 the operator disconnected just the existing bond from
the phone and confirmed the link returned without manual intervention.
The [daemon runner](../../tools/m3-daemon-check.bash) observed a sync
gap. BlueZ still reported unresolved services. After the secure stream
grace period, Tuxt attempted direct MAP discovery, restored MAP and MNS
automatically and cleared the gap. The rescan preserved the local inbox
identities, sequence and device revision. Two clients agreed. The daemon
finished paused with an empty outbox and removed the temporary history.
No new arrival during the gap was tested.

## M4 phone reboot

On 2026-12-19 the operator restarted the phone after the initial scan.
The monitor confirmed a sync gap and physical disconnection. The operator
unlocked the phone without manually reconnecting. The link returned,
Tuxt observed the secure stream grace period and attempted direct MAP
discovery. BlueZ still reported unresolved services at rescan. A new
session restored MAP and MNS automatically and cleared the gap with
unchanged inbox identities, sequence and device revision. Both clients
agreed. The daemon finished paused with an empty outbox and temporary
storage was removed. This result covers one existing bond.

## M4 adapter power cycle

On 2026-12-19 the runner established both profiles and a matched scan
before cycling the sole adapter. It scheduled independent power restoration,
confirmed power loss and a sync gap, then confirmed power returned.
The operator reported no manual reconnection. After the secure stream
grace period Tuxt attempted direct MAP discovery. Both profiles recovered
in a new session while BlueZ still reported unresolved services. The rescan
cleared the gap with stable inbox identities, sequence and selection.
Two clients agreed, teardown finished paused with an empty outbox and
temporary storage was removed. A separate passive check confirmed power,
the connected bond and removal of the local MNS advertisement. The
cache-only readiness check still reported unresolved services.

## M4 BlueZ restart

On 2026-12-19 the operator restarted the system Bluetooth service once
after the disposable daemon established its baseline. The monitor verified
a new BlueZ bus owner and observed a sync gap. The link returned and the
service cache changed from unresolved to resolved. A new session restored
MAP and MNS automatically and cleared the gap. The rescan preserved inbox
identities, sequence and selection revision. Both clients agreed. The
daemon stopped paused with an empty outbox and removed temporary storage.
An independent cache check confirmed the powered adapter, connected bond,
resolved services and absence of the local MNS advertisement.

## M4 daemon restarts

The restart checks require resolved services. After the automatic reconnect
check above, the operator manually cycled the existing connection to meet
this separate precondition. On 2026-12-19 the initial scan and scheduled
poll agreed. The runner killed only its disposable daemon, leaving the
encrypted store and stale socket in place. The replacement reopened
unpaused and automatically recovered MAP and MNS with no sync gap.
The inbox identities, sequence and selection revision stayed unchanged.
Two clients agreed, the outbox was empty and paused cleanup passed.
This exercised daemon recovery with the private keyring available.
Installed service supervision and an open GUI were outside the check.

In a separate clean restart, the daemon paused after its first scan
and stopped gracefully. The encrypted store reopened paused with the
same selection and inbox. An explicit second connection restored both
profiles and cleared the gap without changing the inbox identities or
sequence. Both clients agreed and teardown verified a paused daemon,
empty outbox and removal of the temporary store.

## M4 device selection and keyring loss

On 2026-12-19 two further receive-only sessions passed on the same
bond. In the first, switching to a synthetic offline device exposed an
empty history. Both switches advanced the selection revision and denied
stale outbox reads. Switching back restored the original inbox identities
while paused. Only one physical phone connected.

In the second, the runner verified an empty outbox before stopping its
private Secret Service. The daemon masked selection and sequence data,
denied device and outbox reads and removed the MNS registration while
still running. No unlock or reconnect followed. Both sessions removed
their temporary stores. The desktop keyring stayed untouched.

## M4 message sharing

On 2026-12-19 the active session completed a scheduled poll without a
sync gap. The operator could not confirm whether Show Notifications
was off at that instant. This first run was inconclusive.
After the operator confirmed the switch was on, a fresh
explicit receive-only connection restored MAP and MNS and synced without
a gap. Both disposable sessions ended paused with empty outboxes and
removed their temporary stores.

In a separate run the operator confirmed Show Notifications was off
before a single connection attempt. Tuxt classified a permission denial
during the handshake. The sequence did not advance. After the operator
restored sharing, a new explicit connection in a fresh store synced
successfully with both profiles and no gap. Both sessions finished paused
with empty outboxes and verified cleanup. This did not test automatic
resumption or persistence of the denial across a restart.

During a subsequent timed check the operator confirmed Show Notifications
was off before the monitor finished and kept it off until teardown.
The monitor observed MNS callback loss, then MAP transport closure
with a sync gap. The active session did not report an explicit denial.
Transport closure alone cannot identify the cause. After the operator
restored sharing, a fresh explicit connection established both profiles
and synced without a gap. Both sessions ended paused with an empty
outbox and removed their temporary stores.

## M4 installed GUI during service restart

On 2026-12-19 the desktop operator installed matching Arch packages
0.1.0-4 built from ea4b9eb. The [restart runner](../../tools/m4-restart.bash)
first passed a headless rehearsal with debug binaries. The visible check
used the installed binaries and a temporary copy of the installed user
unit. It retained the packaged daemon command, limited sockets to Unix
and used a private bus, disposable keyring, synthetic device and local
draft. It left the ordinary login service alone.

After the first GUI edit saved, systemd restarted the test daemon.
The daemon PID changed and the GUI process stayed open. The CLI
verified the same draft and revision. The window showed Service
unavailable. One manual Refresh restored the list. The operator reopened
the draft, confirmed the first edit and saved another. After window
closure the CLI verified changed text and a newer revision. The device
remained paused with an empty outbox. Temporary cleanup passed. After
package removal the binaries and unit were absent and no test unit
remained loaded.
This check did not exercise unsaved edits, a connected phone or automatic
GUI recovery.

### Automatic recovery regression checks

After the fix, a headless Sway rehearsal with debug binaries restarted
the isolated systemd unit and verified a second saved edit in the same
GUI process without Refresh or conversation selection. A separate AT-SPI
test observed the private view disappear during an extended outage and
return with the same saved draft and unchanged draft revision. Changing
the device during a second outage prevented restoration of the old view.
The GTK socket fixture retained an unresolved receipt across an outage
without another submission. These checks used synthetic data.

### Installed automatic recovery retest

On 2026-12-19 all three Arch packages were rebuilt from bc86b27, which
has the same application and packaging code as the fix in 80dcdd4.
The original and rebuilt packages shared version 0.1.0-4. All three
installed executables matched the binaries extracted from the fresh
archives byte for byte. The extracted binaries
also passed the separate headless AT-SPI outage and device switch checks.

On the physical desktop, the operator edited the synthetic draft once.
The private systemd unit restarted with a new daemon PID. The same GUI
process stayed open and the saved draft and revision matched. The operator
confirmed the same thread and first edit were visible without Refresh
or reselection, then used F8 to make a second edit. After the window
closed the CLI verified changed text and a newer draft revision. The
device remained paused with an empty outbox. Temporary cleanup passed.
After removal, no Tuxt package, running process or test unit remained.
Bluetooth was blocked. The normal login service and personal history
were outside this test.

## M4 isolated launch with an existing bond

On Omarchy, the isolated first-launch runner used debug binaries built
from `bcab0e94c8ffdfff39560896b76fc5c065e505f8`. The ordinary service
was paused with an empty outbox and temporarily stopped. Multiple paired
MAP devices were cached. The adapter was powered, idle and had no competing
MNS advertisement. The disposable desktop preflight passed.

The monitor observed selection at 10 seconds, paired status at 15 seconds,
MAP, MNS and inbox scan completion at 16 seconds and simultaneous profile
readiness at 17 seconds. The operator reported an existing bond or no fresh
comparison. Selection preceded the full 20-second inquiry required by
Scan nearby. Paired status alone does not establish a new pairing.

The operator described a quick, responsive UI. No separate composer time
was measured. Window exit at 46 seconds is not that measurement. No fresh
comparison, permission guidance, new-agent cleanup or first-time target
was verified. The runner confirmed pause, an empty outbox and cleanup.
No MNS advertisement remained. The ordinary service was restored paused
with no active message profiles, no outstanding work and login startup
disabled. No send, queue entry, contact import, retry or bond removal
was performed.

## M4 ordinary installed reception

On 2026-12-19 PST, an authorized existing-bond check used the ordinary
Omarchy login, user manager, desktop bus and all three Arch 0.1.0-4
packages built from `e170e9aa46ab77dcdc94b242ec76e544eddb3a17`.
The installed executables, unit, launcher and activation file matched the
verified archives. The manager saw the packaged unit without requiring
a manual reload. The encrypted pre-migration backup matched before startup.
An offline review found no outstanding work and Private previews. The
service opened the older store, migrated it and kept the route paused.

Multiple cached candidates required private verification. BlueZ resolved
the chosen bond. One explicit connection passed secure MAP, MNS and a
completed scan. The operator confirmed the selected phone and Private mode,
then closed Classic. With the service still running, one separately
authorized inbound direct message advanced the store sequence exactly
once. The latest page contained one new direct item after 22 seconds.

The operator saw exactly one generic alert and missed the click. The
alert did not remain in desktop notification history. This candidate
requested transient delivery in every mode. Live click routing and
stale activation remain unverified. Do not repeat the incoming message.

The runner paused the route and checked the empty outbox. An independent
status check confirmed the disconnected profiles, unlocked history,
no contact refresh and no service restart. Login startup remained disabled.
The installed CLI found the latest direct item exactly once by private
sender search with both profiles offline. No send, queue entry, pairing
or retry was performed.

## M4 generic notification retention

On 2026-12-19 PST, after the missed live click, commit
`0e84050337feb7b68e610a7f5714bc370596a103` stopped requesting transient
delivery for Private mode. On Omarchy, `bash tools/m4-routing.bash --history`
used the updated daemon test binary, synthetic conversation data, isolated
activation and the real notification server. The operator confirmed one
generic Tuxt entry remained in system history after popup expiry. No phone
or real message was used. This does not establish activation from history.

The locked workspace passed 266 tests with three ignored. Formatting,
strict Clippy, debug builds, isolated alert and routing rehearsals and
offline Arch packaging with strict attribution passed. The rebuilt CLI
and GUI executables matched the earlier candidate. The updated daemon
was not installed during the synthetic check. The ordinary service test above remains evidence for
the earlier build only.

## M4 live installed notification activation

On 2026-12-19 PST the operator replaced the three Arch 0.1.0-4 packages
on Omarchy. The installed executables matched the pinned archives from
`0e84050337feb7b68e610a7f5714bc370596a103`. The user service started
paused with an empty outbox and Private previews. The [installed monitor](../../tools/m4-installed-receive.bash)
at `566442f` privately verified the existing bond. BlueZ resolution,
secure MAP, MNS and a completed inbox scan passed. The operator confirmed
selection and privacy, then closed Classic.

One separately authorized incoming message advanced the sequence once.
The latest page had one new direct item. The operator clicked one generic
popup and confirmed that the correct conversation opened without manual
selection. The monitor observed launch and the GUI still open after
22 seconds. The operator noticed a delay between window display and
conversation display. No physical latency measurement was taken.

After pause the installed CLI found the latest item once in offline search.
The operator reopened Classic normally and confirmed no stale navigation.
History retained generic alerts without sender or message details. The
service stayed active with no restart, login startup disabled, profiles
disconnected and outbox empty. No outbound submission, queue entry,
contact import, pairing or retry occurred. No repeat is authorized.

## M4 live notification launch speed

On 2026-12-19 PST the installed Classic client on Omarchy was updated
to `0c550dd4af182ed366c3d6f223176348abdc19b8` using the
[GUI-only procedure](../development/desktop.md#installed-latency-check)
at `fb21e17`. All three installed executables matched the release build.
The unchanged daemon and CLI needed no replacement. The ordinary user
service remained running. The starting route was paused with an empty
outbox. The operator verified the intended paired phone privately.
BlueZ resolution, secure MAP, MNS and a complete scan passed.

The operator confirmed Private previews and closed Classic. One separately
authorized direct message arrived. The monitor observed the GUI launch,
one new direct item and one sequence increment after 22 seconds. The
operator clicked the fresh generic alert and reported that the correct
conversation opened automatically with no noticeable delay after the
window appeared. This is a qualitative observation from one live run.
The [synthetic timings](../development/desktop.md#opening-a-conversation-promptly)
measure a different interval.

The GUI remained open at closeout. The monitor paused the route and
verified an empty outbox. The installed CLI found the latest item once
in offline search. MAP and MNS were disconnected, service restarts were
zero and login startup remained disabled. No send, queue entry, contact
import, pairing or retry occurred. No repeat is authorized.

## M4 installed notification routing

On 2026-12-19 a [routing rehearsal](../../tools/m4-routing.bash) on
headless Sway passed after wtype supplied a virtual keyboard for GTK
focus. On the physical desktop the first alert timed out without a
confirmed click. On a separately approved attempt the operator clicked
the generic Private alert and verified that the installed GUI opened the
intended conversation. The daemon test also verified that the GUI
consumed the activation and reported that thread active at the correct
device revision.

The desktop notification server and packaged GTK binary were real.
A private D-Bus session launched the GUI using the installed activation
file. The daemon test supplied two synthetic conversations and a
notification action with a fake phone. No physical message, normal
login service or desktop notification history was tested. After removal
the packages, launcher and service were absent and no Tuxt process remained.

## M4 installed notification privacy

On 2026-12-19 the [routing runner](../../tools/m4-routing.bash) passed
isolated click, Private and locked full-preview rehearsals. The physical
desktop checks used the rebuilt 0.1.0-4 installed GUI on a private
activation bus, a test daemon with synthetic threads and the real
Omarchy notification server. The GUI reported the intended thread active
before each test. The harness invoked the production notification
function directly, independent of live receipt and focus suppression.

- Unlocked, the operator saw one generic Private popup and no new Tuxt
  history entry after expiry.
- With full previews requested, the compositor confirmed lock before
  and after submission. The daemon submitted a generic alert without
  loading content. The operator saw no Tuxt alert while locked, no delayed
  popup after unlock and no new Tuxt history entry.

The operator inspected history privately. This covers the locked fallback
including an unavailable screensaver API. It does not establish that a
previously disclosed preview can be recalled. All three packages were
removed. No test processes, temporary runtime directories, launcher or
service file remained.

## M4 private desktop with synthetic data

On 2026-12-19 the operator used [the demo launcher](../../tools/m4-desktop.bash)
and confirmed F8 composer focus, multiline entry with Enter, IME input and
preservation of both lines through narrow and wide resizing. This check
used synthetic conversations without a daemon or phone.

The larger-text demo passed keyboard traversal, draft and focus retention
across temporary palette changes, and the read-only group check. The
installed theme was unchanged. A second run with a longer synthetic
thread confirmed the top visible line, multiline draft and typing focus
survived the swap.

The [synthetic alert runner](../../tools/m4-alert.bash) passed a private
bus rehearsal. On the real desktop, clicking the generic notification
activated a private application stub and the pending selection was
consumed once. An initial lock check timed out before notification.
With the Omarchy compositor lock confirmed before and after the call,
the full preview path submitted a generic alert without loading content.
The operator saw no Tuxt alert while locked. This covers conservative
fallback, including an unavailable screensaver service. Real phone notification routing into an installed GUI remains a separate check.
See the later [installed history check](#m4-installed-notification-privacy).

With separate explicit authorization, the operator queued and cancelled
one generated draft on an isolated desktop using the real GUI and daemon.
The runner observed queued then cancelled and verified a paused empty
outbox after exit. Bluetooth sockets and the system bus were unavailable.
No phone dispatch or reconnect was exercised by this cancellation check.

## M4 installed Omarchy themes

On 2026-12-19 the same synthetic preview window followed Tokyo Night →
Lupine → Tokyo Night on the physical desktop in automatic mode. The
operator confirmed readable text, controls and caret, the same selected
thread and top visible line, and continued typing in the multiline draft
without refocusing after each switch. The wallpaper stayed unchanged.
The original link, image contents, dark palette and GTK dark preference
were verified after restoration. Omarchy reported browser and boot splash
warnings on the light switch. Those surfaces are outside the Tuxt check.
No daemon, phone or personal history was involved.

For a repeat, run `bash tools/m4-theme-cycle.bash --rehearse` first.
The fixture uses temporary files only. With fresh desktop-wide consent,
start `TUXT_THEME=auto bash tools/m4-desktop.bash`, prepare a scrolled
thread and draft, then run `bash tools/m4-theme-cycle.bash --live` in a
separate terminal. This requires stock Tokyo Night and a matching packaged
wallpaper. The runner pins the identical image while Omarchy replaces the
theme directory. Leave theme and wallpaper settings alone during the check.
Press Enter in the terminal to restore, or wait five minutes. Verify both
directions before closing the demo. If a remembered wallpaper choice changes
during the wait, the runner preserves the edit and reports
`preferences=changed backup=retained` with exit status 3. Inspect the original
choice privately in the run's `~/.local/state/omarchy/.tuxt-theme.*` directory
before deciding whether to restore it.

## M4 shared contacts on the existing bond

Two separately authorized receive-only sessions each allowed one
phone-only refresh. PBAP completed in the first run but the operator
saw an access error. The exact cause remains unknown. After disabling
repeat clicks and fixing stale headers, the second run completed
without an error and confirmed a nonempty disposable contact cache.
The operator could not verify the expected names or search results for
a phone thread and an email thread. Both sessions finished paused.

The follow-up implementation removes common formatting separators from
explicit international contact numbers and adds a separate opt-in email
refresh. Synthetic tests cover the selector, filtering unsolicited fields,
contact display, stale revisions and replacing cached email entries.

A third separately authorized disposable run used one email-inclusive
refresh. The runner verified connection, PBAP completion and cached email
entries. The operator confirmed the correct name and successful name
search separately for an international telephone thread and an email
thread. The session finished paused with an empty outbox and the temporary
store was removed. The first access error was not reproduced.

## M4 immediate submission on the existing bond

The local M4 working tree based on `c8eab37` passed the passive check
and an authorized disposable connection. The operator verified a direct
destination and a saved draft before explicitly authorizing one immediate
GUI submission. The [runner](../../tools/m4-compose.bash) observed an
accepted record and verified a paused empty outbox on exit. The operator
identified iMessage and reported one matching copy at the consenting recipient. No retry, reply or delayed submission was
authorized in this session. This result covers one route only. The later
Enter shortcut and reopened draft changes were tested separately.

## M4 delayed submission after GUI exit

On 2026-12-19 the operator used the local M4 build on the existing bond.
The operator separately approved a fresh offline draft session, one queue
entry and finally one connection and dispatch. The operator reviewed the
sole queued item privately and closed GTK. The runner confirmed a paused,
unheld entry, waited for explicit release and rechecked the bond, daemon
and unchanged item. One CLI connection triggered the daemon's normal queue
dispatch routine. The runner observed an accepted record, paused the
session and verified an empty outbox before cleanup. The operator reported
iMessage and one matching copy at the consenting recipient. No retry or reply
was attempted. This covers explicit resume after GUI exit. Automatic
reconnection and restart were outside this physical session.

## M4 background receipt and offline search

On 2026-12-19 a separate authorized run on the existing bond used the
M4 binaries at `c8eab37` and the local `--background` extension of
[the disposable runner](../../tools/m4-receive.bash). The ordinary daemon
was stopped. The validation session synchronized, registered MNS and
remained connected after the operator closed the GUI. Only then was a
consenting sender cued for one explicitly authorized incoming message.
The operator confirmed phone receipt. The runner observed a later commit
and a changed inbound identity set matching the daemon observations.
It paused the session before reopening the GUI. The operator confirmed
one matching copy and working search offline. The runner verified the
paused scope again after the offline window closed and exited cleanly.

This establishes background receipt on one bond. It does not distinguish
a live event from a scheduled scan. The validation daemon suppresses
desktop alerts. It cannot establish notification activation, lock-screen
privacy or outbound behavior. No local submission, queue entry, manual
reply or retry was authorized or attempted.

## M4 Classic receive-only check

On 2026-12-19 the M4 working tree based on the M3 merge passed one
authorized receive-only session using [the disposable runner](../../tools/m4-receive.bash).
The existing paired phone was initially disconnected. After the operator
reconnected it, the passive gate passed. The operator explicitly connected
from the private GTK window. MAP and MNS became active and the daemon
reported no gap in its scan window. The operator confirmed the conversation
list, opening a thread and narrow Back navigation. Both profiles remained
active immediately after the GUI exited. The runner paused the session,
verified that the observed inbound identities matched the disposable store
and removed it. No pairing, queue admission, reply or submission was attempted.

This checks one existing bond with automatic recovery disabled. No new
message after exit was required. A separate test phone was unavailable for
timed first pairing. Later keyboard and presentation changes received
isolated tests only. See [M4 evidence](../development/m4.md#checkpoint-evidence-and-remaining-gates)
for the separate software checks.

## M3 CLI preview compatibility summary

These results apply to one existing Linux and stock iPhone pairing on
development builds based on `53d24bb` and `d51a5d4`. Recovery fixes landed between
runs. The table describes observations across those builds. It does
not certify a release, carrier, iOS version or adapter.

| Capability | Observed result | Limits |
| --- | --- | --- |
| [Individual messaging](#m3-controlled-individual-submission) | One iMessage and one SMS, each observed once at the controlled destination | The phone chooses the service. RCS, fallback, replies and uncertain submissions lack M3 delivery evidence. |
| [Tuxt SDP](#m3-receive-only-check-with-tuxt-sdp) | Step 33 synchronized over MAP and MNS after manual reconnection | Receive-only, before the final parser and durable pause fixes. No live rerun on the final tree. |
| [Inbox](#m3-encrypted-restart-and-repeat-scan) | MAP and MNS worked and repeated scans retained local identities | A clear sync gap covers the scanned window only. Do not assume complete history. |
| [Recovery](#m3-physical-link-recovery) | Rescans succeeded after link loss, phone restart with unlock, Linux suspend, adapter power cycle and managed BlueZ restart | Some baselines needed manual reconnection. BlueZ sometimes reported unresolved services even during successful scans. See the failed attempts below. |
| [Sharing](#m3-sharing-disabled-before-connection) | MAP refused a new connection with sharing off. A fresh session succeeded after restoration. | Mid-session revocation behaved differently. Automatic resumption after denial is unverified. |
| [Selection](#m3-poll-crash-recovery-selection-and-key-loss) | Switching to a synthetic second route paused access and rejected stale reads | Two physical phones and queue isolation on real hardware remain untested. |

[Offline tests](../development/m3-checkpoints.md#local-exit-review-after-d51a5d4)
cover interruption during submission, held queues and detected groups.
Keep detected groups read-only. The [remaining validation matrix](#m3-cli-preview--remaining-validation)
lists the outstanding live checks.

## Setup

Use a stock iPhone, a Linux Bluetooth adapter and controlled recipient devices. Arrange a known SMS conversation, an iMessage conversation and an RCS-capable conversation with service enabled. Confirm routes on the phones where possible. Record fallback separately. Avoid actual personal chats and use non-sensitive unique text markers.

1. Record versions, Linux adapter, phone lock state, preview policy, permission state and other connected accessories. Pair with code confirmation. Record SDP services without publishing device addresses.
2. Probe MAP with sharing off, then enable Show Notifications if required. Reconnect. List folders and record the number and age range of visible messages. Retrieve a known test message. Test Sent independently.
3. For each route, submit a unique marker from Linux and verify the text, actual service, thread and recipient at the receiving device. Reply from that device. Compare MNS events, MAP retrieval and optional ANCS hints.
4. Repeat while locked and after disconnecting and reconnecting. Send from the iPhone while connected and while disconnected. Record what was missed, duplicated or subsequently retrieved.
5. Repeat with contact sharing off and on. Test BLE separately. Disable Linux IP networking for the default-path check while leaving the phone's normal connectivity available.

## M3 diagnostic observations · one existing bond

The operator used the same stock iPhone as M2 with Show Notifications
enabled. These were standalone probes on the M3 checkout at `53d24bb`
with local Bash wrappers. Lock state was operator-reported. The probes
did not run the M3 daemon, fetch message bodies or submit messages.

| Steps | Observations |
| --- | --- |
| 1–5 | Desktop and Bluetooth prerequisites checked. The paired device was connected. Service resolution was initially incomplete and later observed ready. Secure MAP folder navigation succeeded. |
| 6–10 | Inbox size request, bounded listing, overlap and two-session sample comparison passed. Temporary MNS registration, secure callback and unregistration succeeded. |
| 11–12 | Following a lock and wait, folder navigation, temporary MNS callback and the four metadata checks passed. |
| 13 | A manual disconnect and reconnect were observed against the same cached device. The bond persisted, services resolved and secure folder navigation and temporary MNS callback succeeded. |
| 14–16 | Locked again after reconnect, three passive samples showed a stable connection. Inbox → Outbox → Inbox navigation, MNS round trip and all four metadata checks passed. Sessions closed and no local MNS advertisement remained. |

Each identity check compared a bounded pair of entries across two sessions
within that run. No sample was retained to compare across the physical
disconnect. A callback confirms the connection handshake. It does not
establish incoming event delivery, history completeness, durable identity,
deduplication or automatic recovery. No carrier or wider compatibility
claim follows.

## M3 receive-only daemon

One explicitly authorized [Step 19B](../development/m3-daemon-validation.md)
run used the existing bond, a disposable SQLCipher database and private
Secret Service. The checkout was based on `53d24bb` with local validation
changes. An offline rehearsal verified the test unit's zero swap limit.
The live wrapper also verified the limit and restrictions on IP sockets
before accessing BlueZ.

The restricted daemon established MAP and MNS. The scan gap cleared and
the committed change sequence advanced. Two CLI clients agreed at the
paused checks. The disposable outbox was empty before and after the run.
Pause and temporary cleanup succeeded. The same cached device remained
connected and the local MNS advertisement was absent after teardown.
No send, queue operation or contact refresh was requested.

This does not establish complete history, event delivery, durable identity
across reconnects or normal daemon recovery. No private rows were inspected
by the operator workflow. The disposable store was removed.

## M3 encrypted restart and repeat scan

Step 20 passed on the same existing bond in a new disposable environment
based on `53d24bb` with local validation changes. Two explicit MAP and MNS
sessions were separated by pause, clean shutdown and daemon restart.
The first scan advanced the committed sequence. Before reconnecting,
the encrypted store reopened paused with the same selection revision,
local ID set and sequence. The second scan processed the same nonempty
set of local IDs without advancing the sequence. Both scan gaps cleared.
Two clients agreed at the paused checkpoints and the scoped outbox stayed
empty. Temporary MNS and store cleanup passed. No messages were submitted
or queued.

This validates deduplication for the observations processed on this run.
It does not establish complete history, independent notification delivery,
a physical link interruption or automatic reconnect. The disposable
Secret Service remained running across the daemon restart. No private
comparison values were retained.

## M3 poll, crash recovery, selection and key loss

The following authorized runs used one existing bond on the M3 checkout
based on `53d24bb` with local validation changes. Each run used fresh
temporary encrypted storage and an isolated Secret Service. Sending,
queue admission, pairing, contact refresh and integrations were disabled.
The [operator workflow](../development/m3-daemon-validation.md#21--scheduled-poll-and-crash-recovery)
describes the restrictions. No private identifiers or comparison values
were retained.

| Step | Live result | Limit |
| --- | --- | --- |
| 21 · Scheduled poll and daemon interruption | A timer-driven scan completed with a clear gap and unchanged local ID set and sequence. After an abrupt stop, the replacement daemon reopened unpaused, replaced its stale socket and recovered MAP and MNS without another CLI connect. Reprocessed IDs and sequence agreed. Final pause and cleanup passed. | The phone link stayed up. The isolated supervisor ran one production recovery tick with no dispatcher. No physical outage, sustained backoff or missed incoming event was induced. |
| 22 · Selection | Switched directly from a live phone to an offline synthetic route. The latter was paused with empty history and outbox. The MNS advertisement disappeared. Stale outbox reads failed in both directions. Returning restored the original local IDs and sequence while paused. | One real phone and one synthetic locator. No queued actions or second radio were exercised. |
| 23 · Loss of Secret Service | After live synchronization the disposable keyring exited. Status reported locked, device and outbox access were denied twice, and the local MNS advertisement disappeared before daemon shutdown. Cleanup passed. | Simulated keyring failure with a real Bluetooth session. No desktop lock or phone permission change was attempted. |

## M3 physical link recovery

[Step 24](../development/m3-daemon-validation.md#24--physical-link-recovery)
passed once on the same stock iPhone and existing bond with local changes
based on `53d24bb`. Initial receive-only sync produced a nonempty set of
committed observations. BlueZ reported two consecutive disconnected samples
and the running daemon exposed a synchronization gap. The operator restored
the Bluetooth link using the existing pairing. The same daemon's recovery
loop established a new MAP session and MNS callback without a second CLI
connect. The gap cleared and the new session reprocessed the original set
of local IDs without advancing the committed sequence.

Two clients agreed at the paused checks. The disposable outbox was empty,
the temporary MNS advertisement disappeared and cleanup completed. The
dispatcher was disabled. No messages were submitted or queued. This tests
automatic profile recovery after manual link restoration on one setup.
It does not establish automatic physical reconnection, delivery of messages
during the gap, or compatibility with other configurations.

## M3 sharing revocation and recovery

[Step 25](../development/m3-daemon-validation.md#25--sharing-revocation-and-recovery)
ran on the existing bond with two isolated receive-only environments.
After a successful baseline scan, the operator disabled Show Notifications.
The active MNS callback closed. At the next Inbox check the daemon reported
MAP offline and a synchronization gap. It did not report an explicit
permission denial. The wrapper paused and closed the first session.
Automatic reconnect was disabled. No new session was attempted while
sharing was off.

After the operator re-enabled sharing, a fresh connection established MAP
and MNS, cleared the scan gap and advanced the new store's sequence. Both
runs passed the two-client, empty outbox, pause and cleanup checks. No
messages were submitted or queued. These results establish profile loss
and recovery on this setup. They do not verify permission-specific pause,
denial of a new connection while sharing is off or automatic resumption.

## M3 iPhone restart

The isolated receive-only daemon established MAP and MNS, synchronized
the Inbox and confirmed an empty outbox before the phone restarted.
The monitor observed link loss and a synchronization gap, then exited
early without identifying the failed guard. After unlock both sides
reported a connection without manual intervention. Repeated passive
BlueZ checks showed the bond intact and services unresolved. No test
daemon, disposable directory or local MNS advertisement remained.
Automatic profile recovery and stable resynchronization remain unverified.
The later synthetic checks of monitor stop reasons cannot identify the
cause of the hardware result.

After an operator-assisted disconnect and reconnect, passive checks
confirmed the saved bond and resolved services. A fresh isolated daemon
established MAP and MNS, advanced the synchronization sequence and
reported no gap. Two clients agreed, the outbox was empty and pause
and temporary cleanup passed. No messages were sent. This separate
run cannot verify continuity across the restart.

A second authorized restart with stop diagnostics reached the receive-only
baseline, confirmed physical loss and a synchronization gap, then stopped
with `monitor_stop=permission_required` before automatic recovery was
confirmed. That monitor stopped on any value other than false, including
a missing field. It recorded neither the underlying value nor the
operation stage. The result cannot establish an explicit access refusal,
a block or the timing relative to first unlock. After unlock, repeated passive samples showed
the bond intact, connected and unblocked with services unresolved.
The daemon was stopped, disposable storage was absent and no local MNS
advertisement remained. No manual reconnect, further MAP attempt or
message send was performed during this repeat.

A third authorized restart used the updated
[recovery guards](../development/m3-checkpoints.md#recovery) and stricter
diagnostics. Before the test, an assisted disconnect and reconnect restored
service resolution. The isolated receive-only baseline passed. The monitor
confirmed loss and a sync gap. After restart and unlock, passive checks
showed a connected, unblocked bond with unresolved services. The monitor
never observed a connected link with resolved services during the 420-second
recovery window. It timed out without reporting a permission stop.
Automatic MAP and MNS recovery and stable resynchronization were unverified.
The daemon stopped, disposable storage was absent and no local MNS
advertisement remained. No manual reconnect occurred after the restart
and no messages were sent. This run cannot establish why resolution stalled
or whether the new guards prevented a refusal.

The third run predates the bounded discovery grace period and separate
reporting of BlueZ discovery and profile readiness. That build deferred
direct MAP discovery while connected with unresolved services. Its
monitor also required resolved services before accepting a rescan.
A fourth authorized restart passed with the bounded discovery grace
period. An assisted reconnect restored service resolution before the
baseline. After the restart, the operator unlocked the phone and the
link returned without manual reconnection. The monitor observed physical
loss, a sync gap and a direct MAP lookup. MAP and MNS recovered on a new
session while BlueZ still reported unresolved services. The gap cleared,
the reprocessed local ID set matched and the sequence remained stable
relative to the initial sync. Two clients agreed and the scoped outbox
was empty. Pause and cleanup passed. Passive checks confirmed the daemon
was stopped, disposable storage was absent and no local MNS advertisement
remained. The connected bond still showed unresolved services.

No messages were sent. This establishes receive-only restart recovery on
one phone under these conditions. It does not establish the cause of the
BlueZ state, complete Inbox coverage or recovery before first unlock.

## M3 Linux suspend and resume

One authorized [receive-only suspend check](../development/m3-daemon-validation.md#27--linux-suspend-and-resume)
passed on the existing pairing. An assisted reconnect restored service
resolution before the baseline. The operator suspended Linux and woke it
normally. The monitor confirmed at least five seconds of suspend from
the difference between BOOTTIME and MONOTONIC, then observed a sync gap.
The cached link was connected with unresolved services. Tuxt attempted a
direct MAP lookup and restored MAP and MNS on a newer session without
manual reconnection after wake. The gap cleared while BlueZ still reported
unresolved services. Reprocessed local identities matched the baseline
and the change sequence remained stable across the rescan.

Two clients agreed, the scoped outbox was empty and pause and cleanup
passed. Passive checks confirmed the daemon was stopped, temporary storage
was absent and no local MNS advertisement remained. No messages were sent.
This run did not establish whether the radio disconnected during suspend
or exercise hibernation, adapter removal or a submission in flight.

## M3 adapter power cycle

One authorized [adapter test](../development/m3-daemon-validation.md#28--adapter-power-cycle)
established a receive-only baseline without a preparatory reconnect.
Services were initially unresolved. After the grace period the isolated
daemon established MAP and MNS and synchronized the Inbox. The wrapper
scheduled independent power restoration and observed adapter power loss,
phone disconnection, a sync gap and restored power.

The monitor observed a connected link with unresolved services. Later
passive samples showed the phone disconnected. The 420-second recovery
window expired without confirmed profile recovery or a stable rescan.
No permission stop or post-restoration direct lookup marker was observed.
That cannot exclude short attempts between samples or identify the cause
of the timeout. The adapter remained powered, the bond was intact and
the phone was disconnected at teardown. No test daemon, disposable
directory or local MNS advertisement remained. No messages were sent.

A subsequent authorized adapter cycle passed with an updated provider.
The initial scan completed before the adapter powered off. Power loss,
a sync gap and independent power restoration were observed. The provider
kept a new secure stream open during service discovery. A subsequent
direct MAP lookup was observed. A newer MAP session, MNS and a stable
rescan were confirmed while BlueZ still reported unresolved services.
The gap cleared, the local ID set and sequence matched the baseline,
both clients agreed and the outbox was empty. The adapter remained on
and the phone connected after cleanup. No test daemon, disposable storage
or MNS advertisement remained. No messages were sent. The run cannot
isolate the cause of the earlier timeout or establish that the first
secure stream itself carried the successful rescan.

## M3 BlueZ restart

One [BlueZ restart](../development/m3-daemon-validation.md#29--bluez-restart)
passed on the same pairing. With a healthy receive-only session running,
the noninteractive service request was denied and the operator restarted
the service privately. The system bus owner changed, a sync gap was
observed and the cached bond returned connected with resolved services.
The same daemon restored MAP and MNS on a newer generation without
a second CLI connect. The gap cleared and reprocessed local IDs and
the change sequence matched the baseline. The two clients agreed and
the scoped outbox was empty. Pause, MNS teardown, daemon exit and
temporary cleanup passed. No messages were sent. This exercises a
managed service restart on one host, not an arbitrary BlueZ crash.

## M3 sharing disabled before connection

In [Step 30](../development/m3-daemon-validation.md#30--one-connection-with-sharing-disabled)
the phone explicitly refused the MAP handshake with Show Notifications
off. The single-attempt daemon did not retry. Its change sequence stayed
unchanged. After pause and teardown the operator restored sharing. A
fresh receive-only session in a new disposable store established MAP
and MNS, advanced the sequence and cleared the gap. Both runs ended
paused with matching client observations, empty outboxes and successful
cleanup. No messages were sent. This tests a new connection after
restoration. Automatic resumption after denial remains unverified.

## M3 controlled individual submission

In [Step 31](../development/m3-daemon-validation.md#31--controlled-individual-submission)
the operator authorized one immediate attempt and ran the private helper.
The operator reported an accepted receipt, successful temporary cleanup
and exactly one copy observed at the controlled destination via iMessage.
This is a single delivery observation. It does not exercise lost
acknowledgements, queues, replies or a change of phone.

In Step 32 the operator separately authorized an SMS-targeted submission
and reported an accepted receipt, successful temporary cleanup and
exactly one copy via SMS at the controlled destination.

## M3 receive-only check with Tuxt SDP

Step 33 used the local M3 integration of the [SDP client](../development/bluetooth.md#service-discovery)
from `44d375f` on top of `d51a5d4`. Passive checks initially showed
a disconnected bond. The operator reconnected the same iPhone and
authorized one [isolated receive-only check](../development/m3-daemon-validation.md#19b--receive-only-validation).
The cached bond was selected, MAP and MNS became active and the Inbox
scan advanced the local change sequence and cleared the sync gap.
Two clients agreed, the outbox was empty and pause and temporary cleanup
passed. No message was sent. This establishes one receive-only session
following manual connection. The earlier automatic recovery and outgoing
delivery observations predate the SDP replacement. PBAP retrieval,
RCS and simultaneous use of a second physical phone were outside this run.

## M3 CLI preview · remaining validation

Start with the [isolated daemon workflow](../development/m3-daemon-validation.md).
Use a private terminal and dedicated test accounts and
phones only after the maintainer authorizes a live session. Confirm the
selected test phone locally before connecting. Start with empty queues
on both devices. Check for held intents and outstanding unknown outcomes
before resuming a route. Use the [scoped outbox](../development/cli.md)
and check every page while paused. Isolate the test login from other
clients. Never start a daemon on an existing unpaused personal store. Do not reuse the M2 send helpers for this matrix.

| Scenario | Offline evidence | Live results and remaining validation |
| --- | --- | --- |
| Two saved phones | Synthetic SQLCipher scopes, stale watches and held queues | Repeat with two physical phones and independently confirm isolation and teardown |
| Link recovery | Injected failures, scoped denial and suspend clock tests | Physical loss and sharing toggle observed. Automatic recovery passed after phone restart and Linux suspend with unresolved BlueZ services. An adapter cycle timed out, then a revised build recovered on a repeat. Managed BlueZ restart passed. Explicit MAP refusal and fresh connection after sharing restoration passed |
| SMS, iMessage and RCS | Counted synthetic submissions and interrupted claims | One copy each confirmed via iMessage and SMS. RCS and fallback remain unverified on M3 |
| Groups and previews | Read-only SDK checks and isolated notification payloads | Observe group evidence and lock behavior with consent |
| Arch login | Disposable package root and isolated desktop | Verify login startup, pause, upgrade, opt-out and retained history |

Obtain separate explicit approval **before each** real send, manual reply,
retry or queue entry that could dispatch. Stop on uncertainty. Never use
a new request to probe delivery. Report only aggregate counts, pass or
fail and sanitized limitations. Keep raw records and device details out
of chat and the repository.

## SDP discovery comparison

On 2026-12-19 UTC, the working tree based on `f4be9e6` passed one
read-only comparison. The powered default adapter had one paired, unblocked
MAP candidate. BlueZ reported it disconnected before the test. Phone build,
lock state, adapter model, firmware and carrier were not recorded.

| Service | Tuxt compared with M0 |
| --- | --- |
| MAP Message Access Server | Both found the same RFCOMM channel |
| PBAP Phonebook Access Server | Both found the same RFCOMM channel |

The [comparison tool](../../tools/sdp-compare.bash) compiled the M0 probe's
`channel` function and the provider's `discover` function into a temporary
comparison package. It ran M0 first for each service and compared the results
in memory. The test stopped at SDP discovery. It opened no RFCOMM or OBEX
sessions, read no messages or contacts and sent no messages. This run
does not establish profile access, reconnect behavior or multi-store support.

### Repeating the comparison

With workspace dependencies cached, run `tools/sdp-compare.bash --self-test`
to check the comparison logic with synthetic results. For a separate hardware
run, use `tools/sdp-compare.bash --live` in a private local terminal only.
The tool requires exactly one paired MAP candidate in the BlueZ cache and
rejects a blocked candidate. It reports only aggregate outcomes. Exit 0
requires two matching channels, 2 indicates a preflight failure, 3 indicates
an incomplete or mismatched comparison and 124 indicates a timeout.
Keep live checks out of CI.

## M2 validation · 2026-12-19 UTC

One existing bond, uncommitted workspace based on `efff49d`. These results
precede the final review fixes to transport checks, retrieval recovery,
sender selection, dispatch authorization and client response validation.
Those changes were tested offline. Phone build, lock
state, preview policy, carrier and adapter firmware were not recorded.

| Check | Result | Evidence |
| --- | --- | --- |
| Operator steps 1–5 | Pass | Private socket and directories, locked first start, explicit desktop keyring setup, non-plaintext database header and reopening after daemon restart. No configured phone. One connected, unblocked MAP candidate. |
| Operator steps 6–10 | Pass | Secure RFCOMM, Inbox navigation, size-only response, bounded listing, stable leading page and overlap. A sample of two numeric identifiers agreed across two MAP sessions. |
| Local step 11 | Pass | Inbox to Outbox to Inbox and MAP disconnect, also repeated under process-level IP restrictions. |
| Local step 12 | Pass twice | Temporary notification registration, authenticated MNS connection, unregistration and MAP disconnect. No new-message event required. |

For the restricted runs, a transient user service used `RestrictAddressFamilies`.
A separate control confirmed denial of IPv4 and IPv6 socket creation. The
first runs allowed Unix, Bluetooth and netlink. The second notification run
allowed only Unix and Bluetooth. Socket creation tracing observed Bluetooth
and zero IPv4 or IPv6 attempts by the probes. Host networking and BlueZ
remained unchanged. The isolated desktop smoke test also passed with only
Unix and Bluetooth sockets allowed and zero IP socket attempts. It used
a disposable keyring and no phone.

### Daemon and CLI on the paired phone

After separate authorization to import Inbox data, the production daemon
bound the existing bond and scanned the visible Inbox. The following checks
used the desktop Secret Service and the private SQLCipher store. Private
inputs traveled through stdin. Client responses were compared in memory.
Only aggregate outcomes were retained in this record.

| Check | Result | Evidence |
| --- | --- | --- |
| Initial connection | Pass | MAP and MNS active, scan finished without a reported gap. The visible window cannot establish complete history. |
| Two CLI clients | Pass | Concurrent history snapshots agreed, including message IDs and statuses. The returned IDs were unique. Conversation listing and replay of the latest change succeeded. |
| Restart offline | Pass | The same snapshot and sequence reopened after shutdown. A cached search found the sampled row. The latest event replayed again. |
| Reconnect and scan | Pass | Reused the saved route after MAP disconnect. Callback reconnected. The repeated scan preserved the entire returned snapshot and sequence. No physical link drop was induced. |
| IP isolation | Pass | The daemon and CLI ran with only Unix and Bluetooth sockets permitted. The initial run verified IPv4 and IPv6 denial. Socket creation tracing during reconnect observed Bluetooth and zero IP attempts. Host networking and system services were outside this restriction. |
| Private storage | Pass | File permissions passed. The closed database lacked a plaintext SQLite header, the device locator and sampled message strings. This sampling supplements synthetic SQLCipher and sidecar tests. |
| Unavailable key service | Pass | Isolating the daemon from the session bus blocked reads and connection. The database stayed byte-for-byte unchanged. A fresh process reopened history offline. The desktop keyring itself stayed available. |
| Client authorization | Pass | A separate local executable was denied access. The sibling CLI retained access. |

A further connected run rejected a second writer, maintained MAP and MNS
beyond the polling interval and produced no spurious watch output or
sequence change. Shutdown while connected and subsequent offline history
comparison passed.

### Controlled individual exchange

One outbound test and one manual reply were authorized separately. No
contact refresh, retry or second outbound submission was performed.

| Check | Result | Evidence |
| --- | --- | --- |
| Outbound iMessage | Pass | Operator reported acceptance, two matching CLI views and an offline receipt after restart. The recipient saw exactly one copy via iMessage according to the operator. Tuxt retained the accepted status. |
| Durable outbound history | Pass | Independent offline checks found one accepted row in the returned window. Two filtered views and cached search agreed. The three most recent changes were consecutive and referred to that same local ID. Replaying the changes left the sequence unchanged. |
| Live inbound | Pass | The watcher observed a new received row matching the controlled destination while MNS was connected, before the first scheduled poll. One matching reply appeared in the returned window. No raw notification was logged. |
| Combined history | Pass | Both clients agreed on the inbound and outbound rows. The snapshot survived shutdown, offline conversation lookup and another MAP connection and scan with no duplicate event. |

### Physical link recovery

With the daemon connected and the callback active, the operator disconnected
the computer on the phone while preserving the bond. The BlueZ device
transitioned to disconnected. Without a Tuxt disconnect request, daemon
status subsequently showed inactive MAP and MNS and a synchronization gap.
The prior snapshot remained available offline. After explicitly clearing
the old session and reconnecting, MAP, MNS and the scan recovered. The
snapshot and change sequence stayed identical. Shutdown completed cleanly.
No additional exchange was attempted during this check.

The service classification is operator evidence. The daemon cannot infer
delivery from acceptance. Live event replay was read-only. Submission
idempotency and lost acknowledgements were tested with synthetic providers
only. SMS, RCS, new pairing, contact refresh and ANCS were outside this run.
Require fresh approval for every further send.

## M1 validation · 2026-12-18

Operator-reported results on the uncommitted M1 workspace based on `f441765`. The [private M1 runner](../../tools/m1-check/README.md) uses the new OBEX, MAP and MNS implementations. The operator confirmed readiness with contact sharing off and ANCS skipped. The local host reported kernel `7.3.6-17-omarchy` and bluetoothctl 5.88. Phone settings and recipient observations are operator reports. iOS build, adapter firmware, lock state and carrier were not recorded for this run.

| Check | Result | Evidence |
| --- | --- | --- |
| No-send preflight | Pass | Operator reported CHECK PASS including MAP inbox navigation, notification registration, MNS callback and listing parsing. Revised no-send check also passed the Inbox to Outbox round trip with the paired address entered locally. |
| Initial iMessage exchange | Pass with read-only recovery | The operator confirmed one copy in the intended conversation and identified iMessage. A live MNS event matched a unique inbox preview. After the parser correction, a fresh read of the same reply passed full decoding and exact text comparison. |
| iMessage exchange after link drop | Pass | Operator reported LINK DOWN and EXCHANGE PASS. BlueZ reported the paired device disconnected before fresh MAP discovery and MNS subscription. One copy was confirmed at the destination and the live reply matched the callback, preview and full decoded body. |

Both outbound submissions and both manual replies had separate explicit approvals. The operator identified iMessage independently in each round. SMS and RCS were not tested with the M1 runner. The lost-acknowledgement test remains simulation-only.

The first setup attempt stopped before submission. The revised runner navigated through Inbox before Outbox. The initial reply exposed an extra envelope property after FOLDER. A sanitized structural diagnostic confirmed the delimited marker and standard byte length. The decoder now skips bounded nonstructural metadata at that position and rejects duplicated core fields. [Synthetic regression coverage](../../protocols/map/tests/formats.rs) uses generated data. Recovery did not send another message or independently replay the original notification.

## M0 matrix

[Inbox pagination](m0.md) passed across the visible MAP inbox in four runs. The phone exposed 10–11 entries despite a larger history. This check was independent of service routing.

Mark each cell **pass**, **fail**, **partial** or **unknown** with an evidence reference. A dash means untested. A generic SMS_GSM field or a blue/green bubble alone is insufficient proof of the carrier route.

| Test | SMS | iMessage | RCS |
| --- | --- | --- | --- |
| Individual RCS text and delayed inbox retrieval | — | — | [Pass](m0.md) |
| Email-addressed iMessage to iPad Pro and reply | — | [Pass](m0.md) | — |
| Existing one-recipient exchange before and after link drop | [Pass](m0.md) | [Pass · email to iPad](m0.md) | — |
| New one-recipient conversation and reply | — | — | — |
| Outbound submission and confirmed delivery while locked | — | [Pass](m0.md) | — |
| Inbound body and sender while phone unlocked | — | [Pass · iPad](m0.md) | — |
| Inbound body and sender while phone locked | — | [Pass · iPad](m0.md) | — |
| Service identified independently at destination | — | — | [Pass · Android](m0.md) |
| Unicode, multiline and negotiated size boundary | — | — | — |
| MNS events and observed status semantics | [Partial · NewMessage](m0.md) | [Partial · NewMessage, SendingSuccess](m0.md) | [Partial · SendingSuccess](m0.md) |
| Reconnect and recovery of offline interval | — | [Pass · two recent messages while locked](m0.md) | — |
| Text sent directly on iPhone appears on Linux | — | [Fail · connected and after reconnect](m0.md) | — |
| Incoming handle stability and simulated duplicate replay | — | [Pass · iPad, reconnect and iPhone restart](m0.md) | — |
| Read flag changes both ways | — | — | — |
| Image description versus actual media | — | — | — |

## Failure and privacy tests

- Suspend and resume, disable the adapter, restart BlueZ and reboot the phone. Check bounded reconnects, fresh profile discovery and manual pause.
- Revoke sharing mid-session, skip ANCS, hide previews and attach another accessory. Confirm graceful degradation and no unsolicited pairing loops.
- Simulate a lost acknowledgement, crash after submission and duplicate event before repeating on controlled hardware. Verify no automatic resend and exactly one local record when identifiers agree.
- Queue a message for phone A, switch to B and restore connectivity. B must never transmit A's queued item. Confirm cancellation survives restart.

## Contact synchronization

| PBAP test | Result |
| --- | --- |
| Size, read and parse shared names and phone numbers | [Pass](m0.md) |
| Detect synthetic entry creation, edit and removal on refresh | [Pass](m0.md) |
| Automatic updates and persistent cache | Untested |

## Group research gate

Keep experiments separate from production send controls. Use consenting test participants and inspect every receiving device. Compare incoming named, unnamed, muted, renamed and same-name groups. Vary participants, locale and notification timing. Include identical text in a direct conversation and a group.

For any candidate group route, verify a stable group identifier, correct membership after changes, delivery into the existing group on every intended device, no unintended delivery and no private side thread. Repeat after reconnect. Test distinct envelope types separately. A successful PUT, matching title or user-confirmed contact list cannot satisfy the gate. Any uncertainty keeps the route read-only.

## Run record

```text
Run ID / date / Tuxt revision
Linux distribution / kernel / BlueZ / adapter / firmware
iPhone model / iOS build / carrier / recipient platform
Profiles / permissions / lock state / preview settings
Scenario / steps / expected result
Sender observation / recipient observation / actual service
Events in order / timing / duplicates / missing messages
Result / confidence / limitations / follow-up
Redacted fixture or evidence reference
```

Record captures locally only when necessary. Publish synthetic fixtures or sanitized summaries. Remove identifiers, addresses, tokens and real message content.
