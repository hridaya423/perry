#!/usr/bin/env bash
set -uo pipefail

usage="usage: run.sh windows|linux
  PERRY_CUA_DRIVER     the pinned cua-driver binary (cua/configuration.rs CUA_DRIVER_PINS)
  PERRY_TORTURE_REPEATS  attempts per torture scenario (default 5)"
system=${1:?$usage}
suites=(driver_torture_live_tests:34)

: "${PERRY_CUA_DRIVER:?$usage}"
export PERRY_TORTURE_REPEATS=${PERRY_TORTURE_REPEATS:-5}

expect_passed() {
    local log=$1 want=$2 passed
    passed=$(sed -n 's/^test result: ok\. \([0-9]*\) passed.*/\1/p' "$log" | tail -1)
    if [ "${passed:-0}" != "$want" ]; then
        echo "== live $system $(basename "$log" .out): FAILED, expected $want live tests to pass, saw ${passed:-0}"
        return 1
    fi
    echo "== live $system $(basename "$log" .out): $want of $want live tests passed"
}

tests=()
for suite in "${suites[@]}"; do tests+=(--test "${suite%%:*}"); done

linux() {
    local missing=() tool status=0 suite
    for tool in Xvfb dbus-run-session xdotool tesseract python3 gnome-calculator gedit /usr/libexec/at-spi-bus-launcher; do
        command -v "$tool" >/dev/null || missing+=("$tool")
    done
    python3 -c 'import gi; gi.require_version("Gtk", "3.0"); gi.require_version("GdkX11", "3.0")' 2>/dev/null || missing+=(python3-gi)
    if ((${#missing[@]})); then
        echo "== live linux: FAILED, missing ${missing[*]}"
        echo "   install: apt-get install xvfb dbus-x11 xdotool tesseract-ocr python3-gi gir1.2-gtk-3.0 gir1.2-webkit2-4.1 gnome-calculator gedit at-spi2-core"
        return 1
    fi
    cargo test -p perry-drivers "${tests[@]}" --no-run || return 1
    PERRY_LIVE_LOG_DIR=${PERRY_LIVE_LOG_DIR:-/mnt/d/perry-desktop/logs}/drivers-$(date +%Y%m%d-%H%M%S)
    export PERRY_LIVE_LOG_DIR
    mkdir -p "$PERRY_LIVE_LOG_DIR"
    echo "== live linux: logs in $PERRY_LIVE_LOG_DIR"
    for suite in "${suites[@]}"; do
        local name=${suite%%:*} want=${suite##*:} out
        out=$PERRY_LIVE_LOG_DIR/$name.out
        PERRY_LIVE_SUITE=$name dbus-run-session -- bash -c '
            display=:$((90 + RANDOM % 9))
            Xvfb "$display" -screen 0 1600x1000x24 -nolisten tcp >/dev/null 2>&1 &
            xvfb=$!
            export DISPLAY=$display GTK_A11Y=atspi NO_AT_BRIDGE=0 XDG_SESSION_TYPE=x11
            /usr/libexec/at-spi-bus-launcher --launch-immediately >/dev/null 2>&1 &
            atspi=$!
            for _ in $(seq 100); do xdotool getmouselocation >/dev/null 2>&1 && break; sleep 0.1; done
            cargo test -p perry-drivers --test "$PERRY_LIVE_SUITE" -- --ignored --test-threads=1 --nocapture live::
            status=$?
            kill $atspi $xvfb 2>/dev/null
            wait 2>/dev/null
            exit $status
        ' 2>&1 | tee "$out"
        [ "${PIPESTATUS[0]}" = 0 ] && expect_passed "$out" "$want" || status=1
    done
    return "$status"
}

windows() {
    local out status=0 task suite exe
    local stamp; stamp=$(date +%Y%m%d-%H%M%S)
    local logs=${PERRY_LIVE_LOG_DIR:-/d/perry-desktop/logs}/drivers-$stamp
    local logs_windows; logs_windows=$(cygpath -wa "$(mkdir -p "$logs" && cd "$logs" && pwd)")
    local tmp_windows=${PERRY_LIVE_TMP_WINDOWS:-'D:\perry-desktop\tmp'}
    out=$(cargo test -p perry-drivers "${tests[@]}" --no-run 2>&1)
    status=$?
    printf '%s\n' "$out"
    [ "$status" = 0 ] || return 1
    {
        printf '@echo off\r\nset TMP=%s\r\nset TEMP=%s\r\nset PERRY_LIVE_LOG_DIR=%s\r\n' "$tmp_windows" "$tmp_windows" "$logs_windows"
        printf 'set PERRY_CUA_DRIVER=%s\r\n' "$(cygpath -wa "$PERRY_CUA_DRIVER")"
        printf 'set PERRY_TORTURE_REPEATS=%s\r\n' "$PERRY_TORTURE_REPEATS"
        for suite in "${suites[@]}"; do
            exe=$(printf '%s\n' "$out" | sed -n "s/.*Executable.*(\(.*${suite%%:*}-[0-9a-f]*\.exe\)).*/\1/p" | tail -1)
            if [ -z "$exe" ]; then
                echo "== live windows: FAILED, no ${suite%%:*} test executable" >&2
                return 1
            fi
            printf '"%s" --ignored --test-threads=1 --nocapture live:: > %s\\%s.out 2>&1\r\n' "$(cygpath -wa "$exe")" "$logs_windows" "${suite%%:*}"
        done
        printf 'echo done > %s\\live.status\r\n' "$logs_windows"
    } > "$logs/live.cmd" || return 1
    # The suites drive real windows, so they run as a scheduled task in the logged-in user's
    # session; conhost --headless keeps the task from opening a console window.
    task=PerryDriversLive-$$
    MSYS_NO_PATHCONV=1 schtasks.exe /Create /TN "$task" /TR "conhost.exe --headless $logs_windows\\live.cmd" /SC ONCE /ST 00:00 /IT /F >/dev/null 2>&1 &&
        MSYS_NO_PATHCONV=1 schtasks.exe /Run /TN "$task" >/dev/null
    for _ in $(seq 7200); do
        [ -s "$logs/live.status" ] && break
        sleep 1
    done
    MSYS_NO_PATHCONV=1 schtasks.exe /Delete /TN "$task" /F >/dev/null 2>&1
    echo "== live windows: logs in $logs"
    if [ ! -s "$logs/live.status" ]; then
        echo "== live windows: FAILED, the scheduled task did not finish in 2 h; is a user logged in at the console?"
        return 1
    fi
    status=0
    for suite in "${suites[@]}"; do
        cat "$logs/${suite%%:*}.out"
        expect_passed "$logs/${suite%%:*}.out" "${suite##*:}" || status=1
    done
    return "$status"
}

case $system in
linux) linux ;;
windows) windows ;;
*)
    echo "$usage" >&2
    exit 2
    ;;
esac
