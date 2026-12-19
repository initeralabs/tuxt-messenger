# System architecture

[Decision log](../decisions/README.md) · [Data and IPC](messaging.md) · [Privacy](privacy.md)

This is the target architecture. Hardware tools include the [M0 probe](../../tools/probe/README.md) and [M1 validation runner](../../tools/m1-check/README.md). [M1](../development/m1.md) builds the protocol components and simulator. M2 introduces the daemon and persistent storage.

One asynchronous Rust daemon, `tuxtd`, owns Bluetooth, message history and transmission for a Linux user. Clients can exit independently. The first release has no application server or external network dependency on Linux.

```mermaid
flowchart TB
  GUI[Classic GUI] --> SDK[Rust client SDK]
  CLI[CLI] --> SDK
  TUI[TUI] --> SDK
  Theme[Local theme resolver] --> GUI
  Theme --> TUI
  SDK <--> Socket[Unix socket]
  Tools[Authorized integrations] <--> Socket
  subgraph Daemon[tuxtd]
    API[JSON-RPC and policy checks] <--> Core[Messaging core]
    Core <--> DB[(SQLCipher)]
    Core --> Events[Committed events]
    Events --> API
    Events --> Alerts[Desktop notifications]
    Core <--> Work[Sync and outbox]
    Work <--> Device[Device supervisor]
    Device <--> BT[Bluetooth provider]
  end
  Socket <--> API
  BT <--> BlueZ
  BlueZ <--> Phone[iPhone]
  Device -.-> Optional[Future isolated providers]
```

## Runtime and ownership

Start as a systemd user service after setup by default. Allow opt-out, explicit foreground operation for diagnostics and manual pause. Enforce one writer per user even when two clients launch together. Ordinary operation runs without root. The daemon must work without a desktop notification service or graphical display.

| Owner | Responsibility | Failure boundary |
| --- | --- | --- |
| API task per client | Negotiate version, authorize requests, apply limits, subscribe | Drop slow consumers with a resumable sequence |
| Messaging core | Validate destinations, resolve identity, enforce group and send policy | Reject unsafe operations across all interfaces |
| Database worker | Serialize transactions, migrations, search and event log | Stop transmission if durable state is unavailable |
| Device supervisor | Own active device, permissions, backoff and child tasks | Keep cached reads and drafts usable offline |
| MAP actor | Own one stateful session and serialize complete commands | Rebuild the session after an interrupted exchange |
| MNS listener | Accept notifications from the selected paired phone | Fall back to bounded inbox checks |
| PBAP and ANCS tasks | Contact enrichment and optional notification context | Keep individual texting available |
| Notification manager | Apply mute, preview policy and focused-view suppression | Persist incoming messages even if alerts fail |

Use Tokio with bounded channels, deadlines and cancellation. Keep blocking disk and encryption work off the async executor. Serialize folder navigation and the subsequent operation together. Yield between backfill pages to avoid delaying interactive work. Never hold a database transaction open while waiting for Bluetooth.

## Device lifecycle

Save several paired devices with independent history and queue scopes. Activate at most one. A switch stops admissions for the old session, resolves in-flight work or marks it uncertain, closes its sessions and increments a connection generation. Discard stale callbacks for the previous generation. Never redirect drafts or queued messages to the new device.

```mermaid
stateDiagram-v2
  [*] --> Unconfigured
  Unconfigured --> Pairing
  Unconfigured --> Disconnected: Existing bond
  Pairing --> Disconnected: Confirmed
  Disconnected --> Connecting
  Connecting --> PermissionRequired: Access denied
  PermissionRequired --> Connecting: Retry after settings change
  Connecting --> Ready: MAP available
  Ready --> Degraded: Optional profile lost
  Degraded --> Ready: Recovered
  Ready --> Waiting: Link lost
  Degraded --> Waiting: MAP lost
  Connecting --> Waiting: Transient failure
  Waiting --> Connecting: Backoff or adapter available
  Ready --> Paused: Manual pause
  Paused --> Connecting: Resume
```

Manual pause overrides retries from every state and survives restarts. Observe adapter power, availability and suspend/resume. Bound retries with exponential backoff and jitter. Permission denial requires user action. Report per-profile availability independently of history freshness. On shutdown stop new transmissions, record uncertain attempts and release listeners.

## Protocol boundaries

1. **Pairing and discovery.** Use BlueZ for bonding and device management. Coordinate with the desktop pairing agent. Discover Messaging Access Server and phone book channels with SDP per device. Treat missing optional profiles independently.
2. **Transport.** Open Classic RFCOMM streams using Linux Bluetooth interfaces. Keep OBEX independent of radio hardware through async read/write abstractions. Validate frame lengths, negotiated packet limits, continuation exchanges, timeouts and memory bounds.
3. **MAP.** Implement navigation one path segment at a time, listing, retrieval, single-recipient push and supported status operations. Encode bMessage with byte-accurate lengths. Validate addresses before building protocol fields. Test Unicode and multiline bodies.
4. **MNS.** Register the local service with the public browse group before the permission walkthrough. Check for the adapter UUID 0x1133 after registration. Keep the listener available across link reconnects. See [M0 observations](../research/m0.md). The phone connects back. Verify peer identity. Retrieve the body by handle on the MAP actor. Reconcile available inbox records after reconnect or notification loss.
5. **PBAP.** Pull shared vCards on a separate session. Resolve addresses from cached contacts if permission is absent. Scope cached contacts by device.
6. **ANCS.** Use BLE GATT separately. Request only relevant Messages notification attributes, discard unrelated notifications and allow users to skip additional pairing. Correlation provides hints. It cannot grant send permission.

Write the protocol layers and protocol-specific formats independently. General Bluetooth, async, parsing and cryptographic libraries are permitted. Keep BlueZ OBEX as a diagnostic comparison only. See [hardware validation](../research/hardware.md).

## Bluetooth evidence and failure handling

Use [M0 observations](../research/m0.md) as test cases. Keep wire data separate from product decisions.

| Boundary | Behavior |
| --- | --- |
| BlueZ adapter | Publish MNS with the public browse group, confirm registration and verify the incoming peer. In the observed setup, permission denial during MAP connect required enabling Show Notifications. Surface that recovery path without repeatedly pairing. |
| OBEX session | Apply a local receive bound and the peer's negotiated outbound bound. Bound aggregate bytes, continuations and elapsed time. Discard a session interrupted mid-frame. Distinguish a failure before submission from loss of a response after writing. |
| MAP and MNS | Keep separate streams. Acknowledge valid events promptly and schedule retrieval on the MAP actor. On reconnect, restore subscriptions and scan overlapping inbox pages. Coalesce missed work into a bounded rescan if notifications overflow. |
| Address resolution | Compare listing sender information with the originator vCard before the bMessage envelope. Retain disagreement as uncertain. Use PBAP for display enrichment only. Refresh shared cards separately and replace a snapshot only after a successful complete pull. |
| Routing and status | Preserve the reported service as unknown when evidence is insufficient. An SMS_GSM envelope can carry iMessage. A successful PUT or SendingSuccess event alone cannot establish delivery. |

M1 exercises these boundaries in memory. M2 applies [durable reconciliation](messaging.md) and exposes gaps to clients. A working MAP session must remain usable when contact access or optional BLE notifications are unavailable.

## Provider contract

A provider exposes its identity, connection state, supported operations, typed submissions, incremental history and contact pages, and an event stream. It supplies source identifiers and evidence of status. The core owns canonical IDs, authorization, persistence, presentation-independent actions and reconciliation. Capabilities can change at runtime and must be checked again at submission.

Ship Bluetooth in process. Future direct Apple, Android or user-managed bridge integrations may run in supervised child processes with explicit capabilities, narrowly scoped credentials and versioned IPC. An isolated process still needs appropriate OS restrictions to provide a security boundary. Installing or enabling these providers is optional. Treat history import and send permission separately. Never silently reroute a failed send.

## Desktop integration

Use the session bus for desktop notifications and activation. Route actions through the same policy checks as API calls. Track visible conversation focus with client lifetime and expire stale claims. Keep the shared [theme resolver](../product/design.md) in the GUI and TUI. Neither the daemon nor CLI requires graphical libraries. Waybar can consume status and unread counts without direct database access.
