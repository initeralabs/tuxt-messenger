#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# M3 step 2. Passive snapshot only. No discovery, pairing or daemon startup.
# Exit 0 for prerequisites present, 1 for attention, 2 for incomplete checks.
set +x
set -euo pipefail
exec 2>/dev/null
ulimit -c 0
export LC_ALL=C
if (( UID == 0 || UID != EUID || $# != 0 )); then
    echo 'readiness=invalid_invocation'
    exit 2
fi
cd /home/exobo/Work/tuxt-messenger || { echo 'repository=unavailable'; exit 2; }
result=0
attention() { if (( result == 0 )); then result=1; fi; }

for binary in tuxt tuxtd; do
    if [[ -x target/debug/$binary && -f target/debug/$binary ]]; then
        echo "$binary=present"
    else
        echo "$binary=missing"
        attention
    fi
done
runtime=${XDG_RUNTIME_DIR:-}
if [[ $runtime == /* && ! -L $runtime && -d $runtime && -O $runtime ]] &&
   [[ $(stat -c %a -- "$runtime") == 700 ]]; then
    echo 'runtime=private'
else
    echo 'runtime=check_required'
    attention
fi

# Ask the bus itself about ownership. Never contact or activate Secret Service.
owner() {
    local answer
    if ! answer=$(timeout 6s busctl "$1" --auto-start=no --allow-interactive-authorization=no \
        --timeout=5 call org.freedesktop.DBus /org/freedesktop/DBus \
        org.freedesktop.DBus NameHasOwner s "$2"); then
        answer=''
    fi
    case "$answer" in
        'b true') echo "$3=present" ;;
        'b false') echo "$3=absent"; if [[ $3 != notifications ]]; then attention; fi ;;
        *) echo "$3=unknown"; result=2 ;;
    esac
}
owner --user org.freedesktop.secrets secret_service
owner --user org.freedesktop.Notifications notifications
owner --system org.bluez bluez

# Reuse the M2 cache parser. Only translate known aggregate labels.
if ! cache=$(timeout 15s bash tools/m2-bluetooth-check.bash); then
    if [[ $cache == *'Bluetooth adapter: NOT DETECTED'* ]]; then
        echo 'adapter=absent'
        attention
    else
        echo 'bluetooth_cache=unknown'
        result=2
    fi
else
    powered=unknown paired=unknown candidates=unknown blocked=unknown connected=unknown
    while IFS= read -r field; do
        case "$field" in
            'Default adapter powered: YES') powered=yes ;;
            'Default adapter powered: NO') powered=no ;;
            'Paired devices: PRESENT') paired=yes ;;
            'Paired devices: NONE') paired=no ;;
            'Cached MAP server: NOT DETECTED') candidates=none ;;
            'Cached MAP server: ONE CANDIDATE') candidates=one ;;
            'Cached MAP server: MULTIPLE CANDIDATES') candidates=multiple ;;
            'Candidate blocked: YES') blocked=yes ;;
            'Candidate blocked: NO') blocked=no ;;
            'Candidate connected: YES') connected=yes ;;
            'Candidate connected: NO') connected=no ;;
        esac
    done <<< "$cache"
    printf 'default_adapter_powered=%s\npaired_devices_present=%s\ncached_map_candidates=%s\n' \
        "$powered" "$paired" "$candidates"
    if [[ $powered == unknown || $paired == unknown || $candidates == unknown ]]; then result=2; fi
    if [[ $powered != yes || $paired != yes || $candidates != one ]]; then attention; fi
    if [[ $candidates == one ]]; then
        printf 'candidate_blocked=%s\ncandidate_connected=%s\n' "$blocked" "$connected"
        if [[ $blocked == unknown || $connected == unknown ]]; then result=2; fi
        if [[ $blocked != no ]]; then attention; fi
    fi
fi
exit "$result"
