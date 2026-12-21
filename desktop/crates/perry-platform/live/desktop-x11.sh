#!/usr/bin/env bash
# Runs perry-platform's live_desktop_linux and live_input_linux tests, each on a fresh private X11 desktop:
# Xvfb (nothing reaches a real screen), openbox, the AT-SPI bus and a session
# bus from dbus-run-session, with XDG directories in a temp dir. WSLg's display
# and Wayland socket are ignored. Run from the workspace root on Linux.
set -uo pipefail

want=20
missing=()
for tool in Xvfb openbox mousepad zenity dbus-run-session xprop /usr/libexec/at-spi-bus-launcher; do
    command -v "$tool" >/dev/null || [ -x "$tool" ] || missing+=("$tool")
done
if ((${#missing[@]})); then
    echo "== live desktop x11: FAILED, missing ${missing[*]}"
    echo "   install: apt-get install --no-install-recommends xvfb openbox mousepad zenity libatk-adaptor at-spi2-core x11-utils dbus-x11"
    exit 1
fi

cargo test -p perry-platform --all-features --test live_desktop_linux --test live_input_linux --no-run || exit 1

display=
for number in $(seq 90 120); do
    if [ ! -e "/tmp/.X$number-lock" ] && [ ! -e "/tmp/.X11-unix/X$number" ]; then
        display=:$number
        break
    fi
done
[ -n "$display" ] || { echo "== live desktop x11: FAILED, no free display number"; exit 1; }

home=$(mktemp -d)
mkdir -m 700 "$home/runtime"
log=$(mktemp)
trap 'rm -rf "$home" "$log"' EXIT

env -u WAYLAND_DISPLAY -u WSL2_GUI_APPS_ENABLED \
    DISPLAY="$display" XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=X-Openbox GDK_BACKEND=x11 \
    NO_AT_BRIDGE=0 GTK_MODULES=gail:atk-bridge \
    XDG_DATA_HOME="$home/data" XDG_CONFIG_HOME="$home/config" XDG_CACHE_HOME="$home/cache" XDG_RUNTIME_DIR="$home/runtime" \
    dbus-run-session -- bash -c '
        suite() {
            Xvfb "$DISPLAY" -screen 0 1920x1080x24 -nolisten tcp +extension Composite >/dev/null 2>&1 &
            xvfb=$!
            for _ in $(seq 100); do xprop -root >/dev/null 2>&1 && break; sleep 0.1; done
            /usr/libexec/at-spi-bus-launcher --launch-immediately >/dev/null 2>&1 &
            atspi=$!
            openbox >/dev/null 2>&1 &
            wm=$!
            for _ in $(seq 100); do
                xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -q "window id" &&
                    busctl --user status org.a11y.Bus >/dev/null 2>&1 && break
                sleep 0.1
            done
            cargo test -p perry-platform --all-features --test "$1" -- --ignored --test-threads=1 --nocapture
            local result=$?
            pkill -P $$ mousepad 2>/dev/null
            pkill -P $$ zenity 2>/dev/null
            kill $wm $atspi $xvfb 2>/dev/null
            wait 2>/dev/null
            return $result
        }
        suite live_desktop_linux
        status=$?
        suite live_input_linux || status=1
        exit $status
    ' 2>&1 | tee "$log"
status=${PIPESTATUS[0]}
passed=$(sed -n 's/^test result: ok\. \([0-9]*\) passed.*/\1/p' "$log" | awk '{ total += $1 } END { print total }')
if [ "$status" = 0 ] && [ "${passed:-0}" = "$want" ]; then
    echo "== live desktop x11: $want of $want live tests passed"
else
    echo "== live desktop x11: FAILED, expected $want live tests to pass, saw ${passed:-0} (exit $status)"
    exit 1
fi
