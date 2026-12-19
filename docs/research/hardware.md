# Hardware validation plan

[Roadmap](../roadmap.md) · [Research background](prior-art.md)

**[M0 passed](m0.md) on one setup.** SMS and email-addressed iMessage passed reconnect. RCS passed an individual exchange with delayed retrieval. See the [probe walkthrough](../../tools/probe/README.md). No device combination is certified. Copy the record below for each run. Label observations by OS build, adapter and carrier. Repeat after major iOS or Bluetooth stack changes.

## Setup

Use a stock iPhone, a Linux Bluetooth adapter and controlled recipient devices. Arrange a known SMS conversation, an iMessage conversation and an RCS-capable conversation with service enabled. Confirm routes on the phones where possible. Record fallback separately. Avoid actual personal chats and use non-sensitive unique text markers.

1. Record versions, Linux adapter, phone lock state, preview policy, permission state and other connected accessories. Pair with code confirmation. Record SDP services without publishing device addresses.
2. Probe MAP with sharing off, then enable Show Notifications if required. Reconnect. List folders and record the number and age range of visible messages. Retrieve a known test message. Test Sent independently.
3. For each route, submit a unique marker from Linux and verify the text, actual service, thread and recipient at the receiving device. Reply from that device. Compare MNS events, MAP retrieval and optional ANCS hints.
4. Repeat while locked and after disconnecting and reconnecting. Send from the iPhone while connected and while disconnected. Record what was missed, duplicated or subsequently retrieved.
5. Repeat with contact sharing off and on. Test BLE separately. Disable Linux IP networking for the default-path check while leaving the phone's normal connectivity available.

## M3 CLI preview · validation pending

No M3 hardware results are available. Earlier runs do not establish M3
compatibility. Use a private terminal and dedicated test accounts and
phones only after the maintainer authorizes a live session. Confirm the
selected test phone locally before connecting. Start with empty queues
on both devices. Check for held intents and outstanding unknown outcomes
before resuming a route. Use the [scoped outbox](../development/cli.md)
and check every page while paused. Isolate the test login from other
clients. Never start a daemon on an existing unpaused personal store. Do not reuse the M2 send helpers for this matrix.

| Scenario | Offline evidence | Live evidence needed |
| --- | --- | --- |
| Two saved phones | Synthetic SQLCipher scopes, stale watches and held queues | Verify profile teardown, private history and no cross-phone dispatch |
| Link recovery | Injected failures, scoped denial and suspend clock tests | Suspend, adapter loss, BlueZ restart, phone restart and sharing revocation |
| SMS, iMessage and RCS | Counted synthetic submissions and interrupted claims | Confirm each actual route and fallback independently at recipient |
| Groups and previews | Read-only SDK checks and isolated notification payloads | Observe group evidence and lock behavior with consent |
| Arch login | Disposable package root and isolated desktop | Verify login startup, pause, upgrade, opt-out and retained history |

Obtain separate explicit approval **before each** real send, manual reply,
retry or queue entry that could dispatch. Stop on uncertainty. Never use
a new request to probe delivery. Report only aggregate counts, pass or
fail and sanitized limitations. Keep raw records and device details out
of chat and the repository.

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
