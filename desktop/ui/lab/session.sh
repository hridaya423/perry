#!/usr/bin/env bash
# Runs a command on a private X display (Xvfb with Composite, openbox, xcompmgr) and a private
# D-Bus session, the stack Perry's Linux lab needs. Usage: session.sh <command> [args...]
set -u
if [ -z "${PERRY_LAB_BUS:-}" ]; then
    PERRY_LAB_BUS=1 exec dbus-run-session -- bash "$0" "$@"
fi
display=${PERRY_LAB_DISPLAY:-:83}
export DISPLAY=127.0.0.1$display XDG_SESSION_TYPE=x11 GDK_BACKEND=x11 WEBKIT_DISABLE_DMABUF_RENDERER=1 LIBGL_ALWAYS_SOFTWARE=1
unset WAYLAND_DISPLAY
pkill -f "Xvfb $display " 2>/dev/null
rm -f "/tmp/.X${display#:}-lock"
Xvfb "$display" -screen 0 1440x900x24 -listen tcp -nolisten unix +extension Composite > /dev/null 2>&1 &
xvfb=$!
for _ in $(seq 1 50); do xdpyinfo > /dev/null 2>&1 && break; sleep 0.1; done
xsetroot -solid '#8fa79a'
openbox > /dev/null 2>&1 &
wm=$!
xcompmgr > /dev/null 2>&1 &
compositor=$!
dbus-update-activation-environment --all > /dev/null 2>&1
gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>' > /dev/null
sleep 1
"$@"
status=$?
kill "$compositor" "$wm" "$xvfb" 2>/dev/null
wait 2>/dev/null
exit "$status"
