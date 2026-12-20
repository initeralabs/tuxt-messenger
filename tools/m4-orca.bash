#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Private screen reader with a disposable desktop bus. No host AT-SPI or daemon.
set -euo pipefail
umask 077
ulimit -c 0
[[ -z ${CI:-} && $# == 1 && ( $1 == --rehearse || $1 == --listen || $1 == --statuses ) ]] || exit 2
cd "$(dirname "$0")/.."
[[ -x target/debug/tuxt-gui ]] || exit 2
mounts=(--ro-bind /usr /usr --ro-bind /etc /etc)
if [[ -n ${TUXT_ORCA_ROOT:-} ]]; then
    # Optional verified Arch packages extracted under an unprivileged staging root.
    mounts=(--overlay-src /usr --overlay-src "$TUXT_ORCA_ROOT/usr" --ro-overlay /usr
            --overlay-src /etc --overlay-src "$TUXT_ORCA_ROOT/etc" --ro-overlay /etc)
fi
if [[ $1 != --listen ]]; then
    binary=$(cargo test --locked -p tuxt-gui --no-run --message-format=json | python3 -I -c '
import json,sys
for line in sys.stdin:
    artifact=json.loads(line)
    if artifact.get("executable") and artifact["target"]["name"]=="tuxt-gui":
        print(artifact["executable"])')
    [[ -x $binary ]] || exit 2
    mounts+=(--ro-bind "$binary" /examples)
fi
if [[ $1 != --rehearse ]]; then
    display=${WAYLAND_DISPLAY:?}
    [[ $display == /* ]] || display=$XDG_RUNTIME_DIR/$display
    [[ -S $display && -S $XDG_RUNTIME_DIR/pulse/native ]] || exit 2
    mounts+=(--ro-bind "$display" /tmp/test/display --setenv WAYLAND_DISPLAY display
             --ro-bind "$XDG_RUNTIME_DIR/pulse/native" /tmp/test/audio
             --setenv PULSE_SERVER unix:/tmp/test/audio)
fi
limit=900
[[ $1 != --rehearse ]] || limit=60
if ! bwrap --die-with-parent --unshare-all --clearenv --dev /dev --proc /proc \
    --tmpfs /tmp --perms 0700 --dir /tmp/test "${mounts[@]}" \
    --symlink usr/bin /bin --symlink usr/lib /lib --symlink usr/lib /lib64 \
    --setenv HOME /tmp/test --setenv XDG_RUNTIME_DIR /tmp/test --setenv LANG C.UTF-8 \
    --setenv PATH /usr/bin --setenv GSETTINGS_BACKEND memory --setenv GSETTINGS_SCHEMA_DIR /tmp/test \
    --ro-bind "$PWD/target/debug/tuxt-gui" /tuxt-gui --chdir /tmp/test \
    timeout "$limit" dbus-run-session -- bash -seu -- "$1" >/dev/null 2>&1 <<'PRIVATE'
glib-compile-schemas --targetdir=. /usr/share/glib-2.0/schemas
export GDK_BACKEND=wayland GSK_RENDERER=cairo XDG_SESSION_TYPE=wayland GTK_A11Y=atspi
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/tmp/absent
mkdir -p .config/speech-dispatcher
config=.config/speech-dispatcher/speechd.conf
reader=()
if [[ $1 == --rehearse ]]; then
    export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
    printf 'output * mode 1400x900\nxwayland disable\n' > sway.conf
    sway -c "$PWD/sway.conf" &
    for i in {1..60}; do [[ -S wayland-1 ]] && break; sleep .1; done
    export WAYLAND_DISPLAY=wayland-1
    printf 'DefaultModule "dummy"\n' > "$config"
    reader+=(--debug-file="$PWD/reader.log")
else
    printf 'DefaultModule "espeak-ng"\nAudioOutputMethod "pulse"\nDefaultVolume -20\n' > "$config"
fi
speech-dispatcher -s &
speech=$!
sleep .5
orca "${reader[@]}" &
orca_pid=$!
sleep 2
kill -0 "$orca_pid" "$speech"
if [[ $1 != --statuses ]]; then
    /tuxt-gui --demo &
    gui=$!
fi
if [[ $1 == --rehearse ]]; then
    sleep 2
    wtype -s 350 -k F8 -s 500 -M ctrl f -m ctrl -s 600 photo -s 500 -k Tab -s 700 -k space -s 800
    sleep 1
    grep 'SPEECH DISPATCHER: Speaking' reader.log > spoken
    for key in 'Search conversations' 'Message draft' 'Demo line' 'Photo walk' 'Replies are unavailable'; do
        grep -qi "$key" spoken
    done
    kill "$gui"
    wait "$gui" || true
elif [[ $1 == --listen ]]; then
    wait "$gui"
fi
if [[ $1 != --listen ]]; then
    TUXT_ORCA_EXAMPLES="$1" /examples --ignored --exact interaction_tests::interaction >example-result &
    examples=$!
    if [[ $1 == --rehearse ]]; then
        sleep 2
        wtype -s 400 -k space -s 800 -k space -s 800 -k space -s 800 -k space -s 800 -k space -s 800 -k space -s 900
        grep 'SPEECH DISPATCHER: Speaking' reader.log > spoken
        for key in Connected Offline 'History may be incomplete' Queued 'Accepted by phone' 'Do not resend'; do
            grep -qi "$key" spoken
        done
    fi
    wait "$examples"
    grep -q "^test result: ok[.] 1 passed" example-result
fi
kill -0 "$orca_pid" "$speech"
PRIVATE
then
    echo orca_session=failed
    exit 1
fi
echo orca_session=pass
