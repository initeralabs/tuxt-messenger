#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Compile only the two lookup paths. Neither CLI receives a device identifier.
set -euo pipefail
umask 077
ulimit -c 0
cd "$(dirname "$0")/.."
case "${1-}" in
  --self-test|--live) ;;
  *) echo 'Usage: tools/sdp-compare.bash --self-test | --live'; exit 64 ;;
esac
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/src"
cp Cargo.lock "$work/"
sed -e 's/name = "tuxt-probe"/name = "tuxt-sdp-compare"/' \
    -e 's/license.workspace = true/license = "MPL-2.0"/' \
    -e 's/"bluetoothd", "rfcomm"/"bluetoothd", "rfcomm", "l2cap"/' \
    tools/probe/Cargo.toml > "$work/Cargo.toml"
provider=crates/providers/bluetooth/src
cp "$provider/sdp.rs" "$work/src/"
cp tools/sdp-compare.rs "$work/src/main.rs"
# Reuse the exact functions without modifying either package or linking
# bluesdp into the provider. Missing functions fail the offline build.
sed -n '/^async fn channel(/,/^}/p' tools/probe/src/main.rs > "$work/src/m0.rs"
sed -n '/^async fn discover(/,/^}/p' "$provider/transport.rs" > "$work/src/current.rs"
if ! cargo build --offline --quiet --manifest-path "$work/Cargo.toml" \
    --target-dir "$PWD/target" 2>"$work/build.log"; then
    echo 'Comparison build failed'
    exit 1
fi
exec 2>/dev/null
timeout 60s target/debug/tuxt-sdp-compare "$1"
