#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Sourced by m4-graphical.bash after its disposable-account preflight.

m4_login_session() (
    set -euo pipefail
    local name=tuxt-m4-check policy nonce receipt phase
    nonce=$(python3 -I -B -c 'import secrets; print(secrets.token_hex(24))')
    receipt=/home/$name/.m4-complete-$nonce
    # The login child sees this root-owned policy in its own mount namespace.
    # login may ask for another username on retry. Gate each PAM stack
    # before any included module, especially pam_systemd in the session.
    policy=$(sudo mktemp /run/tuxt-m4-login.XXXXXXXX)
    trap 'sudo unlink -- "$policy"' EXIT
    trap 'exit 1' HUP INT TERM
    {
        printf '#%%PAM-1.0\n# tuxt-run %s\n' "$nonce"
        for phase in auth account password session; do
            printf '%s requisite pam_succeed_if.so quiet user = %s\n' "$phase" "$name"
            printf '%s include omarchy-login\n' "$phase"
        done
    } | sudo tee "$policy" >/dev/null
    sudo chmod 0644 "$policy"
    sudo systemd-run --quiet --pty --wait --collect -p LimitCORE=0 -p RuntimeMaxSec=180 \
        -p "BindReadOnlyPaths=$policy:/etc/pam.d/login" /usr/bin/login "$name"
    # util-linux login can return zero after a failed login shell. Require
    # the matching marker written only after probe and desktop teardown.
    if ! sudo -H -u "$name" test -f "$receipt"; then
        echo graphical_login=missing_completion >&2
        exit 1
    fi
    sudo -H -u "$name" unlink -- "$receipt"
)
