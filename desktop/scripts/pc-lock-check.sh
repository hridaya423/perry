#!/usr/bin/env bash
# Usage: pc-lock-check.sh <pc-run.sh> [hold seconds, default 560]. Runs on the PC (WSL or Git Bash) against a private temp lock.
set -u
src=${1:?usage: pc-lock-check.sh <pc-run.sh> [hold seconds]}
hold=${2:-560}
dir=$(mktemp -d)
cat > "$dir/holder.sh" <<HOLD
lock=$dir/lock; root=$dir; system=\$(uname -s); tmp_cap_mb=999999
disk_guard() { :; }
reap() { :; }
$(sed -n '/^age() {/,/^}/p;/^started() {/,/^}/p;/^holder_is_dead() {/,/^}/p;/^break_dead_lock() {/,/^}/p;/^acquire_lock() {/,/^}/p;/^release_lock() {/,/^}/p' "$src")
run=\$1; tmp_root=$dir/tmp-\$1
acquire_lock
echo "\$(date +%s) \$1 took the lock"
sleep \$2
HOLD
now() { date +%s; }
log() { echo "$(date +%H:%M:%S) $*"; }
bash "$dir/holder.sh" A "$hold" > "$dir/A.log" 2>&1 &
A=$!
sleep 4
log "A took: $(cat "$dir/A.log" | tr '\n' ' ')"
for child in $(ps -ef | awk -v p=$A '$3 == p && $0 !~ /sleep/ { print $2 }'); do kill "$child"; done
touch -d '-1 hour' "$dir/lock/heartbeat" "$dir/lock"
log "A heartbeat loop stopped; heartbeat age $(( $(now) - $(stat -c %Y "$dir/lock/heartbeat") )) s"
start=$(now)
bash "$dir/holder.sh" B 1 > "$dir/B.log" 2>&1 &
B=$!
(for t in 120 300 470; do sleep $(( t - ($(now) - start) )); log "after ${t} s: A alive=$(kill -0 $A 2>/dev/null && echo yes || echo no), B waiting=$(kill -0 $B 2>/dev/null && echo yes || echo no), heartbeat age $(( $(now) - $(stat -c %Y "$dir/lock/heartbeat" 2>/dev/null || now) )) s"; done) &
wait "$B"
took=$(grep -o '^[0-9]*' "$dir/B.log" | head -1)
log "B log: $(tr '\n' ' ' < "$dir/B.log")"
log "B waited $((took - start)) s behind live A (A alive until $(cat "$dir/A.log" | tail -1))"
wait "$A"
bash "$dir/holder.sh" C 600 > "$dir/C.log" 2>&1 &
C=$!
sleep 4
kids=$(ps -ef | awk -v p=$C '$3 == p { print $2 }')
kill -9 "$C"
log "C ($C) killed with -9; lock left: $(ls "$dir/lock" | tr '\n' ' ') pid=$(cat "$dir/lock/pid")"
start=$(now)
bash "$dir/holder.sh" D 1 > "$dir/D.log" 2>&1
log "D log: $(tr '\n' ' ' < "$dir/D.log")"
log "D took over after $(( $(grep -o '^[0-9]*' "$dir/D.log" | tail -1) - start )) s"
kill $kids 2>/dev/null
log "leftovers: $(ls "$dir" | tr '\n' ' ')"
rm -rf "$dir"
