# Arch packages for Tuxt Messenger

For local testing from an authenticated checkout only. Run `cargo fetch --locked`
in the repository before an offline build. With base-devel, Python 3.11+, Rust and Cargo,
OpenSSL, D-Bus, BlueZ, GTK 4.14 or newer and systemd available, run `makepkg` as a normal user
from `packaging/arch`. This builds four binary packages and a dependency-only
`tuxt-messenger` metapackage. For local candidate testing, inspect the archives
with `pacman -Qip` and `pacman -Qlp` before installation. Use one `pacman -U`
transaction as administrator with the trusted `tuxt-daemon` archive and any
subset of `tuxt-cli`, `tuxt-gui` and `tuxt-tui`. Include all five local archives
for the metapackage. Each client requires the exact daemon version and release.
The metapackage pins all four packages and must be removed before removing an
individual client. Only the GUI package requires GTK at runtime.
The GUI installs a Tuxt Messenger launcher, an original MPL-2.0 penguin icon
and a D-Bus activation service under the ID `org.tuxt.Messenger`.
The recipe uses the working tree, including local changes. Do not publish
these artifacts as a release.

## Terminal client

Run `tuxt-tui --demo` for synthetic history on a private terminal. Plain
`tuxt-tui` uses the matching running daemon and a previously configured
phone. First-time setup and phone selection require the CLI or Classic.
The reader does not start the service. Terminal recording can capture
private content, even on the alternate screen.

Use arrows and Enter to open a thread, Page Down to load more, Esc to go
back and q to quit the reader. F8 opens a direct draft. Ctrl+S saves edits.
F5 requests immediate submission and F6 requests delayed submission.
Review the full destination and text before F10 confirmation. Queueing may
dispatch immediately. Use F4 to inspect an unresolved receipt and F7 to
request cancellation of a queued item before dispatch. Receipt tracking is
local to this process. Never retry an uncertain submission.

## Classic desktop setup

Install the matching daemon and GUI. Open Tuxt Messenger, start the user service
and set up encrypted history with an unlocked Secret Service on first use.
For an existing history, unlock the original keyring. Starting the ordinary
service can resume previously authorized work. Click the phone status at the
bottom of the conversation list to open **Phone and settings**. From there
you can choose a saved phone or enable startup at login. Review **Outbox**
in the conversation list header before connecting. Pairing needs a running
desktop Bluetooth agent. Check the device
and matching codes privately, allow notifications on the phone and enable
optional contact sharing separately. Do not reuse a lost bond for another
phone. Closing the window leaves the daemon running.

If the daemon stops, leave the GUI open. It hides the conversation and
checks for the local service again after 250 milliseconds, doubling the
delay up to five seconds. When the same phone and selection revision
return, the conversation reopens automatically. The GUI does not start
the service or retry a submission during these checks. Unlock a locked
history explicitly. If a draft shows a save conflict, copy your edits
before reloading it.

Ctrl+F searches, Ctrl+N opens a direct conversation and F8 focuses a draft.
Ctrl+Shift+T toggles individual message times and statuses. You can also use
**Phone and settings → Show message times and statuses**. Messages up to
15 minutes apart on the same day share a time separator. Pending, queued,
failed and uncertain outcomes stay visible in either view.
Set `TUXT_SEARCH_KEY`, `TUXT_NEW_KEY`, `TUXT_COMPOSE_KEY` or `TUXT_DETAILS_KEY` to a GTK
accelerator such as `<Control>g` or `F9`. With `TUXT_VIM=1`, j and k move
between focused conversation buttons and / focuses search. Enter in the
editor never sends. Confirm the destination before authorizing one submission.
Click the ↑ button to review a send. The adjacent options menu contains
draft reload, Queue and receipt checks. Queue can dispatch immediately.
Review an uncertain outcome on the phone and through the receipt control.
Never retry it automatically.

## Classic appearance

Open Tuxt Messenger from the desktop launcher. The optional `TUXT_THEME`
environment variable accepts `auto` (default), `omarchy`, `system`, `light`,
`dark`, `classic` or an absolute path to a custom palette. Classic selects
the charcoal and indigo [reference palette](../product/design.md#classic-dark-reference).
Auto and Omarchy read
`~/.local/state/omarchy/current/theme/colors.toml` and use native GTK
appearance when no valid palette is available at startup. A valid file
uses quoted six-digit hex colors beginning with `#` for `background`,
`foreground` and `accent`. Optional roles include `incoming`, `outgoing`,
`outgoing_text`, `sidebar`, `selection`, `muted` and `focus`. Directory
replacements and edits trigger reloading. Invalid updates retain the
previous valid palette. Set `TUXT_FONT` to a GTK font description such as
`Monospace 12` to override system type, or `TUXT_DENSITY=compact` for
smaller bubble and sidebar padding. No theme hooks or daemon access are required.

## CLI setup and service lifecycle

Use an unprivileged desktop session with Secret Service, such as GNOME
Keyring. The packages install a user unit without activating it globally.
Run `systemctl --user daemon-reload`, then `tuxt-setup` once for a new store.
The helper starts the daemon, runs setup once and enables login startup
after success. Pass `--no-autostart` to disable login startup instead.
If setup succeeds but enablement fails, fix the user unit and enable it
separately. Never reset history or recreate the key to fix a startup error.

- To opt out later, run `systemctl --user disable --now tuxtd.service`.
  To opt back in, run `systemctl --user enable --now tuxtd.service`.
- For foreground use stop the service and run `tuxtd`. In another private
  terminal use `tuxt setup` only for a new store, otherwise `tuxt status`
  and `tuxt unlock`. Direct CLI setup leaves login preferences unchanged.
  Stop the foreground daemon with Ctrl+C before starting the service.
- Use `tuxt pause` before maintenance to prevent connection recovery.
  Review queued actions before resuming. Never retry uncertain submissions.
- Stop the service before upgrading. Preserve the private encrypted data
  directory and original Secret Service key. Install all matching packages,
  reload the user manager and start the daemon. Opening history can upgrade
  its schema. Older releases cannot open newer schemas.
- Before removing the daemon and clients disable and stop the unit, then reload the
  user manager after removal. User data, keys and Bluetooth bonds remain.
  Reinstallation can use the same history. Never run setup over it.

The service limits socket families for the daemon process. Other processes
including BlueZ retain their own permissions. Same-user code and the
unlocked desktop remain trusted. Keep diagnostic output private.

## Distribution review

MPL-2.0 source is maintained at https://github.com/initeralabs/tuxt-messenger.
Distribute a matching source archive alongside every set of binaries, including
the exact Cargo.lock, package recipe and local patches used. Record the source
revision and checksums for both source and binary archives. A branch tip cannot
reproduce a changed working tree. The local build does not publish sources.
The daemon includes SQLCipher Community 4.6.1, SQLite 3.46.1 (public domain)
and the accompanying Zetetic BSD-3-Clause license in
`/usr/share/licenses/tuxt-daemon/SQLCipher.LICENSE` from
`libsqlite3-sys-0.35.0/sqlcipher/LICENSE`. Review this copy on every upgrade.
System OpenSSL supplies libcrypto. Retain Apache-2.0 license and notices from
the installed OpenSSL package when redistributing it. Review Cargo licenses
and assemble the complete third-party attribution bundle before publication.

Each binary package installs its own `THIRD-PARTY.txt` under
`/usr/share/licenses/<package>/`. Reproduce the notice files and inspect
the per-binary inventory from the checkout after fetching locked sources.

```sh
python3 -I -B tests/attribution.py --test
python3 -I -B tests/attribution.py --output target/notices --strict
```

The second command writes `tuxt.txt`, `tuxtd.txt`, `tuxt-gui.txt`, `tuxt-tui.txt` and `inventory.json`
before exiting with status 1 for outstanding review items. The preview
build also enforces `--strict`. The inventory records declared licenses, versions,
source identifiers, file hashes and review items. The generator uses
locked offline Cargo metadata and normal dependency edges for each
x86_64 Linux binary, including procedural macros. It copies cached license,
copyright and notice files verbatim, including nested notices for optional
components. Review native dependencies, generated code and actual linked
components separately. The file checks cannot establish legal completeness.

The daemon bundle selects Apache-2.0 for three reviewed archives that
expressly offer `Apache-2.0 OR MIT`. The generator checks the registry,
locked archive checksum, original manifest hash and license expression.
Changes to those inputs require fresh review.

- `custom_debug` and `custom_debug_derive` 0.6.2 both declare that choice
  in their original manifests at [the recorded source revision](https://github.com/panicbit/custom_debug/tree/5e3d98809be2b621160122720828b69ac9d335c2).
  Neither archive supplies a license or notice file. Tuxt includes
  [the SPDX Apache-2.0 text](../../packaging/arch/attribution/Apache-2.0.txt)
  copied verbatim from `/usr/share/licenses/spdx/Apache-2.0.txt` in Arch
  `licenses 20240728-1`. The bundle identifies this separately supplied copy.
- `macaddr` 1.0.1 offers Apache-2.0 in its manifest and
  [README](https://github.com/svartalf/rust-macaddr/tree/4d23e48e8e16404b79c2a112acd72c462f92ba1e).
  The bundle uses its complete `LICENSE-APACHE`, including its copyright
  statement, and preserves the identical file named `LICENSE-MIT`.
  Both files must match the reviewed hash.

The production provider uses [Tuxt SDP](bluetooth.md#service-discovery).
The M0 and M1 research tools still use `bluesdp` and are excluded from
all five packages. Neither the workspace lockfile nor the research tools
should be used to infer the production attribution graph. The upstream
copyright notice for that research dependency remains unresolved.
CI checks the daemon dependency tree and tests all four inventories.

The packaging test also checks the installed SQLCipher notice byte for
byte against the locked native source.

## Local verification

Run the isolated debug staging test with `python3 -I -B tests/packaging.py`
after building all four debug binaries. Install `desktop-file-utils` for launcher validation. The readiness check times out before setup
when the daemon stalls. Setup itself runs once. Staging checks every client
subset and the metapackage with debug stand-ins. It does not exercise pacman.

For the offline Arch installation matrix, run
`python3 -I -B tests/m5_arch.py "$daemon" "$cli" "$gui" "$tui" "$meta"`
with five trusted matching archive paths as an ordinary user. The harness
requires an Arch host, repo-add, user namespaces and the headless desktop
test dependencies. It exercises all seven client combinations and the
metapackage separately. The namespace inherits host libraries, so also
inspect the package metadata and linked dependencies for isolation.

On Arch, build the five archives with makepkg. The recipe disables GCC
link-time optimization to keep the bundled SQLCipher objects linkable by
rust-lld. Supply trusted local archive paths in place of the variables
below. Run the first command for a clean install or the second to exercise
an upgrade from a previous pair that includes the helper, user unit,
device selection, drafts and delayed queue support. Both paths need
GNOME Keyring and the D-Bus command-line tools.

```sh
python3 -I -B tests/arch_lifecycle.py "$daemon" "$cli" --gui "$gui"
python3 -I -B tests/arch_lifecycle.py "$daemon" "$cli" --previous "$old_daemon" "$old_cli"
```

The optional `--gui` archive requires Sway with a headless backend.
The test installs and reinstalls the matching GUI alongside the CLI,
checks desktop files and notices against the checkout, removes the CLI,
maps the GUI in an isolated desktop, removes it and restores the CLI.
Omit the option for a daemon and CLI test without GTK at runtime.

Run the lifecycle test from the matching source checkout with the locked
Linux dependency cache available offline. The test compares the installed
current unit, helper, documentation, licenses and regenerated notices
with the reviewed source and checks removal of those files.

Each pair must contain exactly one daemon and one CLI with identical full
versions according to package metadata. Arch `vercmp` must rank the previous
version strictly below the current one. The test runs unprivileged under
fakeroot against a disposable pacman root. It skips dependency checks and
package scripts and accepts unsigned local files there.

The test checks both installed versions and offline user unit enablement.
With `--previous`, the older daemon creates an encrypted store in the
disposable home. Its CLI saves and selects one synthetic phone, verifies
pause and records a draft and a queued item. The daemon stops before the
package transaction. The new daemon opens the same database using the
original disposable keyring. The new CLI checks selection, pause, draft,
queue contents and receipt without resubmitting anything.

Both paths use `systemd-analyze verify` on a copy of the current user unit
with its executable path redirected to the disposable installation. This
check runs offline with generators disabled. Both paths then run the
full current desktop test in a separate home.
The system bus is unavailable throughout the desktop tests. A same-version
reinstall must preserve enablement and all closed databases byte for byte.
The test disables the unit offline, removes both packages and compares
the databases again before deleting the disposable root. Ownership warnings
and an absent default target are expected in the empty root.

A release bump built from the same checkout exercises package replacement
and encrypted history retention. Real login startup needs separate verification.

## Cross-schema rehearsal

M2 predates the split packages. To build a local test fixture, export
`f4be9e638ee40aa143d154f43d18c0062b20de1b` with `git archive` into
a new private directory. Overlay only `packaging/`, `tests/attribution.py`
and `docs/development/arch.md` from `d51a5d4` using a second archive.
That revision uses non-strict notice generation. The current strict
recipe would reject the historical bluesdp dependency.
Set `pkgrel=1` in that temporary PKGBUILD and run offline makepkg there.
Keep its build directory separate from the current pair. Use these
test archives exclusively in the disposable root. Never distribute them.

```sh
python3 -I -B tests/arch_lifecycle.py "$daemon" "$cli" --previous-m2 "$m2_daemon" "$m2_cli"
```

The historical binaries create a fresh encrypted schema 2 store without
a phone. The test stops the daemon, upgrades both packages and checks
that installation left the closed database byte-identical. The new daemon
must open it using the same private Secret Service without another setup.
Schema 4 must allow a synthetic selection and draft, retain both across
restart and keep the outbox empty and the route paused. No pairing,
phone access or host login is involved. M2 requires a live connection
before binding a route, so populated migrations are covered separately
in the [storage tests](storage.md).

For the M4 same-schema upgrade check use the M3 merge `2bbcc84` at
`0.1.0-3` as the previous pair and all three `0.1.0-4` archives as the
current preview. The following earlier procedure describes M3 evidence.

For a same-schema upgrade across different builds, use an unmodified
`d51a5d4` export for the previous pair at `0.1.0-2`. Run the
`--previous` procedure above with the new `0.1.0-3` pair. This checks
draft and queued receipt retention across the switch to independent
SDP discovery and strict notice generation. The previous artifacts
remain local test fixtures. Only the current pair must pass the new
strict notice policy.
