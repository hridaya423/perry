#!/usr/bin/env bash
set -u
if [ -z "${PERRY_LAB_BUS:-}" ]; then
    PERRY_LAB_BUS=1 exec dbus-run-session -- bash "$0" "$@"
fi
lab=$HOME/perry-desktop/ui-lab
shots=$lab/shots
display=:77
rm -rf "$shots" && mkdir -p "$shots" && : > "$lab/perry.log"
cp "$HOME/perry-desktop/target/debug/perry" "$lab/perry" || exit 1
export DISPLAY=$display PERRY_UI_FIXTURES=$lab/surfaces GDK_BACKEND=x11 NO_AT_BRIDGE=1
export WEBKIT_DISABLE_DMABUF_RENDERER=1 LIBGL_ALWAYS_SOFTWARE=1 XDG_RUNTIME_DIR=$lab/runtime
unset WAYLAND_DISPLAY
mkdir -p "$XDG_RUNTIME_DIR" "$lab/config/gtk-3.0" && chmod 700 "$XDG_RUNTIME_DIR"
printf '[Settings]\ngtk-enable-animations=0\n' > "$lab/config/gtk-3.0/settings.ini"
export XDG_CONFIG_HOME=$lab/config
dbus-update-activation-environment --all >/dev/null 2>&1
pkill -f "Xvfb $display" 2>/dev/null
pkill -f "$lab/perry" 2>/dev/null
composite=()
[ -n "${PERRY_LAB_COMPOSITE:-}" ] && composite=(+extension Composite)
Xvfb "$display" -screen 0 1440x900x24 -nolisten tcp -nolisten unix "${composite[@]}" > "$lab/xvfb.log" 2>&1 &
xvfb=$!
sleep 1
xsetroot -solid '#8fa79a'
helpers=()
if [ -n "${PERRY_LAB_COMPOSITE:-}" ]; then
    openbox > "$lab/openbox.log" 2>&1 &
    helpers+=($!)
    xcompmgr > "$lab/xcompmgr.log" 2>&1 &
    helpers+=($!)
    sleep 1
fi
primary=
failed=()
viewable() {
    local id
    for id in $(xwininfo -root -tree 2>/dev/null | grep -E '"Perry": \("perry" "Perry"\)  [0-9]{3,}x' | awk '{print $1}'); do
        xwininfo -id "$id" 2>/dev/null | grep -q "Map State: IsViewable" && return 0
    done
    return 1
}
capture() {
    local name=$1 file=$shots/$1.png previous= current
    for _ in $(seq 1 120); do
        viewable && break
        sleep 0.5
    done
    viewable || { failed+=("$name: no viewable Perry window after 60 s"); import -window root "$file"; return; }
    for _ in $(seq 1 30); do
        sleep 1
        import -window root "$file"
        current=$(md5sum < "$file")
        [ "$current" = "$previous" ] && break
        previous=$current
    done
    [ "$current" = "$previous" ] || failed+=("$name: the frame never settled")
    if [ "$(identify -format '%k' "$file")" -le 1 ] && [[ $name != *resting* ]]; then
        failed+=("$name: one flat color")
    fi
}
for name in "$@"; do
    echo "== $name" >> "$lab/perry.log"
    if [ -n "$primary" ]; then
        kill "$primary" 2>/dev/null
        wait "$primary" 2>/dev/null
    fi
    "$lab/perry" --perry-ui-fixture "$name" >> "$lab/perry.log" 2>&1 &
    primary=$!
    capture "$name"
    echo "shot $name"
done
kill "$primary" "${helpers[@]}" "$xvfb" 2>/dev/null
wait 2>/dev/null
grep -E "^== |perry:|panic" "$lab/perry.log" | grep -v "pointer_moved" | tail -80
if [ ${#failed[@]} -gt 0 ]; then
    printf 'capture failed: %s\n' "${failed[@]}"
    exit 1
fi
