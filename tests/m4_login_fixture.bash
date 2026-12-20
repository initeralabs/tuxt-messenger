#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# No real sudo, PAM session or login. Emulate login's retry and exit semantics.
set -euo pipefail
source tools/m4-login-session.bash
mode=$1
sudo() {
    case $1 in
        mktemp) mktemp "$TMPDIR/policy.XXXXXXXX" ;;
        tee|chmod|unlink) command "$@" ;;
        systemd-run)
            [[ $* == *"BindReadOnlyPaths=$policy:/etc/pam.d/login"* &&
               $* == *"RuntimeMaxSec=180"* && ${!#} == tuxt-m4-check ]] || return 2
            local token
            token=$(awk '/^# tuxt-run / {print $3}' "$policy")
            [[ $token =~ ^[0-9a-f]{48}$ ]] || return 2
            cp "$policy" "$TMPDIR/observed"
            case $mode in
                success) touch "$TMPDIR/.m4-complete-$token" ;;
                timeout) return 124 ;;
                failed) touch "$TMPDIR/.m4-complete-stale" ;;
                *) return 2 ;;
            esac
            ;;
        -H)
            [[ $2 == -u && $3 == tuxt-m4-check && ${!#} == /home/tuxt-m4-check/.m4-complete-* ]] || return 2
            local file=${!#}
            case $4 in
                test) test -f "$TMPDIR/${file##*/}" ;;
                unlink) unlink "$TMPDIR/${file##*/}" ;;
                *) return 2 ;;
            esac
            ;;
        *) return 2 ;;
    esac
}
m4_login_session
