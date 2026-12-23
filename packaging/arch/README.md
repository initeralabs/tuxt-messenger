# Build and install Tuxt on Arch Linux

Run these Bash commands from the repository root of a trusted checkout.
The local preview includes any uncommitted source changes. If you already
built the packages, skip to [Installation](#installation).

## Build

Install base-devel, Python 3.11+, Rust and Cargo, OpenSSL, D-Bus, BlueZ,
GTK 4.14+ and systemd. Run the build as your regular user.

```bash
cargo fetch --locked
(cd packaging/arch && makepkg)
```

To replace existing archives for the same version, use `makepkg --force`.

## Installation

The `tuxt-messenger` metapackage requires matching versions of the daemon,
CLI, GUI and terminal client. Use the package recipe to select all five
archives for the current build. Review them before installing them together.

```bash
mapfile -t packages < <(cd packaging/arch && makepkg --packagelist)
pacman -Qip "${packages[@]}"
pacman -Qlp "${packages[@]}"
```

In the same Bash session, run

```bash
sudo pacman -U "${packages[@]}"
```

Open **Tuxt Messenger** from your app launcher. See the
[Arch guide](../../docs/development/arch.md) for first-run setup,
individual client installation and upgrades.
