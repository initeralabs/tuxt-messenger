#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Install only. No service start, keyring access or Bluetooth operations.
set +x
set -euo pipefail
export PATH=/usr/bin:/bin
[[ $# == 1 && -z ${CI:-} && $UID != 0 && $UID == "$EUID" ]] || exit 2
cd "$(dirname "$0")/../target/e170e9a"
files=(tuxt-{daemon,cli,gui}-0.1.0-4-x86_64.pkg.tar.zst)
hashes=(f3ca30fb7e7cc6750cc2f58a62e63b9341a70d244c3af5d7823fa432e63353da
        9ea77c59ff30a2ca6b5d3279efa767552d361e5dbebe12ef70dec24fde7d6aa8
        1c0ee3d1f949f0800905ba94ef5581a343ab844a5c2295f669b61093adc32e0a)
for i in "${!files[@]}"; do
    file=${files[i]}
    [[ -O $file && -f $file && ! -L $file ]] || exit 2
    printf '%s  %s\n' "${hashes[i]}" "$file" | sha256sum --check --quiet -
done
echo candidate_checksums=pass
case $1 in
    --verify) exit 0 ;;
    --install) [[ -t 0 && -t 1 ]] || exit 2 ;;
    *) exit 2 ;;
esac
if pgrep -u "$UID" -x tuxtd >/dev/null; then exit 1; else [[ $? == 1 ]] || exit 2; fi
for package in tuxt-daemon tuxt-cli tuxt-gui; do
    if pacman -Qq "$package" >/dev/null 2>&1; then echo package=already_present; exit 1; fi
done
sudo /usr/bin/pacman -U "${files[@]}"
pacman -Qk tuxt-daemon tuxt-cli tuxt-gui
echo candidate_install=complete
