#!/bin/bash
set -euo pipefail

# Usage: test-on-mini.sh                 every suite
#        test-on-mini.sh --quick [ref]   only what changed since ref (default HEAD, so uncommitted work)
#        test-on-mini.sh <command>...    one command on the mini
REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"
REMOTE_DIR="Honey/perry-test"
# Every checkout on this Mac shares one directory on the mini, so runs take turns.
LOCK=/tmp/perry-mini.lock
if [ -z "${PERRY_MINI_LOCKED:-}" ]; then
    lockf -k -s -t 0 "$LOCK" true || echo "test-on-mini: waiting for another run to finish on the mini" >&2
    PERRY_MINI_LOCKED=1 exec lockf -k "$LOCK" "$REPO_ROOT/scripts/test-on-mini.sh" "$@"
fi
REMOTE_ENV='PATH=/opt/homebrew/opt/openjdk/bin:/opt/homebrew/bin:$PATH'

host=""
for candidate in ${PERRY_MINI_HOST:-mac-mini mac-tailscale}; do
    if remote_xcode="$(ssh -o BatchMode=yes -o ConnectTimeout=5 "$candidate" 'xcodebuild -version | sed -n 1p' 2>/dev/null)"; then
        host="$candidate"
        break
    fi
done
[ -n "$host" ] || { echo "test-on-mini: the Mac mini is unreachable over ssh (tried mac-mini, mac-tailscale)" >&2; exit 2; }

local_xcode="$(xcodebuild -version | sed -n 1p)"
if [ "$local_xcode" != "$remote_xcode" ]; then
    echo "test-on-mini: the mini has $remote_xcode but this Mac builds with $local_xcode; update the mini's Xcode first" >&2
    exit 2
fi
ssh "$host" "$REMOTE_ENV java -version >/dev/null 2>&1" \
    || { echo "test-on-mini: the mini has no java for the TLA+ check; run: ssh $host /opt/homebrew/bin/brew install openjdk" >&2; exit 2; }

echo "== sync to $host:$REMOTE_DIR =="
excludes=(--exclude /desktop/target/)
if [ "$#" -eq 0 ] || [ "$1" = --quick ]; then
    excludes+=(--exclude=/{desktop,docs,launch,website,vendor,.audit,.devin,.github/assets}/)
fi
# Compare content, not dates: another checkout has other dates, and a new date means a rebuild.
rsync -rlpz --checksum --delete \
    --exclude build/ --exclude .git/ --exclude .build/ --exclude DerivedData/ --exclude .swiftpm/ \
    "${excludes[@]}" --exclude node_modules/ --exclude .DS_Store --exclude 'Config/*.local.xcconfig' \
    ./ "$host:$REMOTE_DIR/"

status=0
run=(scripts/test-all.sh)
if [ "${1:-}" = --quick ]; then
    base="${2:-HEAD}"
    # The mini gets no .git, so the changed files are worked out here.
    changed="$({ git diff --name-only "$base" && git ls-files --others --exclude-standard; } | sort -u)" || exit 2
    run+=(quick)
    while IFS= read -r file; do [ -z "$file" ] || run+=("$file"); done <<< "$changed"
elif [ "$#" -gt 0 ]; then
    ssh "$host" "cd $REMOTE_DIR && $REMOTE_ENV $(printf '%q ' "$@")" || status=$?
    exit "$status"
fi
ssh "$host" "cd $REMOTE_DIR && $REMOTE_ENV $(printf '%q ' "${run[@]}")" || status=$?
mkdir -p build/evidence
rsync -az --delete "$host:$REMOTE_DIR/build/evidence/tests/" build/evidence/mini-tests/ || true
echo "test-on-mini: logs copied to build/evidence/mini-tests/"
exit "$status"
