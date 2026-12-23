#!/usr/bin/env bash
# Runs perry-platform's live_desktop_windows and live_input_windows tests in the logged-in
# Windows session, from Git Bash on the PC, at the workspace root. They open Notepad and a
# password box and send keys, so run them only when the owner has opened the desktop
# (`PERRY_PC_DESKTOP=1 scripts/test-on-pc.sh perry-platform`). The tests start under
# `conhost.exe --headless` as a scheduled task (`schtasks /IT`), because an SSH logon has no
# desktop to drive.
set -uo pipefail

logs=${PERRY_LIVE_LOG_DIR:-/d/perry-desktop/logs}
logs_windows=${PERRY_LIVE_LOG_DIR_WINDOWS:-'D:\perry-desktop\logs'}
tmp_windows=${PERRY_LIVE_TMP_WINDOWS:-'D:\perry-desktop\tmp'}
mkdir -p "$logs"

suite() {
    local target=$1 want=$2 out status exe task passed
    out=$(cargo test -p perry-platform --all-features --test "$target" --no-run 2>&1)
    status=$?
    printf '%s\n' "$out"
    [ "$status" = 0 ] || return 1
    exe=$(printf '%s\n' "$out" | sed -n "s/.*Executable.*(\(.*${target}-[0-9a-f]*\.exe\)).*/\1/p" | tail -1)
    if [ -z "$exe" ]; then
        echo "== $target: FAILED, no test executable"
        return 1
    fi
    exe=$(cygpath -wa "$exe")
    rm -f "$logs/$target.out" "$logs/$target.status"
    printf '@echo off\r\nset TMP=%s\r\nset TEMP=%s\r\n"%s" --ignored --test-threads=1 --nocapture > %s\\%s.out 2>&1\r\necho %%ERRORLEVEL%% > %s\\%s.status\r\n' \
        "$tmp_windows" "$tmp_windows" "$exe" "$logs_windows" "$target" "$logs_windows" "$target" > "$logs/$target.cmd"
    task=PerryLive-$target-$$
    MSYS_NO_PATHCONV=1 schtasks.exe /Create /TN "$task" /TR "conhost.exe --headless $logs_windows\\$target.cmd" /SC ONCE /ST 00:00 /IT /F >/dev/null 2>&1 &&
        MSYS_NO_PATHCONV=1 schtasks.exe /Run /TN "$task" >/dev/null
    for _ in $(seq 600); do
        [ -s "$logs/$target.status" ] && break
        sleep 1
    done
    MSYS_NO_PATHCONV=1 schtasks.exe /Delete /TN "$task" /F >/dev/null 2>&1
    if [ ! -s "$logs/$target.status" ]; then
        echo "== $target: FAILED, the scheduled task did not finish in 600 s; is a user logged in at the console?"
        return 1
    fi
    cat "$logs/$target.out"
    status=$(tr -dc '0-9' < "$logs/$target.status")
    passed=$(sed -n 's/^test result: ok\. \([0-9]*\) passed.*/\1/p' "$logs/$target.out" | tail -1)
    if [ "$status" = 0 ] && [ "${passed:-0}" = "$want" ]; then
        echo "== $target: $want of $want live tests passed"
    else
        echo "== $target: FAILED, expected $want live tests to pass, saw ${passed:-0} (exit $status)"
        return 1
    fi
}

suite live_desktop_windows 10
desktop=$?
suite live_input_windows 3
input=$?
[ "$desktop" = 0 ] && [ "$input" = 0 ]
