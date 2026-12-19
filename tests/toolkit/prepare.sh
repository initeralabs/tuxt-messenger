#!/bin/sh
# SPDX-License-Identifier: MPL-2.0
set -eu
case "${1:-}" in
 gtk4) version=0.11.5; features='"v4_14"' ;;
 iced) version=0.13.1; features= ;;
 *) echo 'Choose gtk4 or iced' >&2; exit 1 ;;
esac
src=$(dirname "$0")
dir=$(mktemp -d)
mkdir "$dir/src"
cp "$src/sdk.rs" "$src/model.rs" "$src/palette.rs" "$dir/src/"
cp "$src/$1.rs" "$dir/src/main.rs"
cat > "$dir/Cargo.toml" <<MANIFEST
[workspace]
[package]
name = "preview-$1"
version = "0.0.0"
edition = "2021"
publish = false
license = "MPL-2.0"

[dependencies]
toml_edit = { version = "0.25", default-features = false, features = ["parse"] }
$1 = { version = "=$version", features = [$features] }
MANIFEST
echo "$dir/Cargo.toml"
