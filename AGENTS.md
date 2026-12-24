# Tuxt Messenger

M5 has a locally verified [terminal and Arch candidate](docs/development/m5.md#local-candidate-evidence). Review the [M5 checkpoints](docs/development/m5.md) and [recovery rehearsal](docs/development/m5-recovery.md) alongside remaining M4 validation. M3 is complete as a [limited-compatibility CLI preview](docs/development/m3-preview.md). M4 is validating the [Classic desktop preview](docs/roadmap.md#m4--ship-the-classic-gui-preview) using [GTK4 with Rust bindings](docs/decisions/toolkit-preview.md). Start with these records, the [M4 checkpoints](docs/development/m4.md) and the [development guide](docs/development/README.md). Update this entry point when the active milestone changes.

- Keep the default path local to Linux and the paired phone. Isolate BlueZ from reusable Rust protocol code. Preserve the working M0 probe for comparison.
- Use synthetic fixtures. Keep addresses, contacts, message text, handles and raw Bluetooth output out of chat, commits and CI logs. For live tests, use a private local terminal and report aggregate outcomes. Obtain explicit authorization for each real send. Never automatically retry an uncertain submission.
- Follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) for commit subjects and pull request titles. Use `type: description` or `type(scope): description`, for example `fix(bluetooth): handle stalled service discovery`.
- Follow the workspace MPL-2.0 conventions. Run formatting, locked workspace tests and Clippy as documented in the handoff. Keep hardware evidence separate from simulated results.
- Write every shell script for physical hardware testing as a reusable Bash file in `tools/` (for example, `tools/m3-preflight.bash`). Run the repository file instead of asking operators to paste shell snippets. Keep read-only checks separate from state changes and sends. Use stable, sanitized results and meaningful exit codes. Test with synthetic fixtures before live use. Never run hardware tests in CI.
- Keep private inputs off the command line, in private terminal prompts or stdin. Do not request credentials or raw logs in chat. Obtain fresh explicit authorization for each real send, manual reply, retry or queue entry that could dispatch. Stop on uncertainty and inspect receipts read-only.

## Bluetooth reconnect checks

- Use `bash tools/m3-link-check.bash` for passive cache inspection in a private terminal. A successful exit confirms link eligibility only. Report BlueZ discovery separately from MAP and MNS.
- For authorized live validation use `cached_locator(True)` from `tools/m3_private.py`. It samples the same connected bond for up to 30 seconds if discovery is incomplete. Stop on identity changes, lost connection, unsafe or unknown state. Use `allow_unresolved=True` only for rechecks after admission.
- `link_readiness=direct_verification_required` permits only the already authorized check. Require secure MAP and the expected mailbox operation, plus MNS for notification workflows. Stop on failure or refusal. Never cycle the link, restart BlueZ or re-pair just to clear the flag. Never retry an uncertain submission.
- Run `python3 -I -B tests/m3_daemon_check.py` for synthetic readiness and recovery coverage. See the [operator checklist](docs/development/m3-daemon-validation.md).
