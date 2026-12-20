# Local client and CLI

See the [preview limits](m3-preview.md) and [device, draft, queue and cursor commands](m3-checkpoints.md#operator-contract).

Build the sibling executables with `cargo build --locked -p tuxtd -p tuxt-cli`.
Start `tuxtd` in the user's private desktop session. The CLI checks the private
runtime directory and socket permissions, verifies the server UID and negotiates
API version 2. There is no TCP endpoint. The [SDK](../../crates/client/src/lib.rs)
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
| `tuxt devices` | Check the selected local ID and current selection revision |
| `tuxt save-device` | Supply one locator on stdin. Saving alone leaves the selection unchanged |
| `tuxt select-device --revision N` | Supply a saved local ID on stdin. Switching leaves the new route paused |
| `tuxt pair` | Supply one phone's Bluetooth address on stdin for pairing or reuse |
| `tuxt connect`, `tuxt disconnect` | Control the configured phone connection |
| `tuxt contacts` | Read the cache. Use `--refresh` to request a fresh phonebook |
| `tuxt conversations` | Read the cached conversation snapshot |
| `tuxt messages` | Read cached history. Use `--address` with an exact address on stdin to filter |
| `tuxt search` | Supply a single-line query of up to 4096 bytes on stdin for cached search |
| `tuxt watch --after SEQ` | Follow changes after a snapshot sequence. Omitting `--after SEQ` starts at zero |
| `tuxt draft --revision N` | Read the draft for one direct recipient supplied on stdin |
| `tuxt update-draft --stdin` | Update or delete a draft using the selection and draft revisions |
| `tuxt request-id` | Generate a local UUID to keep privately before submitting |
| `tuxt send --stdin` | Read one direct request as a JSON object |
| `tuxt queue --stdin` | Authorize one delayed submission with a revision and explicit consent. It can dispatch immediately if online |
| `tuxt outbox --revision N` | Review pending, queued, submitting and unknown items on the selected phone |
| `tuxt receipt --revision N` | Read a private request UUID on stdin. Inspect its saved outcome without submitting anything |
| `tuxt cancel` | Read a local message UUID on stdin and attempt cancellation before dispatch |

A send requires fresh explicit authorization for one verified individual.
The input object has three string fields and requires the integer selection revision for multiple phones. Use `client_request_id`
for the generated UUID, `recipient` for the exact direct destination and
`text` for the body. The CLI limits input to 256 KiB, the destination to
254 bytes and text to fewer than 32 KiB. Protocol limits may be smaller.
Only explicit direct destinations are supported. Delayed submission requires the separate queue command.

Before resuming a route, confirm the phone and revision in `tuxt devices`.
Review `tuxt outbox --revision N` privately. It includes held items and
excludes terminal successes, failures and cancellations. While `truncated`
is true, add the number of rows returned to the running offset and use
`tuxt outbox --revision N --offset COUNT --sequence SEQ` with the original
sequence. On `expired`, verify the phone again and restart from page one.
This read-only snapshot cannot prevent another client from adding work
after the check. Stop other senders before controlled validation.

Keep the request ID for reconciliation. After a lost response, verify the
selected phone with `tuxt devices` and supply its current revision to
`tuxt receipt --revision N`. The read-only `messages.receipt` call returns
the local message ID, status, selection revision and whether a queued item
is held after switching. It works while disconnected. An absent request
and a request on another phone both return `not_found`. An in-flight
admission can still commit after a lookup. Missing or uncertain results
never authorize another submission.

Identical replay uses the same request
ID, recipient and text. Reusing the ID with different fields conflicts. A lost
response leaves submission uncertain. Inspect cached history before deciding
whether to take further action. Never automatically retry. A new request ID
can create a second submission. Acceptance alone gives no delivery evidence.

## Local protocol

Each JSON-RPC 2.0 object uses a four-byte unsigned big-endian length and up
to 1 MiB of UTF-8 JSON. The SDK permits one call at a time with a 180-second
deadline. It correlates numeric IDs and drops the connection on cancellation, timeout, malformed reply
or mismatched ID. The SDK treats a malformed submission receipt as
uncertain. Duplicate fields, other malformed events and sequence gaps stop
the watch without advancing the cursor. `system.hello` takes a numeric
`version` before other calls.
Method names and parameter shapes are defined in `tuxt_client::Method`.
A typed fault has a numeric code and a stable snake-case message.

For a consistent view, start with a snapshot, keep its revision and sequence and call
`events.next_scoped` with that revision and `after` set to the sequence. Each long poll returns one
committed invalidation or null on idle timeout. Reload the affected view and
advance the cursor only after handling the change. On `expired`, obtain a new
snapshot. On authorization loss stop reading. The CLI emits one JSON object per
event and exits on errors. It does not persist cursors.

The [M4 daemon](daemon.md#m4-daemon-decisions) also authorizes the
sibling GUI. The two clients share local request identities and receipts.
The [M5 terminal client](m5.md) uses the shared v2 SDK with a
[restricted sibling grant](daemon.md#m5-terminal-permissions). Pairing,
unlock and device control remain with the CLI and Classic.

- `messages.history` takes the selection revision, an optional address,
  offset and optional sequence. Without an address it lists conversations.
  An exact address selects direct history and excludes ambiguous rows.
  Use the returned sequence and cumulative row count for subsequent pages.
  Reload from zero on expiry. Keep ambiguous and group rows isolated by ID.
- `drafts.list` takes the selection revision and returns up to 100 active
  recipients plus a truncation flag. Fetch each draft by revision before
  editing. Deleted drafts retain their revision but disappear from this list.
- Classic uses `Client::pair_new` on one v2 admin socket. It sends
  `devices.pair_new` with locator, revision and a fresh non-nil UUID `setup_id`. It requires a new bond.
  An already paired scan result fails closed. Only the older
  `Client::pair_interactive` method allows reuse through
  `devices.pair_interactive`. A private prompt returns revision,
  one-use challenge and six ASCII digits as a code string. Only the next
  RPC on that socket can answer with `devices.confirm_pair`, a fresh RPC
  ID, matching revision and challenge, and an explicit approve boolean.
  The code stays out of the answer. A negative answer or socket closure
  cancels. Prompts expire after at most 30 seconds. A new bond returns
  `paired_paused: true` and revision. Only a separate reviewed connection
  opens MAP. Only the older RPC can return `connected: true` on reuse.
  Never replay a lost response.
- `devices.resume_permission_setup` takes the selected revision and `setup_id` on a v2
  admin socket after empty outbox review. It performs at most one MAP
  handshake on a paused route. Success returns the revision with
  `handshake: true` and `paused: true`. This does not certify permission.
  Close the socket to cancel. Never fall back to `devices.connect` on
  error or a missing reply.
- Keep the same setup ID through a permission review or create a new one
  for a standalone setup. On dismissal, `devices.release_setup` takes the
  revision and setup ID. Only the current paused owner can release its
  temporary connection. A stale close returns `released: false` without
  pausing a newer session. Never substitute an unconditional disconnect.
- On a dedicated v2 admin socket, call `devices.scan_next` with the current
  revision repeatedly until `finished` is true. Each intermediate reply
  carries discovery results. Close the socket to stop early. Use a new
  socket for each scan. No scan selects or pairs a device.
- `devices.discover` takes a scan flag. The reply includes the selection
  revision, devices and an `incomplete` flag. A device’s `signal` flag indicates
  an available signal sample during active discovery. The `phone_class` flag
  reflects Bluetooth device class. Missing hints are unknown. Neither hint
  proves identity or MAP support. Keep these fields private.
- `devices.cancel_pair` takes the
  current selection revision on a separate socket for legacy CLI pairing. Neither grants consent
  to connect or submit.


Client-side checks complement daemon authorization. A matching UID cannot
isolate applications from hostile same-user code. Review the [optional read-only grant](m3-checkpoints.md#desktop-and-access).

Run `cargo test --locked -p tuxt-client -p tuxt-cli` for synthetic negotiation,
framing, fault and private-input tests. These tests use memory streams and
exercise neither the system session nor real devices.

## Historical M2 single-submission check

Do not use this procedure for M3 validation. It predates automatic
reconnection and the queue. See the [M3 test plan](../research/hardware.md)
for the current authorization boundary.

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
