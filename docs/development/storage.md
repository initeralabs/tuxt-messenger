# Encrypted history and durable submissions

The storage tests run offline. Use
`cargo test --locked -p tuxt-core -p tuxt-storage`. These are synthetic tests
with a fake key source. They never open a desktop keyring, contact a phone or submit real messages.

## Boundaries

- [Core](../../crates/core/src/lib.rs) accepts a complete inbound observation.
  It creates a UUIDv7 local message ID and reconciles evidence for one identity.
  It never matches on text or time. The provider supplies stable UUID tokens
  for provider, account, device and store, including the store instance in the
  last token. Session generations and page offsets do not belong in identity.
  MAP code must validate the handle and supply its unsigned numeric
  value as eight big-endian bytes. Only tests in this crate depend on MAP.
- [Store](../../crates/storage/src/lib.rs) owns a bounded Tokio queue and
  one dedicated thread. Key retrieval, SQLCipher and disk work stay on that
  thread. Once admitted, a job can finish even if its caller disconnects.
  Close drains the queue. Callers cannot run arbitrary SQL.
- [Migration 1](../../crates/storage/src/001.sql) separates local IDs in
  `messages` from `external_messages`, unique by the four concatenated
  fixed-width tokens and provider identifier. `evidence` retains full text,
  original and disputed addresses, service, source time and first observation
  time. Missing facts can be filled in. Unknown service stays unknown without
  evidence. Missing and whitespace-only senders remain ambiguous until
  a single sender is supplied. Existing blank senders are treated as absent
  when read, without rewriting the stored evidence. A disputed address or the first conflicting retrieval also makes
  status ambiguous. That conflict is retained alongside the original and freezes
  further content reconciliation. New group evidence can still make
  the original or disputed row read-only. At open, the upgrade transaction
  flags comma- or semicolon-separated addresses in either sender field,
  including unclassified rows from early schema 4 previews. It preserves
  the addresses and change sequence. Take a fresh snapshot after upgrading.
- One immediate transaction updates the mapping, evidence, per-scope
  `progress` and global `changes`. Checkpoints are monotonic unsigned counters
  supplied by the provider. A checkpoint is independent of event
  sequence and says nothing about history completeness. Replay may advance
  progress alone. Only a material change appends an invalidation with a
  sequence and local ID. The worker broadcasts a payload-free wakeup after commit. Use
  `next_change` after restart or lag and reload current state by ID.
  Event retention, store resets and production checkpoint semantics remain open.

## M2 paired route and durable sends

[Migration 2](../../crates/storage/src/002.sql) runs after validating the key,
application ID and schema version. It upgrades version 1 in one transaction.
The worker admits no calls until migration and recovery commit. A failed
upgrade leaves the previous version available to retry with its original key.

- Schema 2 used a singleton route. The M2 daemon supported only initial
  binding or reconnection to that exact scope and locator. A complete contact refresh replaces
  the cache in one transaction. Search matches literal substrings of text,
  addresses and cached names with SQLite's ASCII case folding.
- Message snapshots read the high-water change sequence and rows in a
  single transaction. Results are newest first and capped at 256 rows.
  SQL ranks metadata before loading bodies. If address and body bytes reach
  one MiB, the page stops with the row reaching that threshold. The daemon
  can then signal truncation under its stricter serialized frame budget.
  Conversations group exact addresses. Missing and disputed senders remain
  separate. Contact edits do not advance the message event stream.
- The [outbox](../../crates/storage/src/outbox.rs) persists the message ID,
  immutable route, explicit individual recipient, body and caller-scoped
  request ID with a pending event. Replay returns the same ID and current
  state even offline. Changing arguments returns a conflict.
- Pending work can be cancelled or failed before dispatch. Exactly one
  claim can transition it to submitting. The daemon checks capability and
  can contact the provider only after a successful claim commit. There is
  no open transaction across provider I/O. Acceptance, definite failure
  and unknown outcome each terminate the attempt with a durable change.
- Startup converts interrupted pending work to failed and submitting work
  to unknown in the recovery transaction. Neither is retried. Acceptance
  alone cannot prove delivery. A fresh explicit send requires a new ID.

Tests inject database failures when appending changes for intent, claim
and outcome. They check concurrent replay and claims, cancellation, lost
capability, restart, cached searches, scope isolation and marker scans for
contacts, requests and outbound payloads.

## M3 offline storage review

[Migration 3](../../crates/storage/src/003.sql) supports multiple saved
routes. At the first review point only storage tests could switch.
The [new daemon](m3-checkpoints.md) exposes guarded switching and applies
[migration 4](../../crates/storage/src/004.sql) in the same transaction.
Existing routes start paused. The migration retains outbox row IDs and
classifies all existing intents as immediate. New delayed requests carry
explicit consent and the admission revision. Draft deletion stores a null
body with the incremented draft revision to prevent stale recreation.
Group evidence is sticky and keeps the message out of direct threads. Opening a store with this build **upgrades it**.
Use temporary synthetic stores for this review.

### Upgrade and rollback

- Fresh creation still publishes schema 1. An immediate transaction checks
  the application ID and version, applies unchanged migration 2 if needed,
  upgrades schema 2 and recovers interrupted submissions. The worker checks
  the version, selection row, history view, foreign keys and inbound versus
  outbound ID ownership before commit. No jobs run until commit succeeds.
- Foreign keys stay enabled. Rename the old parent and both children,
  copy the exact scope and locator into the new route table, rebuild contacts
  and outbox against that parent, then drop old children before their parent
  and recreate the view. Copy outbox rowids to retain recovery order. Allow
  room for both copies and the rollback journal during migration.
- Existing message IDs, evidence, mappings, progress and change rows stay
  in place. Several external references in one scope can identify one
  message. History shows it once. Opening a store rejects a local ID shared
  across scopes or between inbound and outbound records. An existing route
  starts selected at revision zero. An unconfigured store has a null
  selection. Historical scopes without bindings remain inaccessible.
  Saving cannot attach a locator to orphaned mappings or checkpoints.
- On failure stop the writer and retain the encrypted file, sidecars and
  original key together. Resolve the key, permissions, disk space or schema
  issue before reopening in existing mode. SQLite can roll back an interrupted
  transaction on reopen. Never remove a journal to force an open. M2 rejects
  version 3. There is no downgrade, automatic reset or replacement key.

### Selection and pending work

Saving and selecting run on the existing serialized worker. Saving requires
an exact repeat or a new scope and locator. ASCII case variants collide,
consistent with M2 reconnect checks. Locators cannot identify a physical
device across bond changes. The caller remains responsible for verifying
the binding. Initial binding atomically saves and selects in an empty
registry. Saving alone never selects. If routes exist without a selection,
the daemon rejects first pairing before contacting the provider.

Selection checks the expected persistent revision inside the transaction.
An unchanged choice at the current revision is a no-op. Changing scope
increments the revision, so a stale request fails even after switching away
and back. No selection performs provider I/O. A submitting claim blocks
switching until its outcome commits or startup recovers it as unknown.
A pending intent retains its admission revision. After switching it cannot
be claimed or failed by a stale provider callback even upon return. It can
still be cancelled on its original phone. Startup fails pending intents across all scopes once, preserving M2
recovery. Neither recovery nor replay grants a fresh attempt.

Reads and writes check the selected scope, including ID lookup, contact
replacement, checkpoints and receipt transitions. Caller/request uniqueness
remains global. A different route, recipient or body conflicts. Only the
original selected scope can retrieve a matching receipt.

### Replay boundary

Snapshots retain the global committed high-water sequence. A switch records
that sequence as the minimum replay cursor without appending a message
change. Replay checks the very next global row. A foreign or unowned ID
(including recovery on an inactive phone), discontinuity or out-of-range
cursor returns `expired`. Clients resnapshot instead of skipping events.
Wakeups carry no cached IDs.

A numeric cursor equal to the switch boundary cannot distinguish sessions.
The daemon now pins watches and admissions to a selection revision.
Reject old revisions even at equal sequences,
invalidate cached rows and subscriptions, and reload a consistent snapshot.
The daemon must also drain old admissions and reject late callbacks by
session generation, including after a return to the same phone.

The [two-phone tests](../../crates/storage/src/tests/routes.rs) run in the
locked workspace CI suite. They use real temporary SQLCipher files and
synthetic inputs. The crash test also exits mid-upgrade with a hot journal.
A daemon test counts fake provider calls when replaying recovered requests
offline and after reconnecting.
This slice adds no Cargo or native dependency, lockfile change or license
exception. The distribution review below still applies.

## Setup and recovery

The caller supplies a trusted private directory (0700) and chooses creation
or existing history explicitly. Creation rejects an existing database or
sidecars. The worker checks SQLCipher 4 and reads the schema after keying.
It builds a private staging file, commits DDL, application ID and version in
one transaction, syncs, installs without replacement and reopens the file.
An interrupted setup may leave encrypted staging files. Never infer permission
to replace a key or database from their absence. Existing mode opens without
create, checks file and sidecar permissions (0600) and rejects an empty,
unreadable, foreign or unsupported store. Wrong keys and corruption may both
produce an unreadable result.

The worker passes 32 secret bytes directly to SQLCipher's key API for its
standard key derivation. Rust uses a zeroizing buffer. Temporary tables stay
in memory. Native SQLCipher logging is disabled process-wide and errors omit
payloads and paths. Tests inspect the database, active WAL and shared memory,
hot rollback journal, private temporary directory and captured child output.
A forced exit during a simulated schema upgrade exercises recovery separately
from failure of the first migration.

Marker scans sample these states only. File sizes and access patterns remain
visible. This assumes a trusted process, directory ancestry and single writer.
It does not protect unlocked memory, swap, crash dumps or a compromised user.
The [daemon](daemon.md) checks directory ownership, holds an instance lock
and uses Secret Service. No key recovery is implemented.

## Build and distribution review

Install a C compiler and OpenSSL development headers in addition to the
[workspace prerequisites](README.md). Use `base-devel` and `openssl` on
Arch or `build-essential` and `libssl-dev` on Ubuntu.

- The locked rusqlite build uses libsqlite3-sys 0.35.0 with bundled SQLCipher
  Community 4.6.1 (SQLite 3.46.1) and the system OpenSSL libcrypto. No system
  SQLite or SQLCipher package is required. Review bundled engine updates
  separately from OS updates before deployment.
- Preserve Zetetic's BSD-3-Clause notice and disclaimer from
  `libsqlite3-sys-0.35.0/sqlcipher/LICENSE` in binary distribution materials
  and retain it in redistributed source. Observe the non-endorsement term.
  SQLite core is public domain. Retain applicable Apache-2.0 license and
  notices when distributing OpenSSL 3 or later.
- UUIDv7 uses the workspace's existing uuid dependency. Tokio provides
  channels, tempfile stages private files and zeroize clears the Rust key
  buffer. The locked license check covers the Cargo graph. The storage-specific
  exception is Zlib for foldhash 0.1.5 via rusqlite, hashlink and hashbrown.
  Its permissive terms require accurate attribution of origin, marking altered
  source and preserving the notice in source distributions.
