# M2 · Local client and CLI

Build the sibling executables with `cargo build --locked -p tuxtd -p tuxt-cli`.
Start `tuxtd` in the user's private desktop session. The CLI checks the private
runtime directory and socket permissions, verifies the server UID and negotiates
API version 1. There is no TCP endpoint. The [SDK](../../crates/client/src/lib.rs)
contains no Bluetooth or database code.

## Private operation

Use an unrecorded terminal. The CLI writes JSON results to stdout, including
private message and contact data when requested. Do not share that output.
The terminal may echo stdin and retain it in scrollback. Use a private pipe
when needed. Errors on stderr use stable tags. An interrupted send response
carries `status` set to `unknown` and `retry` set to false. The final `--json` option
is accepted for scripts. Commands read private input from stdin until EOF
(Ctrl-D on a fresh line in a terminal). Never pass it as an argument or paste
it into a shell command. Single-line input may end in LF or CRLF.

| Command | Behavior |
| --- | --- |
| `tuxt setup` | Explicit first setup |
| `tuxt unlock` | Request access to the existing store and retry |
| `tuxt status` | Check current service and phone capabilities |
| `tuxt pair` | Supply one phone's Bluetooth address on stdin for pairing or reuse |
| `tuxt connect`, `tuxt disconnect` | Control the configured phone connection |
| `tuxt contacts` | Read the cache. Use `--refresh` to request a fresh phonebook |
| `tuxt conversations` | Read the cached conversation snapshot |
| `tuxt messages` | Read cached history. Use `--address` with an exact address on stdin to filter |
| `tuxt search` | Supply a single-line query of up to 4096 bytes on stdin for cached search |
| `tuxt watch --after SEQ` | Follow changes after a snapshot sequence. Omitting `--after SEQ` starts at zero |
| `tuxt request-id` | Generate a local UUID to keep privately before submitting |
| `tuxt send --stdin` | Read one direct request as a JSON object |
| `tuxt cancel` | Read a local message UUID on stdin and attempt cancellation before dispatch |

A send requires fresh explicit authorization for one verified individual.
The input object has exactly three string fields. Use `client_request_id`
for the generated UUID, `recipient` for the exact direct destination and
`text` for the body. The CLI limits input to 256 KiB, the destination to
254 bytes and text to fewer than 32 KiB. Protocol limits may be smaller.
No display-name, group, fallback or queued destination is supported.

Keep the request ID for reconciliation. Identical replay uses the same request
ID, recipient and text. Reusing the ID with different fields conflicts. A lost
response leaves submission uncertain. Inspect cached history before deciding
whether to take further action. Never automatically retry. A new request ID
can create a second submission. Acceptance alone gives no delivery evidence.

## Local protocol

Each JSON-RPC 2.0 object uses a four-byte unsigned big-endian length and up
to 1 MiB of UTF-8 JSON. The SDK permits one call at a time with a 180-second
deadline. It correlates numeric IDs and drops the connection on cancellation, timeout, malformed reply
or mismatched ID. The SDK treats a malformed submission receipt as
uncertain. A malformed event or a gap in the sequence stops the watch
without advancing the cursor. `system.hello` takes a numeric `version` before other calls.
Method names and parameter shapes are defined in `tuxt_client::Method`.
A typed fault has a numeric code and a stable snake-case message.

For a consistent view, start with a snapshot, keep its sequence and call
`events.next` with `after` set to that sequence. Each long poll returns one
committed invalidation or null on idle timeout. Reload the affected view and
advance the cursor only after handling the change. On `expired`, obtain a new
snapshot. On authorization loss stop reading. The CLI emits one JSON object per
event and exits on errors. It does not persist cursors.

The daemon restricts production connections to the sibling CLI executable.
Client-side checks complement daemon authorization. A matching UID cannot
isolate applications from hostile same-user code. Keep third-party integrations
disabled pending a grant design.

Run `cargo test --locked -p tuxt-client -p tuxt-cli` for synthetic negotiation,
framing, fault and private-input tests. These tests use memory streams and
exercise neither the system session nor real devices.

## Private single-submission check

For the maintainer's local checkout, use the executable
[operator script](../../tools/m2-send-check.bash) from a private terminal
with the daemon stopped. It requires an existing configured phone, unlocked
desktop Secret Service, Python 3 and a systemd user manager supporting
address family restrictions. The wrapper restricts sockets to Unix and
Bluetooth. The script owns its daemon processes and suppresses raw output.

- `--check-only` verifies readiness and reopens the configured store offline.
- `--one-send` requires fresh authorization for a single controlled individual
  test. Enter the destination twice and one short, unique, non-sensitive line
  privately. The phone reconnects and scans the Inbox before the final
  confirmation. Press Enter at that prompt to cancel. Never paste a sequence
  of answers. The script makes at most one submission call. Its request ID
  remains private and is persisted by the daemon with the encrypted intent.

Acceptance requires separate confirmation at the recipient. The script
compares two client views and reopens the accepted record after restart.
A subsequent verification failure does not undo acceptance. If interrupted
or uncertain, inspect private history and the receiving device. Do not
rerun the script to recover an outcome. A fresh invocation generates a new
request ID and can create a duplicate. Report only sanitized results.

Run `python3 -I -B tests/m2_send_check.py` for synthetic checks of cancellation,
destination mismatch, rejection, lost response, uncertainty, acceptance
and verification failure. They replace the CLI, daemon and terminal input.
