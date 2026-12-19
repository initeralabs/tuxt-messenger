#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# M3 step 1. Snapshot only. Never start a daemon or authorize a connection.
set +x
set -eu -o pipefail
exec 2>/dev/null
export LC_ALL=C GIT_OPTIONAL_LOCKS=0

if (( UID == 0 || UID != EUID || $# != 0 )); then
    echo 'preflight=invalid_invocation'
    exit 2
fi
cd /home/exobo/Work/tuxt-messenger || { echo 'repository=unavailable'; exit 2; }
if [[ $(git rev-parse --show-toplevel) != "$PWD" ]] ||
   ! head=$(git rev-parse HEAD) || [[ ! $head =~ ^[0-9a-f]{40}$ ]] ||
   ! changes=$(git status --porcelain=v1 --untracked-files=all); then
    echo 'repository=unknown'
    exit 2
fi
branch=other
if [[ $(git symbolic-ref -q HEAD) == refs/heads/codex/m3 ]]; then
    branch=codex/m3
fi
tree=clean
if [[ -n $changes ]]; then tree=modified; fi
printf 'branch=%s\ncommit=%.12s\nworktree=%s\n' "$branch" "$head" "$tree"

daemon=unknown
if pgrep -u "$UID" -x tuxtd >/dev/null; then
    daemon=running
elif (( $? == 1 )); then
    daemon=stopped
fi
# Only report aggregate disposable directory presence, never names.
validation_storage() {
    if [[ ! -r $1 || ! -x $1 ]]; then
        echo 'validation_storage=unknown'
        return 2
    fi
    local item
    for item in "$1"/tuxt-check-*; do
        if [[ -e $item || -L $item ]]; then
            echo 'validation_storage=present'
            return 1
        fi
    done
    echo 'validation_storage=absent'
}
echo "daemon=$daemon"
validation_storage /dev/shm
load=unknown
startup=unknown
activity=unknown
if unit=$(timeout 5s systemctl --user show tuxtd.service --no-pager \
    --property=LoadState,UnitFileState,ActiveState); then
    while IFS= read -r field; do
        case "$field" in
            LoadState=loaded|LoadState=not-found|LoadState=masked) load=${field#*=} ;;
            UnitFileState=enabled|UnitFileState=enabled-runtime|UnitFileState=disabled|UnitFileState=masked|UnitFileState=static) startup=${field#*=} ;;
            ActiveState=active|ActiveState=inactive|ActiveState=failed|ActiveState=activating|ActiveState=deactivating|ActiveState=reloading) activity=${field#*=} ;;
        esac
    done <<< "$unit"
fi
if [[ $load == not-found ]]; then startup=absent; fi
printf 'unit=%s\nautostart=%s\nactivity=%s\n' "$load" "$startup" "$activity"
if [[ $daemon == unknown || $load == unknown || $startup == unknown || $activity == unknown ]]; then
    exit 2
fi
[[ $branch == codex/m3 && $tree == clean && $daemon == stopped && $activity == inactive && $startup != enabled* ]]
