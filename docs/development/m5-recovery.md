# M5 · Encrypted history recovery

## Before upgrading

1. Keep the previous matching Arch archives and the source used to build
   them. Record which frontends are installed and whether user login startup
   is enabled. Check disk space for a second database and journals.
2. In a private session, pause the selected phone and review pending work.
   Resolve any uncertain submission by inspecting its original receipt and
   the phone. Never resubmit it automatically. A restored queue may contain
   work already dispatched after the backup.
3. Close all clients and stop the user service and any foreground daemon.
   Prevent another login from starting a writer. If the writer did not
   shut down cleanly, keep the database and sidecars together and follow
   [storage recovery](storage.md#setup-and-recovery) before proceeding.
4. Preserve the private data directory at `$XDG_DATA_HOME/tuxt` (normally
   `~/.local/share/tuxt`) in a separate protected location. Keep the
   original Secret Service key available. The key is outside the database.
   Losing it can make all copies unreadable. Never run setup to repair an
   existing store. Verify ownership and permissions, 0700 for directories
   and 0600 for history files. Verify the closed copy byte for byte.
5. Upgrade the daemon and installed clients together. Follow the
   [unit lifecycle](arch.md#cli-setup-and-service-lifecycle). Check the
   existing history, selection, pause state, draft, outbox and receipts
   before considering a reconnect. Preserve the prior backup.

## If the upgrade fails

Stop writers, retain the failed state separately and check the original
keyring, ownership, free space and supported schema. Never delete sidecars
or mix them across backups. Keep any post-upgrade history for reconciliation.
A restore loses subsequent local changes and cannot undo anything on a phone.

If reverting, use the previous matching package set and its own verified
pre-upgrade backup. Remove incompatible frontend packages from the planned
transaction, including the M5 metapackage and TUI when returning to M4.
Keep the service stopped and preserve its login preference. Restore the
closed backup under its original owner with the original key. Reload the
user manager before reopening. Use a paused, isolated environment to inspect
history. Do not reconnect while restored queued actions or uncertain outcomes
remain unresolved. If the backup was not paused or cannot be verified,
leave the daemon stopped. There is no reverse schema migration.

## Rehearsal with local archives

Use an unprivileged Arch session with the [lifecycle prerequisites](arch.md#local-verification).
The variables below refer to the matching daemon and CLI archives from
the local 0.1.0-5 and previous 0.1.0-4 builds.

```sh
python3 -I -B tests/arch_lifecycle.py "$daemon" "$cli" --previous "$old_daemon" "$old_cli" --rollback
```

The fixture uses a disposable pacman root, private session bus, isolated
keyring, synthetic paused route and unavailable system bus. It checks a
closed encrypted database with no outstanding sidecars, upgrades, changes
a draft, retains the changed database, reinstalls the previous pair,
restores the saved database and upgrades again. Each reopen verifies
selection, paused state, draft revision, queued row and receipt without
dispatch. `--rollback` requires `--previous` and matching schema support.
The [M2 migration rehearsal](arch.md#cross-schema-rehearsal) is separate.

This checks local package and storage behavior only. It does not exercise
hardware, restore a lost key or certify package signatures. The lifecycle
fixture skips dependency resolution and package scripts.

### Local evidence

The isolated x86_64 rehearsal passed with 0.1.0-4 → 0.1.0-5 → 0.1.0-4
(restored backup) → 0.1.0-5. The same run included the matching 0.1.0-5
GUI archive via `--gui`, checked its installed notices and desktop files,
opened it on an isolated display with the CLI removed, and verified closed
history retention through reinstall and removal. The TUI and metapackage
are outside this two-version rollback fixture.
