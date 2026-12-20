#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Local Omarchy desktop only. Start the synthetic demo separately.
set -euo pipefail
umask 077
[[ $# == 1 ]] || exit 2
state=$HOME/.local/state/omarchy
stock=/usr/share/omarchy/themes
case $1 in
    --rehearse)
        state=$(mktemp -d)
        trap 'rm -rf -- "$state"' EXIT
        stock=$state/stock
        mkdir -p "$stock"/{tokyo-night,lupine}/backgrounds "$state/current" "$state/theme-backgrounds"
        echo fixture > "$stock/tokyo-night/backgrounds/image"
        echo remembered > "$state/theme-backgrounds/tokyo-night"
        if [[ ${TUXT_FIXTURE_EDIT:-} == lupine ]]; then
            echo remembered > "$state/theme-backgrounds/lupine"
        fi
        for t in tokyo-night lupine; do echo "$t" > "$stock/$t/colors.toml"; done
        omarchy() {
            echo "$3" > "$c/theme.name"
            readlink -f "$c/background" > "$state/theme-backgrounds/$(cat "$c/previous")"
            echo "$3" > "$c/previous"
            ln -sfn "$stock/$3" "$c/theme"
            if [[ ${TUXT_FIXTURE_FAIL_AFTER_SWAP:-} == 1 ]]; then return 7; fi
        }
        echo tokyo-night > "$state/current/previous"
        echo tokyo-night > "$state/current/theme.name"
        ln -s "$stock/tokyo-night" "$state/current/theme"
        ln -s "$state/current/theme/backgrounds/image" "$state/current/background"
        ;;
    --live)
        [[ -z ${CI:-} && $UID != 0 && -t 0 ]] || exit 2
        grep -q OMARCHY_THEME_SKIP_BACKGROUND /usr/bin/omarchy-theme-set || exit 2
        [[ ! -e $HOME/.config/omarchy/themes/tokyo-night && ! -e $HOME/.config/omarchy/themes/lupine ]] || exit 2
        ;;
    *) exit 2 ;;
esac
c=$state/current
bg=$c/background
original=$(readlink "$bg")
image=$stock/tokyo-night/backgrounds/${original##*/}
[[ $(<"$c/theme.name") == tokyo-night && -f $stock/lupine/colors.toml ]]
cmp -s "$bg" "$image"
cmp -s "$c/theme/colors.toml" "$stock/tokyo-night/colors.toml"
# The installed wallpaper can be inside the directory Omarchy replaces.
# Pin the identical packaged image and preserve each theme's remembered choice.
[[ ! -L $state/theme-backgrounds ]]
for t in tokyo-night lupine; do
    file=$state/theme-backgrounds/$t
    [[ ! -L $file && ( ! -e $file || -f $file ) ]]
done
save=$(mktemp -d "$state/.tuxt-theme.XXXXXXXX")
readlink -f "$image" > "$save/expected"
for t in tokyo-night lupine; do
    file=$state/theme-backgrounds/$t
    if [[ -f $file ]]; then cp -p "$file" "$save/$t"; fi
done
link_image() {
    ln -s "$1" "$save/link"
    mv -Tf "$save/link" "$bg"
}
apply_theme() {
    OMARCHY_THEME_SKIP_BACKGROUND=1 OMARCHY_THEME_WAIT=1 OMARCHY_THEME_SYNC_FROM=local \
        omarchy theme set "$1" </dev/null > "$save/log" 2>&1 || return $?
    if grep -q 'Theme retint failed' "$save/log"; then echo retint=warning; fi
    [[ $(<"$c/theme.name") == "$1" ]] && cmp -s "$c/theme/colors.toml" "$stock/$1/colors.toml" && cmp -s "$bg" "$image"
}
matches_choice() {
    [[ ! -L $1 ]] || return 1
    if [[ -f $2 ]]; then
        [[ -f $1 ]] && cmp -s "$1" "$2"
    else
        [[ ! -e $1 ]]
    fi
}
restore() {
    local status=$? restore_error=0 conflict=0 choice lupine_choice=$save/lupine
    trap - EXIT
    # Leave a concurrent user selection alone.
    [[ $(readlink "$bg") == "$image" ]] || exit 3
    # The theme may already have been restored before a later retint failed.
    # Recheck ownership and image contents independently of the command status.
    [[ ! -L $state/theme-backgrounds ]] || exit 3
    if [[ $(<"$c/theme.name") == lupine ]]; then
        # Omarchy records the outgoing wallpaper even with SKIP_BACKGROUND.
        # Preserve edits made during the wait before this second write.
        file=$state/theme-backgrounds/lupine
        [[ ! -L $file && ( ! -e $file || -f $file ) ]] || exit 3
        if ! matches_choice "$file" "$save/lupine"; then
            conflict=1
            lupine_choice=$save/edited
            if [[ -f $file ]]; then cp -p "$file" "$save/edited"; fi
        fi
        apply_theme tokyo-night || restore_error=$?
    fi
    [[ $(<"$c/theme.name") == tokyo-night && $(readlink "$bg") == "$image" ]] || exit 3
    ln -s "$original" "$c/.tuxt-check-$$"
    if ! cmp -s "$c/.tuxt-check-$$" "$image"; then unlink "$c/.tuxt-check-$$"; exit 3; fi
    mv -Tf "$c/.tuxt-check-$$" "$bg"
    [[ ! -L $state/theme-backgrounds ]] || exit 3
    for t in tokyo-night lupine; do
        file=$state/theme-backgrounds/$t
        choice=$save/$t
        if [[ $t == lupine ]]; then choice=$lupine_choice; fi
        if matches_choice "$file" "$choice"; then continue; fi
        if ! matches_choice "$file" "$save/expected"; then
            conflict=1
            continue
        fi
        if [[ -f $choice ]]; then mv -Tf "$choice" "$file"
        else unlink "$file"; fi
    done
    if ((conflict)); then
        echo preferences=changed backup=retained >&2
        exit 3
    fi
    rm -rf -- "$save"
    if [[ $1 == --rehearse ]]; then
        [[ $(readlink "$bg") == "$original" && $(<"$state/theme-backgrounds/tokyo-night") == remembered ]]
        [[ ! -e $state/theme-backgrounds/lupine && ! -e $save ]]
        rm -rf -- "$state"
    fi
    echo theme=tokyo-night wallpaper=restored
    if ((status != 0)); then exit "$status"; fi
    exit "$restore_error"
}
trap 'restore "$1"' EXIT
trap 'exit 1' INT TERM HUP
link_image "$image"
apply_theme lupine
echo theme=lupine wallpaper=verified
if [[ $1 == --live ]]; then
    echo 'Press Enter to restore Tokyo Night. Automatic restoration in five minutes.'
    read -r -t 300 || true
elif [[ ${TUXT_FIXTURE_EDIT:-} == tokyo-night || ${TUXT_FIXTURE_EDIT:-} == lupine ]]; then
    echo edited > "$state/theme-backgrounds/$TUXT_FIXTURE_EDIT"
fi
