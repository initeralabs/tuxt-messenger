# M4 desktop notifications

[Daemon](daemon.md) · [Classic preview plan](m4.md) · [M3 behavior](m3-checkpoints.md#desktop-and-access)

The daemon owns notifications and continues receiving after the GUI closes. Only newly committed live observations are eligible. Scans, history refreshes and outgoing messages stay silent. Desktop failures never authorize dispatch, retry or reconnection.

## Privacy and previews

The GUI's notification setting applies across phones. Off suppresses alerts. Private shows a generic alert. The desktop may retain it in notification history, revealing that a message arrived and when. Sender and message modes disclose content to the desktop notification server and potentially to its history. Use Private on shared displays. The daemon asks the screensaver service before loading a preview and again before handing it to the desktop. An unknown lock state, a missing service or ambiguous message falls back to Private. A lock after handoff cannot retract content already given to the desktop.

The initial mode comes from the daemon's `TUXT_NOTIFICATIONS` environment variable and defaults to `private`. Once changed in the GUI, the preference takes precedence on restart. The daemon stores only the mode in its private data directory's `notifications` file. A malformed preference disables alerts. Focus and activation data stay in memory.

## Activation and focus

The GUI uses a dedicated authenticated SDK v2 connection. `desktop.sync` requires read and administration rights, an unlocked vault and the current device revision. It supplies a direct address while that conversation is visible and active, otherwise null. A claim suppresses alerts for the exact direct sender on that selection only. It expires on socket closure, a revision change or after seven seconds without renewal.

Only Private mode omits the transient hint. Sender and message previews still request transient delivery even when redacted. The desktop controls retention. A history entry is a reminder. Keeping it does not extend the action lifetime.

When the GUI binary is installed alongside the daemon, a notification can offer Open. The daemon listens for the default action matching that notification and service owner for up to ten seconds. At most sixteen listeners can be active. The D-Bus application activation carries no message identity or content. The daemon retains the latest click for up to twenty seconds. The next authorized desktop sync consumes it once, verifies the selected revision and resolves the local message again. Only unambiguous direct messages can return an address. The action cannot select a different phone, unlock storage, create a draft or send a reply.

### Opening a conversation promptly

Classic wakes its desktop sync when the window becomes active and when
an unlocked snapshot first supplies the selected phone. A single worker
still serializes requests and renews focus every second. The activation
must still match the current selection revision and a direct destination.

After the [live installed check](../research/hardware.md#m4-live-installed-notification-activation),
the isolated GTK fixture measured 1,035 ms before the wakeup change and
30 ms on the final local run. This times mounting the client through
finding the direct composer’s Send control with synthetic SDK replies.
It excludes process startup, real keyring delays and compositor timing.
Reproduce with the [isolated GTK runner](m4.md#local-checks) and add
`--nocapture` after `--ignored`. The regression delays periodic renewal
past the test deadline to verify the event-driven path. The ordinary
one-second interval is exercised by `bash tools/m4-routing.bash --rehearse`.

#### Installed latency check

The locally built `0c550dd` daemon and CLI match the installed
`0e84050` executables byte for byte. For that combination only, leave
the service paused with the outbox empty, close Classic and run
`bash tools/m4-install-candidate.bash --verify-performance`. With
installation approval use `--performance` to replace only the GUI, then
`--check-installed-performance` to compare all three binaries.
The package version alone cannot distinguish these builds.

Follow the [installed procedure](#installed-operator-procedure) for one
approved session and separately authorized incoming message. Click the
new popup promptly. Observe the interval between the first visible window
and the intended conversation becoming readable without manual selection.
Record perceived delay separately from the synthetic timings. The process
monitor cannot measure compositor or conversation rendering time.

## Evidence

Run `cargo test --locked -p tuxtd notifications` and `cargo test --locked -p tuxtd desktop`. A private D-Bus simulates lock transitions, notification payloads and a click opening a test application. Session tests exercise expiry, device changes, preference persistence and receipt of a synthetic live observation after client exit. See the [installed routing](../research/hardware.md#m4-installed-notification-routing), [lock and history](../research/hardware.md#m4-installed-notification-privacy) and [background receipt](../research/hardware.md#m4-background-receipt-and-offline-search) checks for separate desktop and phone evidence.

After building the three debug binaries, run `/usr/bin/python3 -I -B tests/gui_desktop.py` with Sway, AT-SPI, Python GObject bindings, D-Bus and GNOME Keyring installed. This uses disposable session and accessibility buses, a temporary home, headless Sway and no system bus. The test activates GTK setup through AT-SPI, closes the application, creates an offline synthetic draft through the CLI, reopens it in GTK and verifies loss of keyring access clears the destination and draft. This integration test does not verify speech output or physical keyboard behavior.

## Private desktop operator checks

Run `bash tools/m4-alert.bash --rehearse` on a disposable bus first.
With the operator ready, `--click` posts one generic alert on the
desktop. Click within five seconds. The production notification listener
targets an isolated application stub for this test. It checks one-shot
consumption without activating an installed client. For `--locked`, wait
for the prompt, lock for 15 seconds and unlock. The runner checks the
compositor lock before and after notification submission. The test fails
if the screensaver API reports unlocked or Tuxt tries to load a preview.
An unavailable screensaver service also yields a generic alert. Record
what appeared separately. These checks use no phone. Do not run in CI.

## Installed GUI notification routing

Build the debug GTK client and run `bash tools/m4-routing.bash --rehearse`.
The headless Sway fixture uses wtype to provide a virtual keyboard without
typing. This lets GTK report foreground focus. A private notification
server supplies the default action. The test daemon uses a fake phone
and two synthetic conversations. It checks that the SDK consumes the
activation and reports the intended thread active at the same revision.

For a separately approved desktop check, install the matching packages
and leave the ordinary service and launcher closed. On a private desktop
run `bash tools/m4-routing.bash --installed` and click the generic alert
within five seconds. Let the application open the conversation without
selecting a row. Only the notification goes to the desktop bus. A private
bus uses a copy of the installed D-Bus service file to start the installed
GUI. The test window may close automatically. Do not send or queue.
An expired alert needs separate approval for another run. This checks
click routing independently of live phone receipt and notification history.

## Installed notification history and lock privacy

Rehearse all three modes with `bash tools/m4-routing.bash --rehearse`.
The two privacy cases activate a synthetic thread on the private bus
before testing the notification payload. They use the daemon test binary
with a fake phone and the production notification function. The installed
GUI must report the expected thread active. Only the lock query and
notification use the real desktop bus. Keep the regular service stopped.

On a private Omarchy desktop, obtain permission for each alert. Inspect
history locally before and after each check (Super+Shift+Alt+Comma by
default). Never copy the history into test output. Leave alerts untouched.

- Run `bash tools/m4-routing.bash --history` for one Private alert.
  After it expires, check whether history omitted it or kept a generic
  entry. Check that no sender or message content appears.
- Run `bash tools/m4-routing.bash --locked`. Wait for
  `privacy=lock_now`, lock normally for 20 seconds and unlock privately.
  The runner checks the compositor before and after submitting one alert
  in full preview mode. It fails if the screensaver reports unlocked or
  the daemon loads a preview. Record lock-screen visibility and history
  separately. An unavailable screensaver API exercises the safe fallback.

The runner does not read or clear desktop history. These checks cannot
establish what happens to a preview handed to the desktop before locking.

## Combined installed check

With approval to install and start the ordinary user service, first confirm
an empty outbox, Private previews and an isolated intended selection. Stop
if prior work could dispatch. Verify MAP, MNS and a complete scan, record
the baseline inbound count privately and exit GTK. After separate approval
for one incoming direct message, require exactly one eligible generic alert.
Click within five seconds. Check the intended conversation, one new stored
item and no duplicates. Reopen after the action expires to check for stale
routing. Pause, search offline, check the empty outbox and verify notification
history stayed private. Stop on ambiguity. Record aggregate counts only.
Never repeat the message to compensate for an expired action.

### Installed operator procedure

For the [candidate run](../research/hardware.md#m4-ordinary-installed-reception)
the monitor used the ordinary service. Normal client permissions and
recovery remain active. Keep other clients closed and never compose during
this check. A connection can expose phone messages to local encrypted
history. Use a private desktop and a verified empty outbox.

1. Rehearse the installed preflight, backup, status and receive scripts with
   `--rehearse`. Verify the candidate with
   `bash tools/m4-install-candidate.bash --verify`. The hashes identify
   only the exact local archives. For the generic notification history
   update at `0e84050`, use `--verify-update` instead. No physical step
   belongs in CI.
2. With fresh authorization, while stopped, use
   `bash tools/m4-installed-preflight.bash --offline-review` for existing
   history. The helper checks all outbox states using read-only SQLCipher
   and the existing unlocked desktop key. It never migrates the store.
   Stop if the selection could resume, the mode is unsafe, the review is
   inconclusive or work is outstanding. For multiple cached phones use
   `bash tools/m4-receive.bash --verified-check-only` and verify locally.
3. Only with approval for installation use the candidate installer with
   `--install` in a private terminal. For the same-version replacement
   stop the paused service, close Classic and use `--update` instead.
   Verify with `--check-installed-update` before startup. Obtain migration and backup approval
   before starting a service with older data. The one-time
   `bash tools/m4-backup-history.bash --backup` copies the closed encrypted
   database alongside the data directory under `tuxt-before-e170e9a`.
   Keep the original keyring. Never overwrite a backup or restore it
   over newer history. Check the installed unit and files, backup match
   and offline review again before starting the service.
4. Use `bash tools/m4-installed-status.bash --check` after startup.
   For a separately approved session, run
   `bash tools/m4-installed-receive.bash --live` once. Verify the phone in
   the masked prompt. This saves or reuses the verified selection and
   checks the outbox before connecting. Use a candidate CLI supporting
   `--revision` on both connect and pause. Each command checks the selection
   on its own pinned daemon session. Confirm Private previews and
   close Classic within 150 seconds. Only after background readiness
   and explicit incoming approval arrange one direct message within
   five minutes. Click the alert promptly and leave Classic open.
5. After a change the monitor samples for a GUI launch during the next
   22 seconds. It checks the sequence and latest page,
   then requests pause once before reading status and checking the outbox,
   even if connection or monitoring failed. A changed selection blocks the
   scoped pause. On `closeout=unconfirmed`, do not reconnect or assume the
   service is paused. It cannot see the notification
   or confirm which thread was shown. Independently verify status, alert
   count, activation, offline search and privacy. If interrupted or a
   closeout fails, inspect status and ensure pause before leaving.
   With profiles paused, `bash tools/m4-installed-status.bash --offline-search`
   checks the latest direct item using a private sender lookup. The runner
   and status tools are recorded in `06ed917`. Do not reconnect or repeat
   a message on a failed check.
