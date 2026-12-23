#!/usr/bin/env bash
set -euo pipefail

usage="usage: wsl-hold.sh start <name> [hours] | stop <name> | run <name> -- <command>..."
host=${PERRY_PC_HOST:-win-ts}
here=$(cd "$(dirname "$0")" && pwd)
action=${1:?$usage}
name=${2:?$usage}

hold() {
    scp -q "$here/wsl-hold.ps1" "$host:D:/perry-desktop/wsl-hold.ps1"
    ssh "$host" powershell -NoProfile -ExecutionPolicy Bypass -File D:/perry-desktop/wsl-hold.ps1 "$@"
}

case $action in
start) hold start "$name" "${3:-4}" ;;
stop) hold stop "$name" ;;
run)
    [ "${3:-}" = -- ] || { echo "$usage" >&2; exit 2; }
    shift 3
    hold start "$name" 4
    trap 'hold stop "$name"' EXIT
    "$@"
    ;;
*) echo "$usage" >&2; exit 2 ;;
esac
