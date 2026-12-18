# Implementation roadmap

[Project guide](../README.md) · [Hardware test plan](research/hardware.md) · [Decision log](decisions/README.md)

The first useful result is a text exchanged between two people through a stock iPhone and a Linux CLI. Each milestone ends with an observable result. Dates and supported devices depend on the hardware findings. The [M0 individual SMS gate passed](research/m0.md) on one setup. M1 can begin. The remaining compatibility matrix, including iMessage and RCS, stays open.

| Milestone | Deliverable | Depends on |
| --- | --- | --- |
| M0 | Evidence that one-to-one Bluetooth texting works on a documented setup | Test devices |
| M1 | Reusable Rust protocols and a simulated phone | M0 traces and findings |
| M2 | Persistent daemon and CLI for one phone | M1 |
| M3 | Recoverable daily use and a packaged CLI preview | M2 |
| M4 | Classic desktop application and Arch desktop preview | M3 and toolkit decision |
| M5 | TUI and complete modular Arch release | M4 |
| Research | Verified group addressing, optional providers and Android | Independent experiments after M0 |

## M0 · Prove the phone path

1. Record iOS, adapter, firmware, kernel, BlueZ, permission and carrier details. Use test contacts with access to both ends.
2. Build a disposable Rust probe. Discover MAP and PBAP via SDP, open RFCOMM, navigate the inbox, retrieve a body and submit a one-recipient text. A BlueZ OBEX comparison can isolate implementation differences.
3. Register MNS, compare notifications with inbox listings and measure what survives a reconnect. Try PBAP and ANCS separately. Run the [test matrix](research/hardware.md).
4. Publish sanitized findings and a supported, unavailable or unverified label for each operation.

**Exit when** a receiving device confirms the exact text and intended recipient, a reply is retrieved on Linux, and both work again after a reconnect on at least one setup. Record actual service routing separately. If a path fails, isolate permissions, adapter and protocol behavior before expanding scope. Missing RCS evidence blocks an RCS support claim, not an SMS preview.

## M1 · Build the protocol foundation

- Extend the probe workspace with reusable crates and CI. Implement framed OBEX over asynchronous streams, then MAP, bMessage, MNS and PBAP with vCard parsing. Add optional ANCS behind its own capability.
- Simulate both sides of MNS and MAP over in-memory streams. Test real packet limits, folder changes, fragmented responses, malformed input and timeout recovery.
- Replay the M0 exchange on hardware with the independent implementation. Maintain a specification and experiment reference for each iOS quirk.

**Exit when** automated tests reproduce a send, receive, reconnect and lost acknowledgement without a phone. The hardware run still works with contact sharing and ANCS disabled. Unsupported payload sizes fail before transmission.

## M2 · Deliver the first complete CLI workflow

- Introduce the daemon, device actor, provider contract, encrypted store, migrations and versioned local socket. Add a shared client library.
- Support pairing and reuse, status, contacts, conversations, send, search and event watching. Start with one configured device. Use stable local IDs from the first migration.
- Persist send intent and request IDs atomically. Keep each operation tied to its device, provider and destination. Add failure injection around every external submission.

**Exit when** two clients see the same message and status, restarting the daemon retains history, replaying a request does not resubmit it, and a locked keyring never produces a plaintext database. Confirm the Bluetooth build uses no external network services.

## M3 · Harden daily use

- Add multiple saved phones, one active at a time. Handle sleep, adapter resets, permission changes, user pause, backoff and missed events.
- Add shared drafts, cancellable send-on-reconnect, conservative group detection, notification privacy and configurable integration permissions.
- Package `tuxt-daemon` and `tuxt-cli` for Arch. Verify user service enablement, opt-out, upgrades and clean removal of binaries without deleting history.

**Exit when** switching phones cannot release another phone's queue, a crash after submission never triggers an automatic resend, detected groups cannot receive replies through any API, and reconnection gaps are visible. Run the hardware matrix and publish results with the CLI preview.

## M4 · Ship the Classic GUI preview

Prototype GTK4 and Iced against the same simulated client during M3. Record the [comparison](product/design.md) before choosing the toolkit. Build integrated onboarding, conversations, search, compose, settings and notification activation. Package `tuxt-gui`.

**Exit when** a new user can pair and text without a terminal, returning users can open cached history offline, and the daemon keeps receiving after GUI exit. Test the two-minute onboarding target, keyboard-only use, narrow tiles and live light/dark Omarchy changes without losing drafts, selection or scroll position.

## M5 · Complete the Arch release

Build the Ratatui client on the same SDK. Package `tuxt-tui` and the `tuxt-messenger` metapackage. Test each frontend installation independently and together on a clean Arch user account. Document build, installation, rollback, recovery and known device limitations against the actual release.

**Exit when** the CLI, GUI and TUI agree after concurrent actions and reconnects, CLI-only installs avoid GUI dependencies, the compatibility report distinguishes observed and unknown services, and privacy and upgrade tests pass. Verify release artifacts before publishing package instructions.

## Research beyond the first release

**Reliable groups are the first capability gap to investigate.** Test stable identity through renames and membership changes, two groups with identical names, and recipient-confirmed delivery to the existing thread. Require all intended recipients, no private side messages and no unintended recipients. If Bluetooth cannot meet these conditions, keep groups read-only on that provider.

Evaluate optional Apple history in read-only mode before any cloud writes. Independently verify iPhone-originated Text Message Forwarding, account risks, credential isolation and licensing. Explore user-managed bridges and Android after defining their capability and identity rules. Hybrid reconciliation, media, reactions, other distributions and simultaneous active phones are outside the first release. No future integration is a prerequisite for local Bluetooth use.
