# Implementation roadmap

[Project guide](../README.md) · [Hardware test plan](research/hardware.md) · [Decision log](decisions/README.md)

**[M5 has a locally verified terminal and Arch candidate](development/m5.md#local-candidate-evidence).** M3 is complete as a [limited-compatibility CLI preview](development/m3-preview.md). The [M4 Classic desktop client](development/m4.md) is in preview validation. The [hardware matrix](research/hardware.md) tracks validation beyond the single pairing tested so far.

| Milestone | Deliverable | Depends on |
| --- | --- | --- |
| M0 | Evidence that one-to-one Bluetooth texting works on a documented setup | Test devices |
| M1 | Reusable Rust protocols and a simulated phone | M0 observations and synthetic fixtures |
| M2 | Persistent daemon and CLI for one phone | M1 |
| M3 | Recoverable daily use and a packaged CLI preview | M2 |
| M4 | Classic desktop application and Arch desktop preview | M3 and toolkit decision |
| M5 | TUI and complete modular Arch release | M4 |
| Research | Verified group addressing, optional providers and Android | Independent experiments after M0 |

## M0 · Prove the phone path

**Passed on one setup.** The receiving device confirmed the intended individual text, Linux retrieved the reply and both directions worked again after reconnect. This passed for SMS and email-addressed iMessage. RCS delivery and delayed retrieval passed separately. See [M0 observations](research/m0.md) for the setup, permission flow, PBAP refresh, locked-phone behavior, pagination and identity tests.

Carry forward the incomplete inbox and missing phone-composed sends. Continue testing new conversations, other routes, ANCS, offline Linux operation, read state, packet limits and different devices alongside implementation. Record actual service routing separately. Keep unsupported claims out of release notes.

## M1 · Build the protocol foundation

1. Start with reusable asynchronous OBEX framing, bounded I/O, synthetic duplex tests and Rust CI. Preserve the probe as a working hardware reference.
2. Add typed sessions, MAP, bMessage and an independent MNS stream. Exercise send, receive, reconnect and ambiguous submission in the simulator.
3. Add PBAP and vCard parsing. Isolate optional ANCS behind its own capability. Test missing permissions and unavailable optional profiles.
4. Replay the exchange through the new implementation on controlled hardware. Record sanitized evidence and distinguish observed quirks from protocol requirements.

**Exit when** automated tests reproduce a send, receive, reconnect and lost acknowledgement without a phone. The hardware run still works with contact sharing and ANCS disabled. Unsupported payload sizes fail before transmission. See the [acceptance checks](development/m1.md).

## M2 · Deliver the first complete CLI workflow

- Introduce the daemon, device actor, provider contract, encrypted store, migrations and versioned local socket. Add a shared client library.
- Support pairing and reuse, status, contacts, conversations, send, search and event watching. Start with one configured device. Use stable local IDs from the first migration.
- Persist send intent and request IDs atomically. Keep each operation tied to its device, provider and destination. Add failure injection around every external submission.

**Exit when** two clients see the same message and status, restarting the daemon retains history, replaying a request does not resubmit it, and a locked keyring never produces a plaintext database. Confirm the Bluetooth build uses no external network services.

## M3 · Harden daily use

- Add multiple saved phones, one active at a time. Handle sleep, adapter resets, permission changes, user pause, backoff and missed events.
- Add shared drafts, cancellable send-on-reconnect, conservative group detection, notification privacy and configurable integration permissions.
- Package `tuxt-daemon` and `tuxt-cli` for Arch. Verify user service enablement, opt-out, upgrades and clean removal of binaries without deleting history.

**Completed at preview scope.** Synthetic checks cover queue isolation, crash recovery without automatic resend, read-only detected groups and visible gaps. The [preview record](development/m3-preview.md) separates those checks from hardware observations and lists deferred validation. Publication requires separate approval.

## M4 · Ship the Classic GUI preview

The [GTK4 application](development/m4.md) uses the shared SDK for onboarding, conversations, search, compose, settings and notification activation. The separate `tuxt-gui` package has passed disposable Arch staging. See the [existing-bond check](research/hardware.md#m4-classic-receive-only-check) and [remaining gates](development/m4.md#checkpoint-evidence-and-remaining-gates).

**Required for M4 · [Live Bluetooth discovery](development/m4.md#live-bluetooth-discovery).** On the add-phone screen, users must be able to start and stop a scan and see devices appear as Tuxt discovers them. The screen stays responsive and the scan stops automatically when its timer expires.

**Required for M4 · [Show Notifications during iPhone pairing](development/m4.md#show-notifications-during-iphone-pairing).** The [instrumented retry](development/m4.md#instrumented-onboarding-retry) confirmed the permission prompt, outbox review and explicit resume. The phone refused the MAP handshake with Show Notifications off. After the operator enabled it and reconnected, the [receive-only check](development/m4.md#receive-only-check-after-manual-reconnection) passed. The [explicit confirmation before Resume](development/m4.md#confirmation-before-resume) passed synthetic GTK checks. The [live confirmation check](development/m4.md#live-confirmation-check) stopped before Resume because the switch was absent. The [timed diagnostic run](development/m4.md#timed-diagnostic-run--link-loss-during-permission-review) observed link loss at 18 seconds before Resume. The [temporary SDP connection](development/m4.md#temporary-bluetooth-connection-during-permission-review) passed synthetic checks. The [first timed SDP session](development/m4.md#first-timed-sdp-session) stopped when device observation ended before Resume. The iPhone stayed connected but did not show Show Notifications. The [revised MNS record](development/m4.md#peer-sdp-discovery-evidence) passed local publication and cleanup checks. The [peer SDP observation](development/m4.md#first-observed-peer-sdp-exchange) confirmed an iPhone query and a Linux response containing Tuxt’s record. Show Notifications remained absent even after manual connection. The [separate setup handshake](development/m4.md#one-handshake-for-permission-setup) and registration before inbox selection passed synthetic checks. In [one existing-bond setup-only test](development/m4.md#existing-bond-permission-setup--switch-appeared), the switch appeared after a refused MAP handshake. After the user enabled the switch, a [separate receive-only session](development/m4.md#receive-only-verification-after-permission-setup) verified secure MAP, an authenticated MNS callback and a complete empty inbox scan. Automatic connection and first-pair switch visibility remain unverified. Live time to a usable composer remains open. Preserve both bonds.

**Future improvement · Quick phone switching.** Users can give paired phones nicknames such as “Work” and “Personal” to tell them apart in the phone picker. At the end of the workday, a user can switch from Work to Personal on the same Linux laptop without restarting Tuxt or pairing again. The composer shows the sending phone’s nickname, even when the same contact appears on both phones. Only one phone is active at a time. Work conversations and drafts stay with the work phone, and queued messages remain on hold until the user reviews and resumes them.

**Exit when** a new user can pair and text without a terminal, returning users can open cached history offline, and the daemon keeps receiving after GUI exit. Test the two-minute onboarding target, keyboard-only use, narrow tiles and live light/dark Omarchy changes without losing drafts, selection or scroll position.

### Desktop experience to revisit

First-time onboarding remains an open M4 acceptance check. The other four items are follow-up questions about [daily use](product/specification.md#a-day-with-tuxt).

| Experience | Evidence so far | What to revisit |
| --- | --- | --- |
| First-time pairing | [Existing pairing](research/hardware.md#m4-classic-receive-only-check) worked. | When an unpaired test phone is available, time first launch through the first text, including permission prompts, against the two-minute target. Keyboard cancellation passed separately. Preserve the working bond and obtain fresh authorization before sending. |
| Background reception | [Live installed activation](research/hardware.md#m4-live-installed-notification-activation) passed. One generic popup opened the correct conversation after GUI exit. | [Updated Classic](research/hardware.md#m4-live-notification-launch-speed) opened the correct thread with no noticeable delay in one live check. |
| Suspend and resume | [M3 recovered after wake](research/hardware.md#m3-linux-suspend-and-resume). | Check that a laptop resumes syncing without duplicates, keeps drafts intact and respects a manual pause. |
| Visible graphical login | [Headless password logins](development/m4.md#headless-graphical-password-login) reopened the saved draft twice. | Verify that a user signing in through the visible Omarchy greeter can open cached conversations from the launcher without an extra prompt when the keyring is unlocked. |
| Passwordless startup | The headless checks used a password and an existing login keyring. | Check what happens when automatic login leaves the keyring locked. Keep history private and make the explicit unlock step clear. |

## M5 · Complete the Arch release

The [Ratatui client](development/m5.md) uses the shared SDK. The
[0.1.0-5 local candidate](development/m5.md#local-candidate-evidence) passed
the eight-case Arch installation matrix and a separate [rollback and recovery
rehearsal](development/m5-recovery.md). See [build and installation](development/arch.md)
and [compatibility limits](development/m5.md#compatibility-review).
M4 hardware validation and any public release decision remain separate.

**Exit when** the CLI, GUI and TUI agree after concurrent actions and reconnects, CLI-only installs avoid GUI dependencies, the compatibility report distinguishes observed and unknown services, and privacy and upgrade tests pass. Verify release artifacts before publishing package instructions.

## Research beyond the first release

**Reliable groups are the first capability gap to investigate.** Test stable identity through renames and membership changes, two groups with identical names, and recipient-confirmed delivery to the existing thread. Require all intended recipients, no private side messages and no unintended recipients. If Bluetooth cannot meet these conditions, keep groups read-only on that provider.

Evaluate optional Apple history in read-only mode before any cloud writes. Independently verify iPhone-originated Text Message Forwarding, account risks, credential isolation and licensing. Explore user-managed bridges and Android after defining their capability and identity rules. Hybrid reconciliation, media, reactions and simultaneous active phones are outside the first release. No future integration is a prerequisite for local Bluetooth use.

**Stretch goal · Additional Linux distributions.** After the Arch and Omarchy release, consider supporting other distributions only if users request them.

**Post-MVP quality of life · Chat history persistence.** Conduct market research to gauge demand for an iOS companion app that connects the phone to Tuxt or syncs message history. Assess interest in optional cloud-hosted and self-hosted history while keeping local storage the default.
