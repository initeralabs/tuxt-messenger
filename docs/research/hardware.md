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
