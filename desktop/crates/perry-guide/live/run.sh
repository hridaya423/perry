#!/usr/bin/env bash
set -uo pipefail

system=${1:?usage: run.sh windows|linux}
test_target=hardware_and_keys_tests

expect_passed() {
    local log=$1 want=$2 passed
    passed=$(sed -n 's/^test result: ok\. \([0-9]*\) passed.*/\1/p' "$log" | tail -1)
    if [ "${passed:-0}" != "$want" ]; then
        echo "== guide live $system: FAILED, expected $want live tests to pass, saw ${passed:-0}"
        return 1
    fi
    echo "== guide live $system: $want of $want live tests passed"
}

linux() {
    local missing=() tool
    for tool in dbus-run-session gnome-keyring-daemon; do
        command -v "$tool" >/dev/null || missing+=("$tool")
    done
    if ((${#missing[@]})); then
        echo "== guide live linux: FAILED, missing ${missing[*]}"
        return 1
    fi
    cargo test -p perry-guide --all-features --test "$test_target" --no-run || return 1
    local home log status
    home=$(mktemp -d)
    mkdir -m 700 "$home/runtime"
    log=$(mktemp)
    export XDG_DATA_HOME=$home/data XDG_CONFIG_HOME=$home/config XDG_RUNTIME_DIR=$home/runtime
    dbus-run-session -- bash -c "
        echo -n perry-live | gnome-keyring-daemon --unlock --components=secrets >/dev/null
        cargo test -p perry-guide --all-features --test $test_target -- --ignored --test-threads=1 --nocapture
    " 2>&1 | tee "$log"
    status=${PIPESTATUS[0]}
    [ "$status" = 0 ] && expect_passed "$log" 1
    status=$?
    rm -rf "$home" "$log"
    return "$status"
}

windows() {
    local out exe task status
    local logs=${PERRY_LIVE_LOG_DIR:-/d/perry-desktop/logs}
    local logs_windows=${PERRY_LIVE_LOG_DIR_WINDOWS:-'D:\perry-desktop\logs'}
    local tmp_windows=${PERRY_LIVE_TMP_WINDOWS:-'D:\perry-desktop\tmp'}
    mkdir -p "$logs"
    out=$(cargo test -p perry-guide --all-features --test "$test_target" --no-run 2>&1)
    status=$?
    printf '%s\n' "$out"
    [ "$status" = 0 ] || return 1
    exe=$(printf '%s\n' "$out" | sed -n "s/.*Executable.*(\(.*${test_target}-[0-9a-f]*\.exe\)).*/\1/p" | tail -1)
    if [ -z "$exe" ]; then
        echo "== guide live windows: FAILED, no $test_target test executable"
        return 1
    fi
    exe=$(cygpath -wa "$exe")
    # Credential Manager refuses an SSH logon session, so the test runs as a scheduled task in the
    # logged-in user's session; conhost --headless keeps it from opening a console window.
    rm -f "$logs/guide-live-windows.out" "$logs/guide-live-windows.status"
    printf '@echo off\r\nset TMP=%s\r\nset TEMP=%s\r\n"%s" --ignored --test-threads=1 --nocapture > %s\\guide-live-windows.out 2>&1\r\necho %%ERRORLEVEL%% > %s\\guide-live-windows.status\r\n' \
        "$tmp_windows" "$tmp_windows" "$exe" "$logs_windows" "$logs_windows" > "$logs/guide-live-windows.cmd"
    task=PerryGuideLiveTests-$$
    MSYS_NO_PATHCONV=1 schtasks.exe /Create /TN "$task" /TR "conhost.exe --headless $logs_windows\\guide-live-windows.cmd" /SC ONCE /ST 00:00 /IT /F >/dev/null 2>&1 &&
        MSYS_NO_PATHCONV=1 schtasks.exe /Run /TN "$task" >/dev/null
    for _ in $(seq 300); do
        [ -s "$logs/guide-live-windows.status" ] && break
        sleep 1
    done
    MSYS_NO_PATHCONV=1 schtasks.exe /Delete /TN "$task" /F >/dev/null 2>&1
    if [ ! -s "$logs/guide-live-windows.status" ]; then
        echo "== guide live windows: FAILED, the scheduled task did not finish in 300 s; is a user logged in at the console?"
        return 1
    fi
    cat "$logs/guide-live-windows.out"
    status=$(tr -dc '0-9' < "$logs/guide-live-windows.status")
    [ "$status" = 0 ] && expect_passed "$logs/guide-live-windows.out" 1
}

case $system in
linux) linux ;;
windows) windows ;;
*)
    echo "unknown system: $system" >&2
    exit 2
    ;;
esac
