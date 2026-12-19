# M3 · Limited-compatibility CLI preview

**M3 is complete as a local preview for Arch Linux.**
The preview consists of the per-user daemon, Rust client SDK, CLI and local
Arch packages `tuxt-daemon` and `tuxt-cli` (0.1.0-3). No public release or
device certification is implied. The next milestone is the
[GTK4 Classic desktop preview](../roadmap.md#m4--ship-the-classic-gui-preview).

## Using the preview

Start with the [Arch setup guide](arch.md) and
[CLI guide](cli.md). Keep the encrypted database and its Secret Service
key together. Opening older stores upgrades the schema. Do not open a
migrated store with older binaries or run setup again to recover a lost
key. Use a trusted desktop account and keep notifications private.

- Check the selected phone and its outbox before connecting. Migration
  to schema 4 pauses existing phones. Switching phones pauses the new
  selection and holds the previous phone’s queue even after switching
  back. A normal restart or same-schema package upgrade preserves the
  previous pause state. An unpaused phone can reconnect and dispatch
  previously authorized queued work without another command.
- The iPhone chooses the service. An accepted submission confirms phone
  acceptance only. For uncertain outcomes, check the scoped receipt and
  verify independently at the destination. Never retry automatically.
- Bluetooth can omit history and obscure group membership. A clear gap
  covers the latest scan window. Detected groups are read-only. A separate
  direct message goes privately to one individual.

## What passed

| Question | Evidence | Boundary |
| --- | --- | --- |
| Can selection release another phone’s queue? | Two synthetic scopes in SQLCipher exercised held work, stale revisions, cancellation and restart. Switching from a live phone to a synthetic route and back left each selection paused. | No second physical phone or real queued item. |
| Can a crash repeat a claimed submission? | Counted synthetic submissions and interruption tests recovered unknown outcomes without resubmitting. | No forced interruption during a real send. |
| Can a detected group receive replies? | Synthetic MAP evidence and client tests exercised read-only groups and rejected fan-out. | A phone may present a group as an individual conversation. |
| Are gaps visible? | Synthetic restart and stale-session tests cover the period before reconnect. Earlier builds recovered after phone restart, suspend, adapter power cycling and BlueZ restart. | Some initial connections required manual intervention. Service resolution sometimes remained incomplete. |
| How far did delivery testing go? | A controlled recipient observed one copy each of an iMessage and an SMS on earlier M3 builds. Step 33 established MAP and MNS and synchronized the Inbox with Tuxt SDP. | One existing pairing. Step 33 was receive-only and preceded the final offline fixes. |
| Can the packages preserve data? | Disposable install, upgrade, reinstall and removal passed. An unpaired M2 fixture migrated from schema 2 to 4. A prior M3 installation retained selection, draft and queue receipt. A transient user service recovered after a forced exit. | No machine-wide install or real login. Populated M2 migration used synthetic storage tests. |

See the [hardware record](../research/hardware.md#m3-cli-preview-compatibility-summary)
and [implementation checks](m3-checkpoints.md) for run-specific evidence.
The [strict notice inventory](arch.md#distribution-review) covers both
production binaries. The M0 probe and M1 runner remain research tools
outside these packages.

## Validation carried forward

| Before expanding a claim | Required follow-up |
| --- | --- |
| Multiple physical phones | Use two consenting test phones. Verify teardown, stale clients, independent histories, contacts, drafts and held queues through reconnect and restart. |
| Service and device coverage | Repeat receive, recovery and controlled delivery on the final build. Observe the actual service, copy count, replies, RCS, fallback, optional contact access and lock behavior across additional configurations. |
| Group and notification privacy | With consenting participants check real group evidence and ambiguous direct threads. Verify redaction with a real compositor lock and notification server. Keep group replies disabled. |
| Arch desktop lifecycle | Use a disposable login to verify keyring startup timing, login and logout, foreground use, opt-out and upgrade with the installed user unit. |
| M4 desktop accessibility | Verify spoken labels, reading order, restored composer focus, IME Enter handling, narrow layouts, emoji and theme switching on a physical desktop. Measure cold startup and clean installation. |
| Distribution | Run both hosted workflows against the exact candidate, verify package provenance, notices and corresponding source, and obtain separate publication approval. |

These checks remain open. Hardware checks need private
operator consent. Obtain fresh approval for every real send, manual reply,
retry or queue action that can dispatch. The preview decision authorizes
no publication, hardware access or messaging.
