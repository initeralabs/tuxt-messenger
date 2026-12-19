# Arch CLI preview

For local testing from an authenticated checkout only. Run `cargo fetch --locked`
in the repository before an offline build. With base-devel, Python 3.11+, Rust and Cargo,
OpenSSL, D-Bus, BlueZ and systemd available, run `makepkg` as a normal user
from `packaging/arch`. Install both resulting packages together with
`pacman -U` as administrator. The CLI requires its matching daemon build.
The recipe uses the working tree, including local changes. Do not publish
these artifacts as a release.

## First use and service lifecycle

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
  directory and original Secret Service key. Install the matching pair,
  reload the user manager and start the daemon. Opening history can upgrade
  its schema. Older releases cannot open newer schemas.
- Before removing both packages disable and stop the unit, then reload the
  user manager after removal. User data, keys and Bluetooth bonds remain.
  Reinstallation can use the same history. Never run setup over it.

The service limits socket families for the daemon process. Other processes
including BlueZ retain their own permissions. Same-user code and the
unlocked desktop remain trusted. Keep diagnostic output private.

## Distribution review

MPL-2.0 source is maintained at https://github.com/initeralabs/tuxt-messenger.
Provide the matching source including any patches with redistributed builds.
The daemon includes SQLCipher Community 4.6.1, SQLite 3.46.1 (public domain)
and the accompanying Zetetic BSD-3-Clause license in
`/usr/share/licenses/tuxt-daemon/SQLCipher.LICENSE` from
`libsqlite3-sys-0.35.0/sqlcipher/LICENSE`. Review this copy on every upgrade.
System OpenSSL supplies libcrypto. Retain Apache-2.0 license and notices from
the installed OpenSSL package when redistributing it. Review Cargo licenses
and assemble the complete third-party attribution bundle before publication.

Each package installs its own `THIRD-PARTY.txt` under
`/usr/share/licenses/<package>/`. Reproduce the notice files and inspect
the per-binary inventory from the checkout after fetching locked sources.

```sh
python3 -I -B tests/attribution.py --test
python3 -I -B tests/attribution.py --output target/notices --strict
```

The second command writes `tuxt.txt`, `tuxtd.txt` and `inventory.json`
before exiting with status 1 for outstanding review items. The preview
build omits `--strict`. The inventory records declared licenses, versions,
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

**Publication remains blocked on the upstream copyright notice for
`bluesdp` 0.1.1.** The [original manifest](https://github.com/gnufood/bluesdp/blob/559a34ca7276d059605978ff60d2ba8c09fed227/Cargo.toml)
declares MIT. Cargo marked the checkout dirty, so we compared Git blob
IDs for the original manifest and all 14 Rust files with the
[recorded tree](https://github.com/gnufood/bluesdp/tree/559a34ca7276d059605978ff60d2ba8c09fed227).
All matched. Neither the published crate nor the upstream tree included
a copyright notice or license file. The public repository had no
alternate branch, tag or issue supplying one at review time.

The daemon preview includes [supplemental MIT terms](../../packaging/arch/attribution/bluesdp-MIT.txt)
using the permission and warranty text from the cached serde LICENSE-MIT,
consistent with the [MIT license](https://opensource.org/license/mit).
The generator pins the archive, original manifest, source tree and
supplement. A new upstream notice requires review. Keep strict mode
failing until the maintainer can verify the missing attribution.
Do not infer a copyright holder from an account or commit author.

The packaging test also checks the installed SQLCipher notice byte for
byte against the locked native source.

## Local verification

Run the isolated debug staging test with `python3 -I -B tests/packaging.py`
after building both binaries. The readiness check times out before setup
when the daemon stalls. Setup itself runs once.

On Arch, build the two archives with makepkg. The recipe disables GCC
link-time optimization to keep the bundled SQLCipher objects linkable by
rust-lld. Supply trusted local archive paths in place of the variables
below. Run the first command for a clean install or the second to exercise
an upgrade from a previous pair that includes the helper, user unit,
device selection, drafts and delayed queue support. Both paths need
GNOME Keyring and the D-Bus command-line tools.

```sh
python3 -I -B tests/arch_lifecycle.py "$daemon" "$cli"
python3 -I -B tests/arch_lifecycle.py "$daemon" "$cli" --previous "$old_daemon" "$old_cli"
```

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
and encrypted history retention. Testing schema migration requires a pair
that writes an older schema. Real login startup needs separate verification.
