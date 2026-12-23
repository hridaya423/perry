#!/usr/bin/env bash
# Live overlay check in WSL: X11 (Xvfb + xcompmgr + openbox) and wlroots layer-shell (headless sway).
# Usage: overlay-live.sh <out-dir> [x11|sway|evidence|all], in WSL after a shared
# test-on-pc.sh run built the perry-overlay examples. Needs xvfb openbox xcompmgr
# x11-apps x11-utils xdotool imagemagick sway grim (installed 2026-11-12).
set -u
out=$1
what=${2:-all}
mkdir -p "$out"
bin=${OVERLAY_BIN:-$(ls -td "$HOME"/perry-desktop/target-crate/debug/examples "$HOME"/perry-desktop/target/debug/examples 2>/dev/null | head -1)}
work=$HOME/overlay-live/work
rm -rf "$work"; mkdir -p "$work"
cp "$bin/overlay_live" "$work/" || { echo "no binaries"; exit 1; }
cp "$bin/overlay_evidence" "$work/" 2> /dev/null
log() { echo "== $*"; }

cpu_ticks() { awk '{ print $14 + $15 }' "/proc/$1/stat"; }

send() {
    local before
    before=$(grep -c '^ready' "$work/live.out" 2>/dev/null || true)
    echo "$1" >&3
    for _ in $(seq 200); do
        [ "$(grep -c '^ready' "$work/live.out" || true)" -gt "$before" ] && return 0
        sleep 0.05
    done
    echo "timeout waiting for: $1"
}

start_live() {
    rm -f "$work/in"; mkfifo "$work/in"
    "$work/overlay_live" < "$work/in" > "$work/live.out" 2> "$work/live.err" &
    live=$!
    exec 3> "$work/in"
    for _ in $(seq 100); do grep -q '^backend' "$work/live.out" && break; sleep 0.1; done
    cat "$work/live.out"
}

stop_live() {
    echo quit >&3
    exec 3>&-
    wait $live 2>/dev/null
    tail -1 "$work/live.out"
    cat "$work/live.err" | tail -5
}

x11() {
    local display=:117 home
    home=$(mktemp -d); mkdir -m 700 "$home/runtime"
    export DISPLAY=$display XDG_SESSION_TYPE=x11 XDG_RUNTIME_DIR=$home/runtime
    unset WAYLAND_DISPLAY
    Xvfb $display -screen 0 1920x1080x24 -nolisten tcp +extension Composite > "$work/xvfb.log" 2>&1 &
    xvfb=$!
    for _ in $(seq 100); do xprop -root > /dev/null 2>&1 && break; sleep 0.1; done
    xsetroot -solid '#d6dbe3' 2> /dev/null || true
    openbox > /dev/null 2>&1 &
    wm=$!
    xcompmgr > "$work/xcompmgr.log" 2>&1 &
    comp=$!
    sleep 1
    stdbuf -oL xev -geometry 1000x560+260+260 > "$work/xev.log" 2>&1 &
    xev=$!
    sleep 1.5
    target=$(xdotool search --name "Event Tester" | head -1)
    log "x11: test window $target ($(xwininfo -id "$target" | grep -E 'Absolute|Width|Height' | tr -s ' ' | tr '\n' ' '))"
    start_live
    shot() { import -window root "$out/x11-$1.png"; }
    crop() { convert "$out/x11-$1.png" -crop "$2" +repage -filter point -resize 400% "$out/x11-$1-zoom.png"; }
    send "eyes resting"; sleep 0.3; shot eyes-tab-resting; crop eyes-tab-resting 300x40+810+0
    for mood in listening working needs_you asleep; do
        send "eyes $mood"; sleep 0.6; shot "eyes-tab-$mood"; crop "eyes-tab-$mood" 300x40+810+0
    done
    send "eyes resting"; send "hover on"; sleep 0.6; shot eyes-tab-hover; crop eyes-tab-hover 300x40+810+0
    send "hover off"
    send "tab off"; send "eyes resting"; sleep 0.6; shot eyes-mac-resting-none; crop eyes-mac-resting-none 300x40+810+0
    send "eyes listening"; sleep 0.8; shot eyes-mac-listening; crop eyes-mac-listening 300x40+810+0
    send "tab on"; send "eyes resting"
    send "pointer 760 520"; sleep 0.5; shot pointer; crop pointer 240x160+700+470
    send "ring 600 380 140 92 Dark"; sleep 0.3; shot ring; crop ring 320x260+520+300
    send "ink 1000 420 260 160 Click here"; sleep 0.3; shot ink; crop ink 380x300+940+380
    send "caption Working on your request"; sleep 0.3; shot caption; crop caption 520x200+560+440
    shot all
    log "x11: overlay windows"
    xwininfo -root -tree | grep -i "perry overlay" | sed 's/^ */   /'
    log "x11: click-through, XTest click at 670,426 inside the glow ring over the test window"
    xdotool mousemove 670 426
    sleep 0.3
    eval "$(xdotool getmouselocation --shell)"
    log "x11: pointer window $WINDOW (test window $target, its child $(xwininfo -id "$target" -children | awk '/child/ {getline; print $1; exit}'))"
    before=$(grep -c ButtonPress "$work/xev.log")
    xdotool click 1
    sleep 1.5
    after=$(grep -c ButtonPress "$work/xev.log")
    log "x11: ButtonPress events at the test window: $before before, $after after"
    grep -A2 ButtonPress "$work/xev.log" | tail -3 | sed 's/^/   /'
    xdotool mousemove 1100 500 click 1; sleep 1.5
    log "x11: second click at 1100,500 inside the ink mark: $(grep -c ButtonPress "$work/xev.log") presses"
    send clear; send "eyes working"; sleep 2
    for name in Xvfb xcompmgr; do eval "pid_$name=\$(pgrep -n $name)"; done
    a=$(cpu_ticks $live); ax=$(cpu_ticks "$pid_Xvfb"); ac=$(cpu_ticks "$pid_xcompmgr"); t0=$(date +%s.%N)
    send stats; grep '^ready stats' "$work/live.out" | tail -1 | sed 's/^/== x11: before working: /'
    sleep 60
    b=$(cpu_ticks $live); bx=$(cpu_ticks "$pid_Xvfb"); bc=$(cpu_ticks "$pid_xcompmgr"); t1=$(date +%s.%N)
    hz=$(getconf CLK_TCK)
    awk -v a=$a -v b=$b -v ax=$ax -v bx=$bx -v ac=$ac -v bc=$bc -v t0=$t0 -v t1=$t1 -v hz=$hz 'BEGIN {
        s = t1 - t0
        printf "== x11: cpu over %.1f s with the eyes working (blink and glance): overlay %.3f%% of one core (%d ticks), Xvfb %.3f%%, xcompmgr %.3f%%\n", s, (b-a)/hz/s*100, b-a, (bx-ax)/hz/s*100, (bc-ac)/hz/s*100 }'
    send stats; grep '^ready stats' "$work/live.out" | tail -1 | sed 's/^/== x11: after working: /'
    shot eyes-cpu-end; crop eyes-cpu-end 300x40+810+0
    for window in 40 60; do
        send "eyes working"; send "eyes resting"; sleep 1
        send stats; r0=$(grep '^ready stats' "$work/live.out" | tail -1)
        a=$(cpu_ticks $live); t0=$(date +%s.%N); sleep $window; b=$(cpu_ticks $live); t1=$(date +%s.%N)
        send stats; r1=$(grep '^ready stats' "$work/live.out" | tail -1)
        awk -v a=$a -v b=$b -v t0=$t0 -v t1=$t1 -v hz=$hz -v r0="$r0" -v r1="$r1" 'BEGIN {
            s = t1 - t0; split(r0, x, /renders=| render_ms=| uptime=/); split(r1, y, /renders=| render_ms=| uptime=/)
            printf "== x11: cpu over %.1f s with the eyes resting (asleep after 45 s): overlay %.3f%% of one core (%d ticks), %d frames, %.1f ms rendering\n", s, (b-a)/hz/s*100, b-a, y[2]-x[2], y[3]-x[3] }'
    done
    grep VmRSS "/proc/$live/status" | sed 's/^/== x11: overlay /'
    stop_live
    kill $xev $comp $wm $xvfb 2> /dev/null
    wait 2> /dev/null
    rm -rf "$home"
}

sway_run() {
    local home
    home=$(mktemp -d); mkdir -m 700 "$home/runtime"
    printf 'output * resolution 1920x1080 bg #d6dbe3 solid_color\ndefault_border none\n' > "$home/config"
    (
        unset DISPLAY WAYLAND_DISPLAY
        export XDG_RUNTIME_DIR=$home/runtime WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 WLR_HEADLESS_OUTPUTS=1
        sway -c "$home/config" > "$work/sway.log" 2>&1 &
        sway=$!
        for _ in $(seq 300); do ls "$XDG_RUNTIME_DIR"/wayland-? > /dev/null 2>&1 && break; sleep 0.1; done; sleep 1
        export WAYLAND_DISPLAY=$(basename "$(ls "$XDG_RUNTIME_DIR"/wayland-? | head -1)") XDG_SESSION_TYPE=wayland
        log "sway: $WAYLAND_DISPLAY"
        start_live
        send "eyes resting"; sleep 0.3; grim "$out/sway-eyes-tab-resting.png"
        send "eyes listening"; sleep 0.8; grim "$out/sway-eyes-tab-listening.png"
        send "pointer 760 520"; send "ring 600 380 140 92 Dark"; send "ink 1000 420 260 160 Click here"
        send "caption Working on your request"; sleep 0.3; grim "$out/sway-all.png"
        stop_live
        kill $sway 2> /dev/null
        wait 2> /dev/null
        tail -5 "$work/sway.log"
    )
    rm -rf "$home"
}

evidence() {
    PERRY_EVIDENCE_DIR=$out/render "$work/overlay_evidence" | tail -1
}

case $what in
x11) x11 ;;
sway) sway_run ;;
evidence) evidence ;;
all) evidence; x11; sway_run ;;
esac
log "done; files in $out"
ls "$out" | head -80
