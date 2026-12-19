#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Steps 6–12. Default to navigation only. No message retrieval or submission.
set +x
set -uo pipefail
exec 2>/dev/null
ulimit -c 0 || exit 1

stop_check() {
    printf '%s: CHECK REQUIRED\n' "$1"
    exit 1
}

(( $# <= 1 )) || stop_check "Unsupported check"
case ${1:-} in
    ""|--size-only|--listing-only|--overlap-only|--sessions-only|--folders-only|--notifications-only) ;;
    *) stop_check "Unsupported check" ;;
esac

cd /home/exobo/Work/tuxt-messenger || stop_check "Repository"
(( UID != 0 && UID == EUID )) || stop_check "Unprivileged session"
[[ -t 0 && -t 1 ]] || stop_check "Private interactive terminal"
helper=target/debug/examples/m2-inbox-check
[[ -f $helper && ! -L $helper && -O $helper && -x $helper ]] || stop_check "Diagnostic helper build"
mode=$(stat -c %a -- "$helper") || stop_check "Helper permissions"
(( (8#$mode & 06022) == 0 )) || stop_check "Helper permissions"
command -v timeout >/dev/null || stop_check "Timeout utility"
pgrep -u "$UID" -x tuxtd >/dev/null
[[ $? == 1 ]] || stop_check "Tuxt daemon must be stopped"

# An inherited export flag must not copy the selector to child environments.
set +a
unset selector || stop_check "Private input"
printf 'Enter the paired iPhone alias or Bluetooth address privately (hidden): '
IFS= read -rs selector || stop_check "Private input"
printf '\n'
[[ -n $selector ]] || stop_check "Device selection"
builtin printf '%s' "$selector" | timeout 70s "$helper" "$@" >/dev/null
result=$?
unset selector
case $result in
    0) echo "Paired phone and secure RFCOMM: PASS"
       echo "MAP inbox navigation: PASS"
       case ${1:-} in
           --notifications-only) echo "Notification registration: PASS"
                                 echo "Secure MNS callback: PASS"
                                 echo "Notification unregistration: PASS" ;;
           --size-only) echo "Inbox size-only response: PASS" ;;
           --listing-only) echo "Bounded Inbox listing: PASS" ;;
           --folders-only) echo "Inbox to Outbox navigation: PASS"
                           echo "Outbox to Inbox navigation: PASS" ;;
           --sessions-only) echo "Inbox identity across MAP sessions: PASS"
                            echo "Both MAP sessions closed: PASS"
                            exit 0 ;;
           --overlap-only) echo "Inbox page overlap: PASS"
                           echo "Leading page stability: PASS" ;;
       esac
       echo "MAP session closed: PASS" ;;
    10) stop_check "BlueZ or adapter status" ;;
    11) stop_check "Unique paired device selection" ;;
    12) stop_check "Cached MAP service" ;;
    13) stop_check "Connected peer or link security" ;;
    14) stop_check "MAP discovery or transport" ;;
    15) stop_check "MAP access refused" ;;
    16) stop_check "Inbox navigation" ;;
    17) stop_check "MAP session close" ;;
    19) stop_check "Inbox size-only response" ;;
    20) stop_check "Bounded Inbox listing" ;;
    21) echo "Inbox page overlap: INCONCLUSIVE (short first page)"
        echo "MAP session closed: PASS"; exit 2 ;;
    22) echo "Inbox page overlap: INCONCLUSIVE (Inbox changed)"
        echo "MAP session closed: PASS"; exit 2 ;;
    23) stop_check "Inbox page overlap mismatch" ;;
    24) echo "Inbox identity across MAP sessions: INCONCLUSIVE (short page)"
        echo "MAP session cleanup: PASS"; exit 2 ;;
    25) echo "Inbox identity across MAP sessions: INCONCLUSIVE (leading entries differ)"
        echo "Both MAP sessions closed: PASS"; exit 2 ;;
    26) stop_check "Inbox to Outbox navigation" ;;
    27) stop_check "Outbox to Inbox navigation" ;;
    28) stop_check "Notification registration" ;;
    29) stop_check "Secure MNS callback" ;;
    30) stop_check "Notification unregistration" ;;
    18|124) stop_check "Connection timeout" ;;
    *) stop_check "Diagnostic helper" ;;
esac
