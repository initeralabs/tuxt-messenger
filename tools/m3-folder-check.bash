#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Keep the original step 5 entry point strictly folder-only.
set +x
if (( $# != 1 )) || [[ $1 != --folders-only ]]; then
    echo 'folder_check=invalid_invocation'
    exit 2
fi
exec /home/exobo/Work/tuxt-messenger/tools/m3-map-check.bash --folders-only
