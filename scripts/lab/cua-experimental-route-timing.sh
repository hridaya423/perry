#!/bin/bash
# Route and primer ground truth on the Mac mini, from the Perry test host that holds the grants.
# Runs MovingTargetBenchTests/testMovingTargetRouteTiming with build/cua-experimental/out-timing/cua-driver,
# named by --sha256. See build/route-command.md for the full command.
#
#   scripts/test-on-mini.sh scripts/lab/cua-experimental-route-timing.sh --sha256 <signed_sha256> [--runs N] [--seconds N]
#                                                                         [--configs LIST] [--label NAME] [--seed N]
#
# Output lands in a fresh build/moving-target/<time>-<label>/data-route-timing/ with, per run, the fixture log,
# the harness log and run-NN.route-timing.jsonl written by the driver. The report joins them.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../.." && pwd -P)"
cd "$REPO_ROOT"
if [ "$(scutil --get LocalHostName 2>/dev/null)" != "Hridyas-mini" ] && [ -z "${CI:-}" ]; then
    echo "cua-experimental-route-timing: run this on the Mac mini: scripts/test-on-mini.sh scripts/lab/cua-experimental-route-timing.sh ..." >&2
    exit 2
fi
fail() { echo "cua-experimental-route-timing: $*" >&2; exit 2; }
need() { [ "$#" -ge 2 ] || fail "$1 needs a value"; }

sha="" label=route-timing runs=1 seconds=20 configs=attended-overlay seed=1
while [ "$#" -gt 0 ]; do
    case "$1" in
        --sha256) need "$@"; sha=$2; shift 2 ;;
        --label) need "$@"; label=$2; shift 2 ;;
        --runs) need "$@"; runs=$2; shift 2 ;;
        --seconds) need "$@"; seconds=$2; shift 2 ;;
        --configs) need "$@"; configs=$2; shift 2 ;;
        --seed) need "$@"; seed=$2; shift 2 ;;
        *) fail "unknown option $1" ;;
    esac
done
[[ $sha =~ ^[0-9a-fA-F]{64}$ ]] || fail "--sha256 takes the signed_sha256 of out-timing/manifest.env"
[[ $label =~ ^[A-Za-z0-9._-]{1,48}$ ]] || fail "--label may use letters, digits, . _ - (48 max)"
[[ $runs =~ ^[0-9]+$ && $seconds =~ ^[0-9]+$ && $seed =~ ^[0-9]+$ ]] || fail "--runs, --seconds and --seed take whole numbers"
[[ $configs =~ ^(attended-overlay|attended-driver|unattended)(,(attended-overlay|attended-driver|unattended))*$ ]] \
    || fail "--configs takes attended-overlay, attended-driver, unattended"
driver=build/cua-experimental/out-timing/cua-driver
[ -f "$driver" ] || fail "no $driver on this Mac; copy it first (see build/route-command.md)"
for key in TEST_RUNNER_PERRY_MT_EXPERIMENTAL_SHA256 TEST_RUNNER_PERRY_MT_GAPS TEST_RUNNER_PERRY_MT_MATCHER; do
    [ -z "${!key:-}" ] || fail "$key is set in the environment; unset it"
done

mkdir -p build/moving-target
out="$REPO_ROOT/build/moving-target/$(date +%Y%m%dT%H%M%S)-$label"
mkdir "$out"
fixture="$(scripts/lab/moving-target-fixture/build.sh "$out/PerryMovingTarget.app" | tail -1)"

export TEST_RUNNER_PERRY_MT=1
export TEST_RUNNER_PERRY_MT_MODE=control
export TEST_RUNNER_PERRY_MT_HOST="$(scutil --get LocalHostName 2>/dev/null || echo unknown)"
export TEST_RUNNER_PERRY_MT_FIXTURE="$fixture"
export TEST_RUNNER_PERRY_MT_OUT="$out/data"
export TEST_RUNNER_PERRY_MT_LABEL="$label"
export TEST_RUNNER_PERRY_MT_RUNS="$runs"
export TEST_RUNNER_PERRY_MT_SECONDS="$seconds"
export TEST_RUNNER_PERRY_MT_SEED="$seed"
export TEST_RUNNER_PERRY_MT_CONFIGS="$configs"
export TEST_RUNNER_PERRY_MT_LOOP=chain
export TEST_RUNNER_PERRY_MT_ROUTE_TIMING_SHA256="$(printf %s "$sha" | tr 'A-F' 'a-f')"

echo "== route timing: $runs runs x ${seconds}s, configs=$configs, out=$out/data-route-timing =="
status=0
xcodebuild test -project Perry.xcodeproj -scheme Perry -configuration Debug \
    -derivedDataPath build/debug-p1 -destination 'platform=macOS,arch=arm64' \
    -only-testing:PerryTests/MovingTargetBenchTests/testMovingTargetRouteTiming > "$out/xcodebuild.log" 2>&1 || status=$?

data="$out/data-route-timing"
if [ ! -f "$data/meta.json" ]; then
    echo "cua-experimental-route-timing: the test wrote no results (exit $status). Tail of $out/xcodebuild.log:" >&2
    tail -25 "$out/xcodebuild.log" >&2
    exit "${status/#0/1}"
fi
report_status=0
python3 -I scripts/lab/cua-experimental-route-timing-report.py "$data" --json "$out/route-timing-report.json" \
    > "$out/route-timing-report.txt" || report_status=$?
cat "$out/route-timing-report.txt"
echo "cua-experimental-route-timing: results on $(scutil --get LocalHostName):$out (xcodebuild exit $status, report exit $report_status)"
[ "$report_status" -eq 0 ] || echo "cua-experimental-route-timing: the timing report failed or found no driver clicks" >&2
[ "$status" -eq 0 ] || exit "$status"
exit "$report_status"
