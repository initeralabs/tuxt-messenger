# Tuxt Messenger

M3 is complete as a [limited-compatibility CLI preview](docs/development/m3-preview.md). M4 targets the [Classic desktop preview](docs/roadmap.md#m4--ship-the-classic-gui-preview) using [GTK4 with Rust bindings](docs/decisions/toolkit-preview.md). Start with these records and the [development guide](docs/development/README.md). Update this entry point when the active milestone changes.

- Keep the default path local to Linux and the paired phone. Isolate BlueZ from reusable Rust protocol code. Preserve the working M0 probe for comparison.
- Use synthetic fixtures. Keep addresses, contacts, message text, handles and raw Bluetooth output out of chat, commits and CI logs. For live tests, use a private local terminal and report aggregate outcomes. Obtain explicit authorization for each real send. Never automatically retry an uncertain submission.
- Follow the workspace MPL-2.0 conventions. Run formatting, locked workspace tests and Clippy as documented in the handoff. Keep hardware evidence separate from simulated results.
- Write every shell script for physical hardware testing as a reusable Bash file in `tools/` (for example, `tools/m3-preflight.bash`). Run the repository file instead of asking operators to paste shell snippets. Keep read-only checks separate from state changes and sends. Use stable, sanitized results and meaningful exit codes. Test with synthetic fixtures before live use. Never run hardware tests in CI.
- Keep private inputs off the command line, in private terminal prompts or stdin. Do not request credentials or raw logs in chat. Obtain fresh explicit authorization for each real send, manual reply, retry or queue entry that could dispatch. Stop on uncertainty and inspect receipts read-only.
