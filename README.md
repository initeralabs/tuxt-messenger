![Tuxt penguin logo and wordmark](assets/brand/tuxt-on-dark-1280x640.png)

# Tuxt Messenger

**Texting for Linux.** Tuxt is an open-source messenger for individual texts through a paired stock iPhone. The phone handles service routing.

**M3 is complete as a [limited-compatibility CLI preview](docs/development/m3-preview.md).** See [Build and install on Arch Linux](packaging/arch/README.md) for local testing. One setup delivered a controlled SMS and iMessage on earlier M3 builds. The new Bluetooth service discovery client passed a receive-only check. See the [compatibility limits](docs/research/hardware.md#m3-cli-preview-compatibility-summary) before testing. The [M4 Classic desktop preview](docs/development/m4.md) is under validation.

**[M1 validation](docs/research/hardware.md#m1-validation--2026-12-18) passed on one iMessage setup.** The [M1 hardware runner](tools/m1-check/README.md) exercises the new protocol crates. The [M0 probe](tools/probe/README.md) remains available for comparison. In M0, individual SMS and email-addressed iMessage worked before and after reconnect. RCS delivery and a delayed reply were verified separately. See the [M0 evidence summary](docs/research/m0.md) for limits.

The default path uses Bluetooth, with no companion app, Mac, Apple Account sign-in on Linux, relay or Linux internet connection. The phone still needs its usual carrier or internet service. The CLI, GTK4 desktop client and [Ratatui terminal client](docs/development/m5.md) share a per-user Rust daemon. Try the terminal with invented data using `cargo run --locked -p tuxt-tui -- --demo`.

## Planned product experience

- Arch Linux and Omarchy first. Pair inside Tuxt or select an existing pairing. On iPhone, open Settings → Bluetooth, tap the information button beside this computer and enable **Show Notifications**. Contact sharing is optional.
- Send one person a text, search cached conversations offline and explicitly queue a message for reconnection.
- History can have gaps. The phone may omit outgoing messages and hide the service used.
- Detected groups open read-only. Reliable group participation is a future goal. Tuxt will never approximate a group reply by sending separate private texts.

## Project guide

| Start here | What it covers |
| --- | --- |
| [Product specification](docs/product/specification.md) | Installation, pairing, daily use and limitations |
| [Visual design](docs/product/design.md) | Classic layout, [app icon (SVG)](packaging/desktop/org.tuxt.Messenger.svg), keyboard access, Omarchy themes and toolkit evaluation |
| [Roadmap](docs/roadmap.md) | Implementation order, dependencies and release criteria |
| [M5 terminal and Arch checkpoints](docs/development/m5.md) | Terminal controls, synthetic validation, package and release gates |
| [Classic desktop preview](docs/development/m4.md) | GUI setup, safety, checkpoint evidence and limitations |
| [M3 preview](docs/development/m3-preview.md) | CLI setup, compatibility evidence and remaining validation |
| [M2 handoff](docs/development/m2.md) | Review the single-phone daemon and CLI milestone |
| [System architecture](docs/architecture/system.md) | Processes, Bluetooth, providers and recovery |
| [Messaging and local API](docs/architecture/messaging.md) | Data ownership, message lifecycle and JSON-RPC examples |
| [Privacy and security](docs/architecture/privacy.md) | Trust boundaries, encryption and access policies |
| [Design decisions](docs/decisions/README.md) | Accepted choices, trade-offs and open questions |
| [Prior art](docs/research/prior-art.md) | Source review and limits of the evidence |
| [Hardware test plan](docs/research/hardware.md) | Reproducible experiments and results template |
| [Development guide](docs/development/README.md) | Workspace plan, tests and contribution conventions |

## License

Copyright © 2026 Tuxt Messenger contributors.

Tuxt Messenger is licensed under the [Mozilla Public License 2.0](LICENSE) (`MPL-2.0`). Commercial use is welcome. If you distribute a modified build, tell recipients how to obtain the corresponding MPL-covered source, including your changes. Separate files that contain no MPL-covered code can use other licenses.

[Contributions](docs/development/README.md#licensing-and-contributions) use the same license. No contributor license agreement (CLA) is required. Third-party work retains its own license.
