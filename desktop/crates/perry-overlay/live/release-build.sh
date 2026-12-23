#!/usr/bin/env bash
# Builds only the overlay_live example in release, in WSL, in the shared run's
# fixed source and target directories under the Linux run lock, copies the
# binary to ~/overlay-live/release and deletes the release output.
set -u
. "$HOME/.cargo/env"
root=$HOME/perry-desktop
lock=$root/lock
out=$HOME/overlay-live/release
until mkdir "$lock" 2> /dev/null; do
    echo "== waiting for $(cat "$lock/owner" 2> /dev/null)"
    sleep 10
done
echo $$ > "$lock/pid"
echo "$(date '+%Y-%m-%d %H:%M:%S') by overlay-release-build" > "$lock/owner"
touch "$lock/heartbeat"
(while [ -d "$lock" ] && kill -0 $$ 2> /dev/null; do touch "$lock/heartbeat"; sleep 15; done) &
beat=$!
trap 'kill $beat 2>/dev/null; [ "$(cat "$lock/pid" 2>/dev/null)" = $$ ] && rm -rf "$lock"' EXIT
grep -q GLOW_FADE "$root/src/crates/perry-overlay/src/ink_layer.rs" || { echo "== source tree is not this change"; exit 1; }
cd "$root/src" || exit 1
CARGO_TARGET_DIR=$root/target cargo build --release -p perry-overlay --example overlay_live 2>&1 | tail -3
status=${PIPESTATUS[0]}
mkdir -p "$out"
[ $status = 0 ] && cp "$root/target/release/examples/overlay_live" "$out/"
du -sh "$root/target/release" 2> /dev/null | sed 's/^/== release output before delete: /'
rm -rf "$root/target/release"
echo "== build exit $status; release output deleted: $([ -e "$root/target/release" ] && echo no || echo yes)"
ls -la "$out"
