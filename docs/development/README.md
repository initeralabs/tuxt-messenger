# Development guide

[M5 checkpoints](m5.md) · [Roadmap](../roadmap.md) · [Decisions](../decisions/README.md) · [M3 preview](m3-preview.md) · [M4 checkpoints](m4.md) · [M4 acceptance handoff](m4-handoff.md) · [M4 toolkit](../decisions/toolkit-preview.md) · [Original M3 handoff](m3.md) · [M2 handoff](m2.md) · [M1 handoff](m1.md) · [Hardware tests](../research/hardware.md)

The workspace includes the [daemon](daemon.md), [CLI and SDK](cli.md), [Bluetooth provider](bluetooth.md) and [encrypted storage](storage.md). Building storage requires a C compiler and OpenSSL development headers. The workspace also contains the [M1 validation runner](../../tools/m1-check/README.md), the [M0 probe](../../tools/probe/README.md), the [OBEX codec and session](../../protocols/obex/src/lib.rs), [MAP client](../../protocols/map/src/lib.rs), [MNS receiver](../../protocols/map/src/mns.rs), optional [PBAP](../../protocols/pbap/src/lib.rs) and [ANCS](../../protocols/ancs/src/lib.rs) crates and [synthetic phone tests](../../tests/simulator/tests/phone.rs). Build with `cargo build --locked` and run `cargo test --locked`. The following layout is a target for subsequent milestones.

```text
apps/
  daemon/  cli/  gui/  tui/
crates/
  core/  storage/  ipc/  client/  config/  theme/  notifications/
  providers/bluetooth/
protocols/
  obex/  map/  pbap/  ancs/  formats/
tests/
  fixtures/  simulator/  integration/  hardware/
packaging/
  arch/  systemd/  desktop/
assets/
  icons/  branding/
docs/
```

Create crates when a boundary needs code or independent tests. Proposed building blocks include Tokio, BlueZ bindings, Clap, Ratatui and Crossterm. The desktop client requires GTK 4.14 or newer. Build only the daemon and CLI with `cargo build --locked -p tuxtd -p tuxt-cli` to omit GTK. Select versions, minimum Rust version and distribution dependencies when creating the workspace. Commit the application lockfile.

## Dependency rules

- Protocols depend on general abstractions such as asynchronous streams and byte buffers. Keep them independent of BlueZ, UI, database and network providers.
- Bluetooth adapts OS interfaces and protocol clients to the core provider contract. Keep iOS quirks local to that boundary.
- Core types must represent contacts, group identities and uncertainty without depending on MAP handles.
- Frontends use the SDK. Only the daemon opens messaging storage. The theme library can run without IPC.
- Default builds exclude cloud and bridge dependencies. Keep desktop dependencies out of the CLI-only package.

## Testing and review

Run formatting, Clippy and workspace tests in CI. Test the Bluetooth-only dependency graph separately from graphical builds. Require these checks for protocol changes:

1. Cite the specification section or sanitized observation. Document the expected result and failure behavior.
2. Exercise valid and malformed frames, packet boundaries, Unicode, cancellation and resource limits. Use generated fixtures and property tests.
3. Test a simulated phone with independent MAP and MNS streams, delayed and out-of-order events, missing handles, permission loss and partial synchronization.
4. Exercise database migrations and recovery, concurrent clients, lost responses, duplicate requests, device switches and capability enforcement.
5. Record hardware-specific results separately. CI simulations cannot establish phone or carrier compatibility.

For desktop changes, test keyboard and screen reader operation, focus, layout resizing and live light/dark theme swaps. For packaging, test clean installs, upgrades, user service opt-out and uninstall without deleting user data.

Include the affected milestone and test evidence with each change. Update docs alongside behavior. Use synthetic data and review fixtures for secrets.

## Licensing and contributions

Submit original contributions under the [Mozilla Public License 2.0](../../LICENSE). Copyright stays with the respective rights holders. Tuxt requires no CLA or copyright assignment and requests no special relicensing rights for maintainers or their companies.

- Use `license.workspace = true` in new Tuxt crates and add `// SPDX-License-Identifier: MPL-2.0` to new Rust source files.
- Record the origin and license of third-party code and assets. Preserve required notices and review each dependency independently, including native libraries and optional Apple integrations.
- When distributing binaries, include the license and tell recipients where to obtain the exact MPL-covered source for that build, including local patches. A link to a matching source archive is one way to do this. Include applicable third-party notices as well.

### Checking dependency licenses

GitHub Actions checks the locked Cargo workspace with all features on every push and pull request. To reproduce the check locally, run these commands from the repository root.

```sh
cargo install cargo-deny --version 0.22.3 --locked
cargo deny --workspace --all-features --locked check licenses
```

The [license policy](../../deny.toml) lists approved licenses. For an `OR` expression, one approved option is enough. For `AND`, all terms must be satisfied. If a dependency fails, review its license and distribution requirements before changing the policy. Document the rationale for any exception and scope it to the affected crate.

This check covers Cargo dependencies. Review native libraries, bundled assets and release notices separately.
