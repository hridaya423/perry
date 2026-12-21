#!/usr/bin/env bash
# Linux port of scripts/lab/perry-drive.sh. Run inside session.sh.
# perry-drive.sh {setup|setup-deb <deb>|reset|launch [args]|open|post <json>|wait-state <python expr> [seconds]|shot <name>|pid|quit}
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=${PERRY_LAB_ROOT:-$HOME/perry-desktop/ui-lab}
target=${PERRY_LAB_TARGET:-$HOME/perry-desktop/target/${PERRY_LAB_PROFILE:-debug}}
app=${PERRY_LAB_APP:-$root/app}
run=${PERRY_LAB_RUN:-$root/run}
evidence=${PERRY_LAB_EVIDENCE:-$root/evidence}

perry_env() {
    export HOME=$run/home XDG_CONFIG_HOME=$run/config XDG_DATA_HOME=$run/data XDG_CACHE_HOME=$run/cache XDG_RUNTIME_DIR=$run/runtime
    export PERRY_LAB_CONTROL=$run/control.jsonl PERRY_LAB_STATE_LOG=$run/state.jsonl PERRY_PERFORMANCE_EVENT_LOG=$run/perf.jsonl
}

pid() { pgrep -f "^$app/perry( |$)" | head -1 || true; }

case "${1:-}" in
setup)
    mkdir -p "$app"
    for binary in perry perry-pdf-text perry-voice-helper perry-speech; do
        [ -f "$target/$binary" ] && install -m 0755 "$target/$binary" "$app/$binary"
    done
    find "$target" -maxdepth 1 -type f \( -name '*.so' -o -name '*.so.*' \) -exec cp {} "$app/" \;
    bash "$here/fetch-resources.sh" linux "$app/resources" > /dev/null
    echo "$app"
    ;;
setup-deb)
    rm -rf "$app.deb"
    dpkg-deb -x "${2:?usage: perry-drive.sh setup-deb <deb>}" "$app.deb"
    rm -rf "$app"
    mv "$app.deb/opt/perry" "$app"
    rm -rf "$app.deb"
    echo "$app"
    ;;
reset)
    rm -rf "$run"
    mkdir -p "$run/home" "$run/config/perry" "$run/config/gtk-3.0" "$run/data" "$run/cache" "$run/runtime"
    chmod 700 "$run/runtime"
    printf '[Settings]\ngtk-enable-animations=0\n' > "$run/config/gtk-3.0/settings.ini"
    if [ -z "${PERRY_LAB_FIRST_RUN:-}" ]; then
        printf '{"perry.onboarding.completed": true}\n' > "$run/config/perry/defaults.json"
    fi
    ;;
launch)
    shift
    [ -z "$(pid)" ] || "$0" quit
    perry_env
    : > "$run/state.jsonl"
    : > "$run/control.jsonl"
    "$app/perry" "$@" >> "$run/perry.log" 2>&1 &
    for _ in $(seq 1 120); do
        grep -q '"slice":"notch"\|"notch"' "$run/state.jsonl" 2>/dev/null && break
        sleep 0.25
    done
    echo "pid=$(pid)"
    ;;
open)
    perry_env
    "$app/perry" >> "$run/perry.log" 2>&1
    ;;
post)
    printf '%s\n' "${2:?usage: perry-drive.sh post <ShellEvent json>}" >> "$run/control.jsonl"
    ;;
wait-state)
    python3 "$here/lab_state.py" wait "$run/state.jsonl" "${2:?python expression over state}" "${3:-30}"
    ;;
shot)
    name=${2:?usage: perry-drive.sh shot <name>}
    mkdir -p "$evidence"
    out=$evidence/$name.png
    {
        echo "captured_at $(date +%T.%3N) perry pid $(pid)"
        for window in $(xdotool search --pid "$(pid)" 2>/dev/null); do
            xwininfo -id "$window" | awk -v id="$window" '/xwininfo:/ { name = $0 } /Map State/ { state = $3 } /Absolute upper-left X/ { x = $4 } /Absolute upper-left Y/ { y = $4 } /^ *Width/ { w = $2 } /^ *Height/ { h = $2 } END { printf "window %s %s %sx%s+%s+%s %s\n", id, state, w, h, x, y, name }'
        done
    } > "$evidence/$name.windows.txt"
    previous=
    for _ in $(seq 1 20); do
        import -window root "$out"
        sum=$(md5sum < "$out")
        [ "$sum" = "$previous" ] && break
        previous=$sum
        sleep 0.5
    done
    colors=$(identify -format %k "$out")
    echo "colors $colors" >> "$evidence/$name.windows.txt"
    echo "$out"
    if [ "$colors" -le 1 ] && [ -z "${PERRY_LAB_ALLOW_FLAT:-}" ]; then
        echo "perry-drive: $out is one flat color" >&2
        exit 3
    fi
    ;;
pid)
    pid
    ;;
quit)
    current=$(pid)
    [ -n "$current" ] || exit 0
    printf '{"type":"quit"}\n' >> "$run/control.jsonl"
    for _ in $(seq 1 40); do
        kill -0 "$current" 2>/dev/null || exit 0
        sleep 0.25
    done
    kill -9 "$current" 2>/dev/null || true
    ;;
*)
    echo "usage: perry-drive.sh {setup|setup-deb <deb>|reset|launch [args]|open|post <json>|wait-state <expr> [seconds]|shot <name>|pid|quit}" >&2
    exit 2
    ;;
esac
