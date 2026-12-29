#!/bin/bash
# Usage: test-all.sh [all|checks|packages|app]
#        test-all.sh quick <changed file>...
set -uo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"
if [ "$(scutil --get LocalHostName 2>/dev/null)" != "Hridyas-mini" ] && [ -z "${CI:-}" ]; then
    echo "test-all: tests run on the Mac mini; use scripts/test-on-mini.sh" >&2
    exit 2
fi
ALL_PACKAGES="PerryCore PerryBrain PerryGuide PerryOverlay PerryRuntimes"
WORKERS="${PERRY_TEST_WORKERS:-4}"
PROJECT=(-project Perry.xcodeproj -scheme Perry -configuration Debug)
DERIVED_DATA=build/debug-p1
XCODE=(-derivedDataPath "$DERIVED_DATA" -destination 'platform=macOS,arch=arm64')
LANE="${1:-all}"
[ "$#" -eq 0 ] || shift
LOGS="build/evidence/tests"

checks=0 packages="" app=0 app_classes=""
case "$LANE" in
all) checks=1 packages="$ALL_PACKAGES" app=1 ;;
checks) checks=1 ;;
packages) packages="$ALL_PACKAGES" ;;
app) app=1 ;;
quick)
    checks=1 full_app=0
    for file in "$@"; do
        case "$file" in
        *.md | docs/* | website/* | launch/* | release/* | desktop/* | verification/*) ;;
        Packages/*/Tests/*) package="${file#Packages/}" packages="$packages ${package%%/*}" ;;
        Packages/PerryCore/*) packages="$packages PerryCore PerryBrain PerryRuntimes PerryGuide" full_app=1 ;;
        Packages/PerryOverlay/*) packages="$packages PerryOverlay PerryGuide" full_app=1 ;;
        Packages/PerryRuntimes/*) packages="$packages PerryRuntimes PerryGuide" full_app=1 ;;
        Packages/PerryBrain/*) packages="$packages PerryBrain" full_app=1 ;;
        Packages/PerryGuide/*) packages="$packages PerryGuide" full_app=1 ;;
        AppTests/*)
            classes="$(sed -nE 's/^(@MainActor )?(final )?class ([A-Za-z0-9_]+) *: *XCTestCase.*/\3/p' "$file" 2>/dev/null)"
            # A helper file, or a deleted one, can affect any class.
            if [ -n "$classes" ]; then app_classes="$app_classes $classes"; else full_app=1; fi
            ;;
        scripts/test-*) packages="$ALL_PACKAGES" full_app=1 ;;
        scripts/* | .claude/* | .github/*) ;;
        *) full_app=1 ;;
        esac
    done
    packages="$(printf '%s\n' $packages | sort -u | tr '\n' ' ')"
    if [ "$full_app" = 1 ]; then app=1 app_classes=""; elif [ -n "$app_classes" ]; then app=1; fi
    echo "test-all: quick: checks; packages: ${packages:-none}; app: $([ "$app" = 1 ] && echo "${app_classes:-everything}" || echo none)"
    ;;
*)
    echo "test-all: unknown lane $LANE" >&2
    exit 2
    ;;
esac

# Each SwiftPM build would otherwise use all ten cores while up to four others and Xcode run.
package_flags=(--disable-index-store)
if [ "$app" = 1 ] || [ "$(wc -w <<< "$packages")" -gt 1 ]; then
    package_flags+=(--jobs 2)
fi

case "$LANE" in all | quick) rm -rf "$LOGS" ;; esac
mkdir -p "$LOGS"
rm -f "$LOGS"/*.failed "$LOGS"/*.summary

# Every suite counts as failed until it passes, so a run that can't write (a full disk) is never green.
expect() { touch "$LOGS/$1.failed" || { echo "test-all: can't write to $LOGS" >&2; exit 2; }; }

# Each suite writes its own summary, so suites that run at the same time don't mix their lines.
run() {
    local name="$1" started=$SECONDS
    shift
    if "$@" > "$LOGS/$name.log" 2>&1; then
        { echo "== $name ($((SECONDS - started))s) =="; grep -E "Executed [0-9]+ tests?|^ok |^CHANGED |^app-tests: " "$LOGS/$name.log" | tail -3; } > "$LOGS/$name.summary"
        [ ! -s "$LOGS/$name.summary" ] || rm -f "$LOGS/$name.failed"
    else
        { echo "== $name ($((SECONDS - started))s) FAILED =="; grep -E "error: -\[|error:|Executed [0-9]+ tests?|^CHANGED |^app-tests: |^failed: " "$LOGS/$name.log" | tail -20; } > "$LOGS/$name.summary"
    fi
    cat "$LOGS/$name.summary"
}

# Keychain access fails over SSH (-25308), so off CI the PerryGuide bundle runs in the login session.
guide_in_login_session() {
    local pkg="$REPO_ROOT/Packages/PerryGuide" out="$REPO_ROOT/$LOGS/PerryGuide.xctest.log"
    local code="$REPO_ROOT/$LOGS/PerryGuide.exit" label="dev.perry.test.guide.$$.$(date +%s)"
    local rc=1 deadline=$((SECONDS + 900))
    swift build --build-tests "${package_flags[@]}" --package-path "$pkg" || return 1
    rm -f "$code" "$out"
    launchctl submit -l "$label" -o "$out" -e "$out" -- /bin/sh -c \
        'cd "$1" && /usr/bin/xcrun xctest "$1/.build/debug/PerryGuideTests.xctest"; echo $? > "$2"' \
        sh "$pkg" "$code" || return 1
    while [ ! -s "$code" ] && [ "$SECONDS" -lt "$deadline" ]; do sleep 0.2; done
    launchctl remove "$label" >/dev/null 2>&1
    cat "$out" 2>/dev/null
    if [ ! -s "$code" ]; then
        echo "error: PerryGuide login-session run timed out after 900s" >&2
    elif [ "$(cat "$code")" != "0" ]; then
        echo "error: PerryGuide xctest exited $(cat "$code")" >&2
    elif ! grep -qE "Executed [1-9][0-9]* tests?, with 0 failures" "$out"; then
        echo "error: PerryGuide xctest reported no passing run" >&2
    else
        rc=0
    fi
    return $rc
}

# xcodebuild test-without-building with a result bundle, printing why anything failed: parallel runs only say which.
xcode_test() {
    local result="build/$1.xcresult" rc=0 source=("${PROJECT[@]}") plan
    shift
    plan="$DERIVED_DATA/Build/Products/Perry_macosx$(xcrun --sdk macosx --show-sdk-version)-arm64.xctestrun"
    if [[ -f "$plan" && "$plan" -nt "$LOGS/app-build-start" ]]; then source=(-xctestrun "$plan"); fi
    rm -rf "$result"
    # Xcode's summary can split a buffered test line in half and hide its duration from the budget check.
    NSUnbufferedIO=YES xcodebuild test-without-building "${source[@]}" "${XCODE[@]}" \
        -enableCodeCoverage NO -resultBundlePath "$result" \
        -test-timeouts-enabled YES -default-test-execution-time-allowance 60 "$@" || rc=$?
    [ "$rc" = 0 ] || xcrun xcresulttool get test-results summary --path "$result" |
        python3 -c 'import json,sys
for f in json.load(sys.stdin)["testFailures"]: print("failed:", f["targetName"], f["testName"], f["failureText"])'
    # A result bundle is tens of megabytes and the mini has little disk left, so only failures keep theirs.
    [ "$rc" != 0 ] || rm -rf "$result"
    return $rc
}

app_tests() {
    local only=() class generator="${PERRY_XCODEGEN_ROOT:-build/tools/xcodegen}/bin/xcodegen"
    if [ -x "$generator" ]; then
        scripts/fetch-xcodegen.sh --check || return 1
    else
        generator=xcodegen
        . scripts/xcodegen.lock
        if [ "$(xcodegen --version)" != "Version: $XCODEGEN_VERSION" ]; then
            echo "app-tests: install XcodeGen $XCODEGEN_VERSION with scripts/fetch-xcodegen.sh --fetch" >&2
            return 1
        fi
    fi
    "$generator" generate --spec project.yml || return 1
    for class in $app_classes; do only+=("-only-testing:PerryTests/$class"); done
    [ "${#only[@]}" -gt 0 ] || only=(-only-testing:PerryTests)
    local started=$SECONDS rc=0
    touch "$LOGS/app-build-start" || return 1
    xcodebuild build-for-testing "${PROJECT[@]}" "${XCODE[@]}" COMPILER_INDEX_STORE_ENABLE=NO || return 1
    echo "app-tests: built in $((SECONDS - started))s"
    started=$SECONDS
    xcode_test PerryTests "${only[@]}" \
        -parallel-testing-enabled YES -parallel-testing-worker-count "$WORKERS" || rc=1
    echo "app-tests: tested in $((SECONDS - started))s with $WORKERS workers"
    return $rc
}

# Neighbours make a test slower than it is, so one that ran over is run again alone and judged on that.
rerun_alone() {
    local suite="$1" test tests=()
    shift
    if [ "$suite" = PerryTests ]; then
        for test in "$@"; do tests+=("-only-testing:PerryTests/${test/.//}"); done
        xcode_test PerryTestsRerun "${tests[@]}" -parallel-testing-enabled NO
    else
        for test in "$@"; do tests+=(--filter "${test/.//}\$"); done
        swift test --skip-build --disable-index-store --package-path "Packages/$suite" "${tests[@]}"
    fi
}

check_budget() {
    local over="$LOGS/over.txt" suite failed reruns=()
    rm -f "$over"
    python3 scripts/test-budget.py --over "$over" "$@" && return 0
    [ -s "$over" ] || return 1
    for failed in "$LOGS"/*.failed; do
        if [ "$failed" != "$LOGS/test-budget.failed" ]; then
            echo "test-budget: timing unconfirmed because a suite failed. Retry after fixing the failure."
            return 0
        fi
    done
    echo "== running the slow ones again, alone =="
    mkdir -p "$LOGS/rerun"
    for suite in $(cut -d' ' -f1 "$over" | sort -u); do
        rerun_alone "$suite" $(awk -v s="$suite" '$1 == s { print $2 }' "$over") > "$LOGS/rerun/$suite.log" 2>&1 ||
            { grep -E "error:|^failed: " "$LOGS/rerun/$suite.log" | tail -10; return 1; }
        reruns+=("$LOGS/rerun/$suite.log")
    done
    python3 scripts/test-budget.py "${reruns[@]}"
}

lane_packages() {
    local package
    for package in $packages; do
        if [ "$package" = PerryGuide ] && [ -z "${CI:-}" ]; then
            run "$package" guide_in_login_session &
        else
            run "$package" swift test "${package_flags[@]}" --package-path "Packages/$package" &
        fi
    done
    wait
}

[ "$checks" = 0 ] || expect agent-run-controls
for package in $packages; do expect "$package"; done
[ "$app" = 0 ] || expect PerryTests
[ -z "${packages// /}" ] && [ "$app" = 0 ] || expect test-budget

started=$SECONDS
[ "$checks" = 0 ] || run agent-run-controls verification/agent-run-controls/check.sh &
[ -z "${packages// /}" ] || lane_packages &
[ "$app" = 0 ] || run PerryTests app_tests &
wait

timed=()
for package in $packages; do timed+=("$LOGS/$package.log"); done
[ "$app" = 0 ] || timed+=("$LOGS/PerryTests.log")
if [ "${#timed[@]}" -gt 0 ]; then
    check_budget "${timed[@]}" && rm -f "$LOGS/test-budget.failed"
fi

failed="$(cd "$LOGS" && ls *.failed 2>/dev/null | sed 's/\.failed$//' | tr '\n' ' ')"
if [ -n "$failed" ]; then
    echo "test-all: failed after $((SECONDS - started))s: $failed(logs in $LOGS)" >&2
    exit 1
fi
echo "test-all: all green in $((SECONDS - started))s (logs in $LOGS)"
