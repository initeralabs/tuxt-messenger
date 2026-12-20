#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Install only. No service start, keyring access or Bluetooth operations.
set +x
set -euo pipefail
export PATH=/usr/bin:/bin
[[ $# == 1 && -z ${CI:-} && $UID != 0 && $UID == "$EUID" ]] || exit 2
cd "$(dirname "$0")/../target"
case $1 in
    --verify-performance|--check-installed-performance|--performance)
        cd 0c550dd
        hashes=(2066739cc14b8a5c1d68172de29bf887d78eb3584e4e749ce7e861870d3a9d00
                ea2534bea8228de3efd810eea08271da4ece406cad979bc37d8ba2330f6acebd
                04023a17c3fa74e159e94e4f3afd5b5d84e1ad6ebebbbab8f6dc6bba4b04c367)
        ;;
    --verify-update|--check-installed-update|--update)
        cd 0e84050
        hashes=(ad6c9be374f0a0a80c1efe63bfcdf1b94dcf6bfb3c6f33284385997b4f5fea3b
                54f5b3532979a4250242507bed826da6c2c3d0c6d11abf883879f6546fba8bfa
                042ecced6c29d9239ab8d92c3d1595919d025b59d149df832e42b03335a50aeb)
        ;;
    --verify|--install)
        cd e170e9a
        hashes=(f3ca30fb7e7cc6750cc2f58a62e63b9341a70d244c3af5d7823fa432e63353da
                9ea77c59ff30a2ca6b5d3279efa767552d361e5dbebe12ef70dec24fde7d6aa8
                1c0ee3d1f949f0800905ba94ef5581a343ab844a5c2295f669b61093adc32e0a)
        ;;
    *) exit 2 ;;
esac
files=(tuxt-{daemon,cli,gui}-0.1.0-4-x86_64.pkg.tar.zst)
for i in "${!files[@]}"; do
    file=${files[i]}
    [[ -O $file && -f $file && ! -L $file ]] || exit 2
    printf '%s  %s\n' "${hashes[i]}" "$file" | sha256sum --check --quiet -
done
echo candidate_checksums=pass
verify_installed() {
    local i expected actual count=${1:-3}
    local bins=(tuxtd tuxt tuxt-gui)
    for ((i=0; i<count; i++)); do
        expected=$(bsdtar -xOf "${files[i]}" "usr/bin/${bins[i]}" | sha256sum)
        actual=$(sha256sum <"/usr/bin/${bins[i]}")
        if [[ $expected != "$actual" ]]; then
            echo installed_binaries=mismatch
            return 1
        fi
    done
    echo verified_binary_count="$count"
}
case $1 in
    --check-installed-performance|--check-installed-update) verify_installed; exit 0 ;;
    --verify-performance) verify_installed 2; exit 0 ;;
    --verify|--verify-update) exit 0 ;;
    --install|--update|--performance) [[ -t 0 && -t 1 ]] || exit 2 ;;
    *) exit 2 ;;
esac
processes='tuxtd|tuxt-gui'
install_files=("${files[@]}")
if [[ $1 == --performance ]]; then
    # Only Classic changed. Require the matching daemon and CLI in place.
    verify_installed 2
    processes=tuxt-gui
    install_files=("${files[2]}")
fi
if pgrep -u "$UID" -x "$processes" >/dev/null; then
    echo tuxt=still_running
    exit 1
else
    [[ $? == 1 ]] || exit 2
fi
for package in tuxt-daemon tuxt-cli tuxt-gui; do
    if [[ $1 == --update || $1 == --performance ]]; then
        [[ $(pacman -Q "$package") == "$package 0.1.0-4" ]] || exit 1
    elif pacman -Qq "$package" >/dev/null 2>&1; then
        echo package=already_present
        exit 1
    fi
done
sudo /usr/bin/pacman -U "${install_files[@]}"
pacman -Qk tuxt-daemon tuxt-cli tuxt-gui
verify_installed
echo candidate_install=complete
