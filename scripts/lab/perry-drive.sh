#!/bin/bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
APP="${PERRY_APP:-$REPO_ROOT/build/debug-p1/Build/Products/Debug/Perry.app}"
EVIDENCE_DIR="$REPO_ROOT/build/evidence/lab"

perry_pid() { pgrep -x Perry | head -1 || true; }

cmd="${1:-}"
case "$cmd" in
    launch)
        shift
        mkdir -p "$EVIDENCE_DIR"
        if pid="$(perry_pid)"; [ -n "$pid" ]; then
            "$0" quit
        fi
        LOG="$EVIDENCE_DIR/perf-$(date -u +%Y%m%dT%H%M%SZ).jsonl"
        if codesign -dv "$APP" 2>&1 | grep -q "adhoc,runtime"; then
            codesign --force --sign - "$APP/Contents/MacOS/Perry" >/dev/null 2>&1
            echo "perry-drive: re-signed adhoc without hardened runtime for lab launch" >&2
        fi
        ENVS=(--env "PERRY_PERFORMANCE_EVENT_LOG=$LOG" --env "PERRY_ALLOW_SCREEN_CAPTURE=1" --env "PERRY_DATA_DIRECTORY=${PERRY_DATA_DIRECTORY:-}")
        for name in PERRY_AGENT_TRACE PERRY_CLAUDE_CODE_MODEL PERRY_LAB_AUTO_APPROVE PERRY_GUIDE_DRILL_STATE PERRY_OVERLAY_DUMP; do
            [ -n "${!name:-}" ] && ENVS+=(--env "$name=${!name}")
        done
        if [ "$#" -gt 0 ]; then
            open -n "$APP" "${ENVS[@]}" --args "$@"
        else
            open -n "$APP" "${ENVS[@]}"
        fi
        for _ in $(seq 1 30); do
            pid="$(perry_pid)"
            [ -n "$pid" ] && break
            sleep 1
        done
        [ -n "${pid:-}" ] || { echo "perry-drive: Perry did not launch" >&2; exit 1; }
        echo "pid=$pid"
        echo "perf_log=$LOG"
        ;;
    quit)
        pid="$(perry_pid)"
        [ -n "$pid" ] || exit 0
        osascript -e 'tell application "Perry" to quit' >/dev/null 2>&1 || true
        for _ in $(seq 1 10); do
            kill -0 "$pid" 2>/dev/null || exit 0
            sleep 0.5
        done
        kill -9 "$pid" 2>/dev/null || true
        ;;
    *)
        echo "usage: perry-drive.sh {launch|quit}" >&2
        exit 2
        ;;
esac
