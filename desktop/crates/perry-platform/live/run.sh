#!/usr/bin/env bash
set -uo pipefail

system=${1:?usage: run.sh windows|linux}

expect_passed() {
    local log=$1 want=$2 passed
    passed=$(sed -n 's/^test result: ok\. \([0-9]*\) passed.*/\1/p' "$log" | tail -1)
    if [ "${passed:-0}" != "$want" ]; then
        echo "== live $system: FAILED, expected $want live tests to pass, saw ${passed:-0}"
        return 1
    fi
    echo "== live $system: $want of $want live tests passed"
}

linux() {
    local missing=() tool
    for tool in dbus-run-session dbus-daemon gnome-keyring-daemon secret-tool busctl pipewire gsettings \
        /usr/libexec/at-spi-bus-launcher /usr/libexec/xdg-desktop-portal; do
        command -v "$tool" >/dev/null || missing+=("$tool")
    done
    if ((${#missing[@]})); then
        echo "== live linux: FAILED, missing ${missing[*]}"
        echo "   install: apt-get install gnome-keyring libsecret-tools at-spi2-core xdg-desktop-portal pipewire libglib2.0-bin"
        return 1
    fi
    cargo test -p perry-platform --all-features --test live_linux --no-run || return 1
    local home log locked status
    home=$(mktemp -d)
    mkdir -m 700 "$home/runtime"
    log=$(mktemp)
    locked=$(mktemp)
    export XDG_DATA_HOME=$home/data XDG_CONFIG_HOME=$home/config XDG_RUNTIME_DIR=$home/runtime
    # The portal frontend must not start a GUI backend (xdg-desktop-portal-gtk opens a display);
    # with no backend it answers introspection at once, offering only frontend-only portals.
    # Portal 1.14 (Ubuntu 22.04) finds backends only in XDG_DESKTOP_PORTAL_DIR; 1.17 and later read portals.conf.
    export XDG_DESKTOP_PORTAL_DIR=$home/portals
    mkdir -p "$XDG_DESKTOP_PORTAL_DIR" "$XDG_CONFIG_HOME/xdg-desktop-portal"
    printf '[preferred]\ndefault=none\n' | tee "$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf" \
        > "$XDG_CONFIG_HOME/xdg-desktop-portal/gnome-portals.conf"
    XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=GNOME dbus-run-session -- bash -c '
        echo -n perry-live | gnome-keyring-daemon --unlock --components=secrets >/dev/null
        printf locked-secret | secret-tool store --label="Perry live locked" service dev.perry.live-locked account a
        /usr/libexec/at-spi-bus-launcher --launch-immediately >/dev/null 2>&1 &
        atspi=$!
        pipewire >/dev/null 2>&1 &
        pipewire=$!
        for _ in $(seq 100); do
            [ -S "$XDG_RUNTIME_DIR/pipewire-0" ] && busctl --user status org.a11y.Bus >/dev/null 2>&1 && break
            sleep 0.1
        done
        cargo test -p perry-platform --all-features --test live_linux -- --ignored --test-threads=1 --nocapture --skip live_locked
        status=$?
        kill $atspi $pipewire 2>/dev/null
        wait 2>/dev/null
        exit $status
    ' 2>&1 | tee "$log"
    status=${PIPESTATUS[0]}
    if [ "$status" = 0 ] && expect_passed "$log" 4; then
        echo "== live linux: the same keyring, started locked"
        dbus-run-session -- bash -c '
            gnome-keyring-daemon --start --components=secrets >/dev/null
            cargo test -p perry-platform --all-features --test live_linux -- --ignored --nocapture --exact live_locked_keyring_is_never_read_without_unlock
        ' 2>&1 | tee "$locked"
        status=${PIPESTATUS[0]}
        [ "$status" = 0 ] && expect_passed "$locked" 1
        status=$?
    else
        status=1
    fi
    [ "$status" = 0 ] && linux_services
    status=$?
    rm -rf "$home"
    return "$status"
}

linux_services() {
    local missing=() tool log pdfium
    for tool in /usr/libexec/evolution-source-registry /usr/libexec/evolution-calendar-factory; do
        [ -x "$tool" ] || missing+=("$tool")
    done
    if ((${#missing[@]})); then
        echo "== live linux services: FAILED, missing ${missing[*]}"
        echo "   install: apt-get install evolution-data-server"
        return 1
    fi
    pdfium=$(bash crates/perry-platform/live/fetch-pdfium.sh linux "$PWD/../pdfium/linux") || return 1
    cargo test -p perry-platform --all-features --test live_services_linux --no-run || return 1
    log=$(mktemp)
    # The calendar fixture's all-day event is expected at midnight Berlin time; WSL follows the PC's zone.
    TZ=Europe/Berlin PERRY_PDFIUM_DIR=$pdfium XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=GNOME dbus-run-session -- \
        cargo test -p perry-platform --all-features --test live_services_linux -- --ignored --test-threads=1 --nocapture --skip live_desktop_ \
        2>&1 | tee "$log"
    [ "${PIPESTATUS[0]}" = 0 ] && expect_passed "$log" 6
}

windows() {
    local out exe task status
    local logs=${PERRY_LIVE_LOG_DIR:-/d/perry-desktop/logs}
    local logs_windows=${PERRY_LIVE_LOG_DIR_WINDOWS:-'D:\perry-desktop\logs'}
    local tmp_windows=${PERRY_LIVE_TMP_WINDOWS:-'D:\perry-desktop\tmp'}
    mkdir -p "$logs"
    out=$(cargo test -p perry-platform --all-features --test live_windows --no-run 2>&1)
    status=$?
    printf '%s\n' "$out"
    [ "$status" = 0 ] || return 1
    exe=$(printf '%s\n' "$out" | sed -n 's/.*Executable.*(\(.*live_windows-[0-9a-f]*\.exe\)).*/\1/p' | tail -1)
    if [ -z "$exe" ]; then
        echo "== live windows: FAILED, no live_windows test executable"
        return 1
    fi
    exe=$(cygpath -wa "$exe")
    # Credential Manager refuses an SSH logon session, so the tests run as a scheduled task in the
    # logged-in user's session; conhost --headless keeps it from opening a console window.
    rm -f "$logs/live-windows.out" "$logs/live-windows.status"
    printf '@echo off\r\nset TMP=%s\r\nset TEMP=%s\r\n"%s" --ignored --test-threads=1 --nocapture > %s\\live-windows.out 2>&1\r\necho %%ERRORLEVEL%% > %s\\live-windows.status\r\n' \
        "$tmp_windows" "$tmp_windows" "$exe" "$logs_windows" "$logs_windows" > "$logs/live-windows.cmd"
    task=PerryLiveTests-$$
    MSYS_NO_PATHCONV=1 schtasks.exe /Create /TN "$task" /TR "conhost.exe --headless $logs_windows\\live-windows.cmd" /SC ONCE /ST 00:00 /IT /F >/dev/null 2>&1 &&
        MSYS_NO_PATHCONV=1 schtasks.exe /Run /TN "$task" >/dev/null
    for _ in $(seq 300); do
        [ -s "$logs/live-windows.status" ] && break
        sleep 1
    done
    MSYS_NO_PATHCONV=1 schtasks.exe /Delete /TN "$task" /F >/dev/null 2>&1
    if [ ! -s "$logs/live-windows.status" ]; then
        echo "== live windows: FAILED, the scheduled task did not finish in 300 s; is a user logged in at the console?"
        return 1
    fi
    cat "$logs/live-windows.out"
    status=$(tr -dc '0-9' < "$logs/live-windows.status")
    [ "$status" = 0 ] && expect_passed "$logs/live-windows.out" 3 && windows_services
}

windows_services() {
    local out exe task status pdfium
    local logs=${PERRY_LIVE_LOG_DIR:-/d/perry-desktop/logs}
    local logs_windows=${PERRY_LIVE_LOG_DIR_WINDOWS:-'D:\perry-desktop\logs'}
    local tmp_windows=${PERRY_LIVE_TMP_WINDOWS:-'D:\perry-desktop\tmp'}
    pdfium=$(bash crates/perry-platform/live/fetch-pdfium.sh windows "$PWD/../pdfium/windows") || return 1
    out=$(cargo test -p perry-platform --all-features --test live_services_windows --no-run 2>&1)
    status=$?
    printf '%s\n' "$out"
    [ "$status" = 0 ] || return 1
    exe=$(printf '%s\n' "$out" | sed -n 's/.*Executable.*(\(.*live_services_windows-[0-9a-f]*\.exe\)).*/\1/p' | tail -1)
    if [ -z "$exe" ]; then
        echo "== live windows services: FAILED, no live_services_windows test executable"
        return 1
    fi
    exe=$(cygpath -wa "$exe")
    rm -f "$logs/live-services.out" "$logs/live-services.status"
    printf '@echo off\r\nset TMP=%s\r\nset TEMP=%s\r\nset PERRY_PDFIUM_DIR=%s\r\n"%s" --ignored --test-threads=1 --nocapture --skip live_desktop_ > %s\\live-services.out 2>&1\r\necho %%ERRORLEVEL%% > %s\\live-services.status\r\n' \
        "$tmp_windows" "$tmp_windows" "$(cygpath -wa "$pdfium")" "$exe" "$logs_windows" "$logs_windows" > "$logs/live-services.cmd"
    task=PerryLiveServices-$$
    MSYS_NO_PATHCONV=1 schtasks.exe /Create /TN "$task" /TR "conhost.exe --headless $logs_windows\\live-services.cmd" /SC ONCE /ST 00:00 /IT /F >/dev/null 2>&1 &&
        MSYS_NO_PATHCONV=1 schtasks.exe /Run /TN "$task" >/dev/null
    for _ in $(seq 300); do
        [ -s "$logs/live-services.status" ] && break
        sleep 1
    done
    MSYS_NO_PATHCONV=1 schtasks.exe /Delete /TN "$task" /F >/dev/null 2>&1
    if [ ! -s "$logs/live-services.status" ]; then
        echo "== live windows services: FAILED, the scheduled task did not finish in 300 s; is a user logged in at the console?"
        return 1
    fi
    cat "$logs/live-services.out"
    status=$(tr -dc '0-9' < "$logs/live-services.status")
    [ "$status" = 0 ] && expect_passed "$logs/live-services.out" 6
}

case $system in
linux) linux ;;
windows) windows ;;
*)
    echo "unknown system: $system" >&2
    exit 2
    ;;
esac
