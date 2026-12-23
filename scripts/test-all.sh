#!/bin/bash
set -uo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"
if [ "$(scutil --get LocalHostName 2>/dev/null)" != "Hridyas-mini" ] && [ -z "${CI:-}" ]; then
    echo "test-all: tests run on the Mac mini; use scripts/test-on-mini.sh" >&2
    exit 2
fi
# "checks", "packages" and "app" are independent, so without a lane all three run at the same time.
LANE="${1:-all}"
LOGS="build/evidence/tests"
[ "$LANE" != all ] || rm -rf "$LOGS"
mkdir -p "$LOGS"
if [ "$LANE" = all ]; then
    lanes=() status=0
    for lane in checks packages app; do "$0" "$lane" & lanes+=($!); done
    for lane in "${lanes[@]}"; do wait "$lane" || status=1; done
    exit "$status"
fi
failed=()

run() {
    local name="$1"
    shift
    echo "== $name =="
    if "$@" > "$LOGS/$name.log" 2>&1; then
        grep -E "Executed [0-9]+ tests|^ok |^CHANGED " "$LOGS/$name.log" | tail -3
    else
        grep -E "error: -\[|error:|Executed [0-9]+ tests|^CHANGED " "$LOGS/$name.log" | tail -12
        failed+=("$name")
    fi
}

if [ "$LANE" = checks ]; then
run agent-run-controls verification/agent-run-controls/check.sh
fi
if [ "$LANE" = packages ]; then
# Keychain access fails over SSH (-25308), so off CI the PerryGuide bundle runs in the login session.
guide_in_login_session() {
    local pkg="$REPO_ROOT/Packages/PerryGuide" out="$REPO_ROOT/$LOGS/PerryGuide.xctest.log"
    local code="$REPO_ROOT/$LOGS/PerryGuide.exit" label="dev.perry.test.guide.$$.$(date +%s)"
    local rc=1 waited=0 limit=900
    swift build --build-tests --package-path "$pkg" || return 1
    rm -f "$code" "$out"
    launchctl submit -l "$label" -o "$out" -e "$out" -- /bin/sh -c \
        'cd "$1" && /usr/bin/xcrun xctest "$1/.build/debug/PerryGuideTests.xctest"; echo $? > "$2"' \
        sh "$pkg" "$code" || return 1
    while [ ! -s "$code" ] && [ "$waited" -lt "$limit" ]; do
        sleep 2
        waited=$((waited + 2))
    done
    launchctl remove "$label" >/dev/null 2>&1
    cat "$out" 2>/dev/null
    if [ ! -s "$code" ]; then
        echo "error: PerryGuide login-session run timed out after ${limit}s" >&2
    elif [ "$(cat "$code")" != "0" ]; then
        echo "error: PerryGuide xctest exited $(cat "$code")" >&2
    elif ! grep -qE "Executed [1-9][0-9]* tests?, with 0 failures" "$out"; then
        echo "error: PerryGuide xctest reported no passing run" >&2
    else
        rc=0
    fi
    return $rc
}

for pkg in PerryCore PerryBrain PerryGuide PerryOverlay PerryRuntimes; do
    if [ "$pkg" = PerryGuide ] && [ -z "${CI:-}" ]; then
        run "$pkg" guide_in_login_session
    else
        run "$pkg" swift test --package-path "Packages/$pkg"
    fi
done
fi
if [ "$LANE" = app ]; then
run PerryTests xcodebuild test -project Perry.xcodeproj -scheme Perry -configuration Debug \
    -derivedDataPath build/debug-p1 -destination 'platform=macOS,arch=arm64' -only-testing:PerryTests
fi

if [ "${#failed[@]}" -gt 0 ]; then
    echo "test-all: failed: ${failed[*]} (logs in $LOGS)" >&2
    exit 1
fi
echo "test-all: all green (logs in $LOGS)"
