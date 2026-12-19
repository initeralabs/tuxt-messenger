#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Synthetic GUI only. No daemon or phone operations.
set -euo pipefail
[[ -z ${CI:-} ]] || exit 2
ulimit -c 0
umask 077
cd "$(dirname "$0")/.."
[[ -x target/debug/tuxt-gui ]] || exit 2
if (( $# == 0 )); then exec target/debug/tuxt-gui --demo; fi
[[ $# == 1 && ( $1 == --palette || $1 == --rehearse ) ]] || exit 2
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
theme=$root/.local/state/omarchy/current/theme
mkdir -p "$theme"
palette() {
    printf "background='#%s'\nforeground='#%s'\naccent='#%s'\n" "$@" > "$theme/next"
    mv "$theme/next" "$theme/colors.toml"
}
palette fffaf1 181820 683193
if [[ $1 == --rehearse ]]; then
    palette 171829 fefefe 77ddee
    grep -q 171829 "$theme/colors.toml"
    echo palette_fixture=pass
    exit
fi
HOME=$root TUXT_THEME=auto TUXT_FONT='Sans 16' GSETTINGS_BACKEND=memory \
    dbus-run-session -- target/debug/tuxt-gui --demo >/dev/null 2>/dev/null &
app=$!
for ((i=1; ; i++)); do
    sleep 1
    kill -0 "$app" 2>/dev/null || break
    case $((i%24)) in
        12) palette 171829 fefefe 77ddee ;;
        0) palette fffaf1 181820 683193 ;;
    esac
done
wait "$app"
echo palette_window=closed
