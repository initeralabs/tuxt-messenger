# Tuxt Messenger

Start with the [M3 handoff](docs/development/m3.md), [roadmap](docs/roadmap.md) and [development guide](docs/development/README.md). Update this entry point when the active milestone changes.

- Keep the default path local to Linux and the paired phone. Isolate BlueZ from reusable Rust protocol code. Preserve the working M0 probe for comparison.
- Use synthetic fixtures. Keep addresses, contacts, message text, handles and raw Bluetooth output out of chat, commits and CI logs. For live tests, use a private local terminal and report aggregate outcomes. Obtain explicit authorization for each real send. Never automatically retry an uncertain submission.
- Follow the workspace MPL-2.0 conventions. Run formatting, locked workspace tests and Clippy as documented in the handoff. Keep hardware evidence separate from simulated results.
