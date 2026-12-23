#!/usr/bin/env bash
set -u
if [ -z "${PERRY_LAB_BUS:-}" ]; then
    PERRY_LAB_BUS=1 exec dbus-run-session -- bash "$0" "$@"
fi
lab=$HOME/perry-desktop/ui-lab
shots=$lab/talk
display=:79
request=${1:-What can you do?}
rm -rf "$shots" && mkdir -p "$shots" && : > "$lab/talk.log"
cp "$HOME/perry-desktop/target/debug/perry" "$lab/perry" || exit 1
export DISPLAY=$display GDK_BACKEND=x11 NO_AT_BRIDGE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 LIBGL_ALWAYS_SOFTWARE=1
export XDG_RUNTIME_DIR=$lab/runtime XDG_CONFIG_HOME=$lab/config XDG_DATA_HOME=$lab/data XDG_CACHE_HOME=$lab/cache HOME=$lab/home
unset WAYLAND_DISPLAY
dbus-update-activation-environment --all >/dev/null 2>&1
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME/gtk-3.0" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$HOME" && chmod 700 "$XDG_RUNTIME_DIR"
printf '[Settings]\ngtk-enable-animations=0\n' > "$XDG_CONFIG_HOME/gtk-3.0/settings.ini"
printf '{"perry.onboarding.completed": true}\n' > "$XDG_CONFIG_HOME/perry/defaults.json" 2>/dev/null || { mkdir -p "$XDG_CONFIG_HOME/perry"; printf '{"perry.onboarding.completed": true}\n' > "$XDG_CONFIG_HOME/perry/defaults.json"; }
pkill -f "Xvfb $display" 2>/dev/null
pkill -f "$lab/perry" 2>/dev/null
rm -f /tmp/.X79-lock
Xvfb "$display" -screen 0 1440x900x24 -nolisten tcp -nolisten unix +extension Composite > "$lab/xvfb-talk.log" 2>&1 &
xvfb=$!
sleep 1
xsetroot -solid '#8fa79a'
openbox > /dev/null 2>&1 &
wm=$!
xcompmgr > /dev/null 2>&1 &
compositor=$!
sleep 1
mousepad > /dev/null 2>&1 &
editor=$!
for _ in $(seq 1 40); do xdotool search --onlyvisible --class mousepad > /dev/null 2>&1 && break; sleep 0.5; done
xdotool search --onlyvisible --class mousepad windowactivate --sync 2>/dev/null
shot() { import -window root "$shots/$1.png"; echo "shot $1"; }
"$lab/perry" --perry-scripted-model >> "$lab/talk.log" 2>&1 &
perry=$!
sleep 15
shot 1-launched
"$lab/perry" >> "$lab/talk.log" 2>&1
for _ in $(seq 1 60); do
    xwininfo -root -tree 2>/dev/null | grep -qE '"Perry": \("perry" "Perry"\)  [0-9]{3,}x' && break
    sleep 0.5
done
sleep 4
shot 2-opened
xdotool mousemove 800 307 click 1
sleep 0.5
xdotool type --delay 40 "$request"
sleep 1
shot 3-typed
xdotool key Return
sleep 8
shot 4-answered
kill "$perry" "$editor" "$compositor" "$wm" "$xvfb" 2>/dev/null
wait 2>/dev/null
grep -vE "pointer_moved|dbus-daemon|^\*\*|^$|portal|Spi" "$lab/talk.log" | tail -60
