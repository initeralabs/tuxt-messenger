#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Read-only aggregate presence of this checkout's debug processes.
set -euo pipefail
[[ -z ${CI:-} ]] || exit 2
cd "$(dirname "$0")/.."
[[ $# == 0 ]] || exit 2
for name in tuxtd tuxt-gui; do
    result=absent
    for path in /proc/[0-9]*/exe; do
        if [[ $path -ef target/debug/$name ]]; then result=present; break; fi
    done
    echo "m4_$name=$result"
done
