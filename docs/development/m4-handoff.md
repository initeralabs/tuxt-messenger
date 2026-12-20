# M4 hardware continuation

The Classic preview remains in validation. See the [checkpoint record](m4.md)
for the current scope and release gates.

Read AGENTS.md, [M4](m4.md), [notifications](desktop.md) and the
[hardware record](../research/hardware.md). No operator permission carries over. Obtain fresh explicit authorization
for every live session, real send, reply, retry or queue entry. Never retry
an uncertain submission. Review the original receipt read-only. Keep all
private input and output off chat and command lines.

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
  packages. The ordinary login service with a live phone remains untested.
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
  remain open. Installed theme changes require
  consent. [Installed notification routing](../research/hardware.md#m4-installed-notification-routing)
  passed on a private activation bus with synthetic threads. Notification
  history and lock transitions with the installed client remain open.
  Keep clean-account packaging and release
  evidence separate from these development builds.
