# M4 hardware continuation

The Classic preview remains in validation. See the [checkpoint record](m4.md)
for the current scope and release gates.

Read AGENTS.md, [M4](m4.md), [notifications](desktop.md) and the
[hardware record](../research/hardware.md). No operator permission carries over. Obtain fresh explicit authorization
for every live session, real send, reply, retry or queue entry. Never retry
an uncertain submission. Review the original receipt read-only. Keep all
private input and output off chat and command lines.

## Resume from the local candidate

M4 remains open. See [candidate evidence](m4.md#classic-candidate-verification)
for the exact revision and reproduction. The implementation is `a45ce6f`,
the tested build is `e170e9aa46ab77dcdc94b242ec76e544eddb3a17` and
`e846c31` adds the separate GUI-only account check. The local archives
are under `target/e170e9a/`. Rebuild if absent. Do not publish or push
without authorization. Hosted Rust and license checks need the exact
candidate on the remote. Revalidate if shipping another revision.

1. **Required first launch.** The [isolated attempt](../research/hardware.md#m4-isolated-launch-with-an-existing-bond)
   showed profile readiness on an existing bond. The authorization was used.
   Require a different, genuinely unpaired fixture and fresh permission.
   Preserve all existing bonds. Follow [independent acceptance](m4.md#remaining-independent-acceptance)
   on a genuinely unpaired phone. Record launch to composer separately
   from profiles and any separately authorized first text. Check comparison,
   private speech, keyboard traversal, refusal, timeout, cancellation,
   agent cleanup and default agent continuity independently. Stop on loss
   or denial. Reuse only a verified bond with new authorization.
2. **Installed integration passed.** The [first check](../research/hardware.md#m4-ordinary-installed-reception)
   verified migration and receipt. After the [generic history fix](../research/hardware.md#m4-generic-notification-retention),
   the [live installed retest](../research/hardware.md#m4-live-installed-notification-activation)
   passed delivery to the intended conversation, private history and
   offline reopening on `0e84050`. Keep the installed service paused,
   preserve the backup and keyring, and do not repeat the message.
   See the [installed procedure](desktop.md#installed-operator-procedure).
   The subsequent [desktop wakeup change](desktop.md#opening-a-conversation-promptly)
   is installed. The [live timing check](../research/hardware.md#m4-live-notification-launch-speed)
   on `0c550dd` opened the correct thread with no noticeable delay.
   Only the synthetic fixture measured milliseconds.
3. **Recommended follow-ups.** After authorization, check wake with selection
   and draft intact, automatic sync without duplicates, then manual pause
   across wake with zero dispatch. Check launcher, automatic keyring access
   and offline history at the visible Omarchy password greeter. For passwordless
   startup verify hidden history and explicit unlock guidance until unlocked.
   These remain separate from the earlier headless password login results.
4. **Deferred.** Two real phones remain unverified. Current coverage uses
   one physical phone and a synthetic alternative. Quick switching and
   nicknames stay outside M4. Keep M5 closed until acceptance is recorded.

## Earlier evidence

- Existing-bond background arrival, offline search and an immediate GUI
  iMessage passed. The recipient reported one copy. The disposable
  submission session finished paused with an empty outbox. Do not repeat.
- One isolated synthetic queue entry was cancelled with Bluetooth blocked.
  Separately the phone accepted one real queued message after GUI exit
  and explicit resume. The recipient confirmed one matching iMessage.
  The runner verified a paused empty outbox.
- The private synthetic desktop passed keyboard traversal, IME, multiline
  drafts, larger type, responsive navigation and viewport retention through
  temporary palette swaps. The real desktop alert activated an isolated
  stub. The compositor lock check withheld preview content.
- Enter in New conversation now uses the Open conversation action. Reopening
  a draft waits for its saved version before editing. The headless GTK test
  covers both changes. Normal workspace tests exclude operator checks.
- The phone-only contact check first produced an access error, then
  populated the cache without matching the expected names. After adding
  international formatting cleanup and opt-in email, one authorized
  refresh passed display and search on both threads. All phone sessions
  ended paused and were cleaned up. No repeat is authorized.
- Automatic link and profile recovery, scheduled polling, crash recovery
  and a clean paused restart passed on the existing bond. See the
  [daemon evidence](../research/hardware.md#m4-daemon-restarts).
  The runner used disposable daemons with dispatch disabled.
- [Phone reboot](../research/hardware.md#m4-phone-reboot), adapter power
  cycling and an operator-assisted BlueZ restart passed with automatic
  profile recovery. The final passive check showed resolved services.
  Host suspend was deferred by the operator. Obtain fresh authorization
  before following step 27 of the [daemon guide](m3-daemon-validation.md).
- [Selection and key loss](../research/hardware.md#m4-device-selection-and-keyring-loss)
  passed with one real phone, a synthetic offline selection and a separate
  disposable keyring test. Switching between two physical phones remains untested.
- [Installed GUI restart](../research/hardware.md#m4-installed-gui-during-service-restart)
  initially required Refresh. The updated GUI automatically recovered
  in a headless systemd check and the [installed retest](../research/hardware.md#installed-automatic-recovery-retest).
  The operator saved a second edit without Refresh and removed all three
  packages. The later ordinary service run is recorded above.
- [Message sharing](../research/hardware.md#m4-message-sharing) was restored.
  A fresh attempt with sharing off reported a handshake denial and a
  fresh scan after restoration passed. A timed follow-up during an active
  session observed callback loss, transport closure and a gap without an
  explicit denial. Sharing is back on and the fresh recovery scan passed.
- [PR #6 software validation](m4.md#checkpoint-evidence-and-remaining-gates)
  passed at `491aba1741ea102fb97c7aa7b56b783b3191d217` with 266 workspace
  tests and 22 synthetic readiness checks. A late listing refusal now
  leaves the route paused across restart. The regression used synthetic
  IPC. Recheck hosted workflows on the exact release candidate.
- [Integrated first pairing](m4.md#physical-results-on-the-spare-iphone)
  produced one matching comparison and a bond. The separate existing-bond
  retest passed MAP, MNS, empty inbox synchronization and normal shutdown.
  Preserve the spare’s bond. First-run composer timing, spoken confirmation
  and other [independent checks](m4.md#remaining-independent-acceptance)
  remain open.
- [Orca](../research/hardware.md#m4-orca-and-keyboard-check) and
  [installed theme switching](../research/hardware.md#m4-installed-omarchy-themes)
  passed with synthetic data. [Installed notification routing](../research/hardware.md#m4-installed-notification-routing)
  passed on a private activation bus with synthetic threads. [Installed notification history
  and lock privacy](../research/hardware.md#m4-installed-notification-privacy)
  passed on Omarchy with synthetic alerts. The subsequent live activation result is above.
- [Clean-account Arch validation](m4.md#isolated-arch-account) passed for
  clean install, M3 upgrade, reinstall and removal with a disposable user
  and synthetic history. The systemd hook skipped live manager reload.
  Repeat on the final release candidate. See the separate PAM login results below.

## Login validation results

The [installed PAM login check](m4.md#ordinary-user-service-on-a-disposable-login)
passed with a synthetic draft on a locked disposable account. Automatic
startup and explicit restart preserved the paused route and empty outbox.
The first keyring helper delayed logout. After a failed keyring readiness
check, the runner switched to one foreground helper. The next cold login
reopened the original draft and disabling startup kept the service inactive
on the following login.

Cleanup was verified. The test user, group, home, runtime, packages, unit,
launcher and activation files were absent. No Tuxt process remained.
At the time of the login check, formatting, strict Clippy, the three debug builds and 248 locked workspace
tests passed. The GTK interaction test and two operator tests ran separately on isolated desktops.

Two [headless graphical password logins](m4.md#headless-graphical-password-login)
passed using Omarchy's PAM policy and installed packages. The keyring and
history opened automatically and GTK displayed the saved synthetic draft.
The preparation probe now waits for the keyring's bus name before its
first collection query. The temporary user, home and packages were removed.
The visible greeter and passwordless sign-in remain separate checks.
