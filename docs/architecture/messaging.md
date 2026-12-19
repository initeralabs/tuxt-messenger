# Messaging model and local API

[Architecture](system.md) · [Access policy](privacy.md)

## Durable state

Use stable local IDs independent of device handles. UUIDv7 is the proposed default. Keep the original sender address alongside any normalized form. Do not merge addresses on display name or guess a region for an ambiguous number.

| Entity | Key information and invariants |
| --- | --- |
| Device and provider account | Physical device, logical identity, configured route, capabilities and permission state |
| Contact and address | Per-device shared contact, original address, optional normalized phone number or email |
| Conversation and participants | Direct or group, identity confidence, participant addresses, local mute, pin and archive state |
| External conversation | Provider account and provider thread identifier when reliable |
| Message | Local conversation, sender, direction, text, source time, observed time, service or unknown, status |
| External message | Provider, account, device, handle scope and external identifier. Several references may point to one message |
| Draft | Device, conversation or unsent destination, text and revision for concurrent edits |
| Outbox | Message, immutable route and recipient, client request ID, attempt state, explicit queue consent |
| Event and cursor | Ordered committed changes for clients, independent per-provider sync progress |
| Attachment | Description initially. Protected asset references only when supported |

Keep local read state, remote inbox read state and recipient receipts separate. Search indexes live inside the encrypted store. Concurrent draft saves use expected revisions. Surface a conflict rather than losing another client's draft.

## Sending once from the user's perspective

1. Validate caller permission, active phone, provider, capability and one unambiguous direct destination. A draft creates no transmission intent. Offline sends require explicit queue consent.
2. Commit a local message, request ID, outbox entry and change event together. The same caller and request ID with identical arguments returns the existing message. Reject conflicting reuse. Retain the mapping through restart.
3. Recheck the bound route, permissions and cancellation before dispatch. Commit **submitting** before writing to the phone. Resolve competing cancel and dispatch requests in that transaction. Cancellation after this point cannot guarantee recall.
4. Record the observed outcome and event atomically. Clients resume by sequence. A socket disconnect does not cancel an accepted request.

| State | Evidence | Next action |
| --- | --- | --- |
| Draft | Local editable text | Send, explicitly queue or discard |
| Queued | Durable, unsent intent | Cancel or submit to the original destination when eligible |
| Submitting | An attempt may be on the wire | Await result without another submission |
| Accepted | Provider acknowledges receipt | Wait for stronger evidence if available |
| Sent, delivered, read | Specific provider evidence for each state | Preserve the highest verified state and event provenance |
| Failed | Definitive rejection or known pre-submission failure | Correct the cause and explicitly retry |
| Unknown | Lost response, ambiguous success without handle, or restart during submission | Reconcile, then offer a warned manual retry |
| Cancelled | Cancellation won before dispatch | Never submit that entry |

Never automatically retry an uncertain send. A user-authorized retry gets a new attempt linked to the original. An unavailable Sent folder may leave a message uncertain indefinitely. A CLI timeout is not proof of failure. Client idempotency cannot guarantee exactly-once delivery through iOS.

## Receiving and reconciling

Use the [M0 identity and history results](../research/m0.md) to guide reconciliation. M1 tests the following rules with an in-memory model. M2 persists the outcomes.

1. Associate the event with the selected provider account, bonded phone and MAP message store. Validate the hexadecimal handle and compare its numeric value within that scope. A connection generation filters stale callbacks. Reopening a session alone does not invalidate the earlier identity mapping.
2. Retrieve the message by handle. Correlate notifications and listing entries with the same scoped handle. Upsert one local message and emit only material changes. Distinct handles can represent identical text sent twice. If a previously mapped handle conflicts with reliable identity evidence or the store has reset, preserve the old record and flag the ambiguity for reconciliation.
3. On reconnect, read bounded overlapping pages. Compare the leading page again to detect movement. Stop on an empty page, repeated page without progress or a work limit. Reconcile changes within a bounded retry budget. Mark gaps when coverage is uncertain. Treat reported size as a snapshot of visible entries. Never hard-code ten as a ceiling or persist a page offset as a stable cursor.
4. Commit records and sync progress atomically before broadcasting. Retain previously observed messages that leave the window. A reply may arrive with no corresponding phone-composed send. Never fabricate that send or infer deletion, delivery or failure from an absent record.

An ANCS preview can help classify a live text. Repeated bodies, delayed notifications, redacted previews and localized titles can produce ambiguous matches. Never merge solely by body and timestamp. Preserve uncertainty when identity is unclear. Keep message time and observation time distinct.

A suspected or inferred group is read-only. A future verified group requires a stable provider identity, current membership evidence and an actual group-send operation. A private reply starts a separate direct compose action. All callers share this rule.

## Socket contract

Use JSON-RPC 2.0 on `$XDG_RUNTIME_DIR/tuxt/tuxt.sock`. Proposed framing is a four-byte big-endian length followed by bounded UTF-8 JSON. Reject oversized frames before allocation. Negotiate API version and capabilities with `system.hello`. Keep the API version separate from the package version. Examples below omit framing. The wire schema is provisional.

```json
{"jsonrpc":"2.0","id":42,"method":"messages.send","params":{"device_id":"phone_1","conversation_id":"conv_82","text":"On my way!","client_request_id":"req_7042"}}
```

```json
{"jsonrpc":"2.0","id":42,"result":{"message_id":"msg_41","status":"submitting"}}
```

```json
{"jsonrpc":"2.0","method":"messages.status_changed","params":{"message_id":"msg_41","status":"accepted","sequence":1843}}
```

| Namespace | Operations |
| --- | --- |
| `system`, `devices`, `providers` | Version, diagnostics, discover, pair, activate, pause, resume, forget, capabilities |
| `contacts`, `conversations` | Page, resolve, search, archive, pin, mute |
| `messages`, `drafts`, `outbox` | Read, send, search, save, retry, queue, cancel |
| `events`, `settings`, `notifications` | Snapshot, subscribe, resume, preferences, activation |

Return typed errors for ambiguous recipients, disabled capabilities, permission denial, device mismatch, locked storage, conflicts and expired cursors. Avoid logging payloads. Each snapshot includes a consistent high-water sequence. Subscribe after that sequence, replay retained changes and continue live. Apply the same authorization to replay as to live events. Drop slow consumers with a resync indication. Reload a snapshot when the cursor expires.
