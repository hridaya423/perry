#!/bin/bash
# Moving-target latency bench on the Mac mini. See docs/plans/2026-12-21-sub-50ms-design.md.
#
#   scripts/test-on-mini.sh scripts/lab/moving-target-bench.sh [options]
#
# Two paths share the fixture, the report and the output layout. Pick one; the script refuses options
# that belong to the other instead of ignoring them.
#
# Control path (default): the signed Cua tool route, one tool call per decision.
#   --configs LIST     comma list of attended-overlay, attended-driver, unattended; runs alternate
#                      through it, reversing every other round (default attended-overlay)
#   --loop MODE        chain: click, then detect in the click's returned view (default)
#                      observe: screen.observe before every click
#   --matched-control  run the fixture exactly as --reaction does (540 pt wide at x=250, device colours,
#                      id strip drawn) so the signed path and the reaction path see the same screen.
#                      The control detector never reads the strip. Default off: the old 800 pt fixture
#
# Reaction path (--reaction): PerryReactionEngine watches the fixture window, decides on the newest
# frame and posts the click itself, with no tool call or returned image in the loop.
#   --reaction         select this path
#   --gaps LIST        comma list of down-to-up gaps in ms, 1-100 (default 8); runs alternate through
#                      it, reversing every other round, and each gap is its own config, reaction-gap<N>
#   --matcher NAME     blob: the production PerryPixelPatterns.uniqueBlob (default)
#                      raw: the bench's own raw-pixel finder, an independent cross-check
#   --primer-ms N      mouse-move primer settle before the down, 0 to 50 (default: the engine's own, 12).
#                      Changes the config name to reaction-gap<N>-primer<M>. Experiment knob; --gaps is
#                      still the down-to-up gap
#   Needs no experimental driver, and refuses TEST_RUNNER_PERRY_MT_EXPERIMENTAL_SHA256 and the
#   control-only options. Every target is read from pixels; the fixture draws a frame id strip so a
#   click is tied to the frame it was decided on.
#
# Either path:
#   --label NAME       names this build in the report (default current-perry)
#   --runs N           fresh fixture per run (default 10)
#   --seconds N        seconds per run (default 60)
#   --seed N|random    first target sequence seed; a round shares one seed across configs. random
#                      makes the fixture seed itself from OS entropy, so no one can predict the
#                      targets; the value lands only in the fixture log (default 1, reaction: random)
#   --decoys N         extra non-target squares per frame (default 0)
#   --decoy-set NAME   classic (default) or hard: near-magenta squares that fool a loose colour test.
#                      hard is reaction-only; the control detector would click them
#   --pause MIN-MAX    random blank gap in ms after each hit, e.g. 200-900 (default 0-0)
#   --gate             exit 1 unless the path's gate passes.
#                      control:  the report's --gate (p50 <= 50 ms, p95 <= 100 ms, accuracy >= 99.5%)
#                      reaction: the report's --reaction-gate (see build/reaction-scoring.md: at least
#                                10 runs per config of 60 s, one refresh added to every latency)
#   --baseline-json F --baseline-key LABEL:CONFIG   add the 10x goal verdict against an earlier report.json
#
# Everything lands in a fresh build/moving-target/<time>-<label>/ that is never reused or deleted.
# meta.json records the mode, and the script checks it against the mode it asked for.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../.." && pwd -P)"
cd "$REPO_ROOT"
if [ "$(scutil --get LocalHostName 2>/dev/null)" != "Hridyas-mini" ] && [ -z "${CI:-}" ]; then
    echo "moving-target-bench: run this on the Mac mini: scripts/test-on-mini.sh scripts/lab/moving-target-bench.sh" >&2
    exit 2
fi

fail() { echo "moving-target-bench: $*" >&2; exit 2; }

mode=control
label=current-perry runs=10 seconds=60 decoys=0 pause=0-0 decoy_set=classic
configs=attended-overlay loop=chain gaps=8 matcher=blob seed=""
configs_set=0 loop_set=0 gaps_set=0 matcher_set=0 matched=0 primer=""
gate=0 baseline_json="" baseline_key=""
need() { [ "$#" -ge 2 ] || fail "$1 needs a value"; }
while [ "$#" -gt 0 ]; do
    case "$1" in
        --reaction) mode=reaction; shift ;;
        --matched-control) matched=1; shift ;;
        --label) need "$@"; label=$2; shift 2 ;;
        --runs) need "$@"; runs=$2; shift 2 ;;
        --seconds) need "$@"; seconds=$2; shift 2 ;;
        --configs) need "$@"; configs=$2; configs_set=1; shift 2 ;;
        --loop) need "$@"; loop=$2; loop_set=1; shift 2 ;;
        --gaps) need "$@"; gaps=$2; gaps_set=1; shift 2 ;;
        --primer-ms) need "$@"; primer=$2; shift 2 ;;
        --matcher) need "$@"; matcher=$2; matcher_set=1; shift 2 ;;
        --seed) need "$@"; seed=$2; shift 2 ;;
        --decoys) need "$@"; decoys=$2; shift 2 ;;
        --decoy-set) need "$@"; decoy_set=$2; shift 2 ;;
        --pause) need "$@"; pause=$2; shift 2 ;;
        --gate) gate=1; shift ;;
        --baseline-json) need "$@"; baseline_json=$2; shift 2 ;;
        --baseline-key) need "$@"; baseline_key=$2; shift 2 ;;
        *) fail "unknown option $1 (see the header of this script)" ;;
    esac
done

if [ "$mode" = reaction ]; then
    [ "$configs_set" = 0 ] || fail "--configs is a control-path option; the reaction path takes --gaps"
    [ "$loop_set" = 0 ] || fail "--loop is a control-path option; the reaction path has no tool call to chain or observe"
    [ -z "${TEST_RUNNER_PERRY_MT_EXPERIMENTAL_SHA256:-}" ] \
        || fail "TEST_RUNNER_PERRY_MT_EXPERIMENTAL_SHA256 is set, but --reaction does not use the experimental driver; unset it"
    [ "$matched" = 0 ] || fail "--matched-control is a control-path option; --reaction always runs the matched fixture"
    [ -n "$seed" ] || seed=random
else
    [ -z "$primer" ] || fail "--primer-ms is a reaction-path option; add --reaction"
    [ "$gaps_set" = 0 ] || fail "--gaps is a reaction-path option; add --reaction"
    [ "$matcher_set" = 0 ] || fail "--matcher is a reaction-path option; add --reaction"
    [ "$decoy_set" != hard ] || fail "--decoy-set hard is a reaction-path option; the control detector would click the decoys"
    [ -n "$seed" ] || seed=1
fi
# Keys the other path owns must not arrive from the caller's environment either.
if [ "$mode" = reaction ]; then foreign=(TEST_RUNNER_PERRY_MT_CONFIGS TEST_RUNNER_PERRY_MT_LOOP)
else foreign=(TEST_RUNNER_PERRY_MT_GAPS TEST_RUNNER_PERRY_MT_MATCHER TEST_RUNNER_PERRY_MT_PRIMER); fi
[ "$mode" = control ] || foreign+=(TEST_RUNNER_PERRY_MT_MATCHED)
for key in "${foreign[@]}"; do
    [ -z "${!key:-}" ] || fail "$key is set in the environment but does not apply to the $mode path; unset it"
done

[[ $label =~ ^[A-Za-z0-9._-]{1,48}$ ]] || fail "--label may use letters, digits, . _ - (48 max)"
for number in "$runs" "$seconds" "$decoys"; do
    [[ $number =~ ^[0-9]+$ ]] || fail "--runs, --seconds and --decoys take whole numbers"
done
[[ $seed =~ ^[0-9]+$ || $seed == random ]] || fail "--seed takes a whole number or random"
[[ $decoy_set == classic || $decoy_set == hard ]] || fail "--decoy-set is classic or hard"
[ "$decoy_set" = classic ] || [ "$decoys" -ge 1 ] || fail "--decoy-set hard draws nothing without --decoys N (N >= 1)"
[[ $pause =~ ^[0-9]+-[0-9]+$ ]] || fail "--pause is MIN-MAX in ms"
if [ "$mode" = control ]; then
    [[ $configs =~ ^(attended-overlay|attended-driver|unattended)(,(attended-overlay|attended-driver|unattended))*$ ]] \
        || fail "--configs takes attended-overlay, attended-driver, unattended"
    [[ $loop == chain || $loop == observe ]] || fail "--loop is chain or observe"
else
    [[ $gaps =~ ^[0-9]+(,[0-9]+)*$ ]] || fail "--gaps is a comma list of whole milliseconds"
    seen=","
    for gap in ${gaps//,/ }; do
        [ "$gap" -ge 1 ] && [ "$gap" -le 100 ] || fail "--gaps takes 1 to 100 ms, not $gap"
        case "$seen" in *",$gap,"*) fail "--gaps repeats $gap" ;; esac
        seen="$seen$gap,"
    done
    [[ $matcher == blob || $matcher == raw ]] || fail "--matcher is blob or raw"
    [ -z "$primer" ] || { [[ $primer =~ ^[0-9]+$ ]] && [ "$primer" -le 50 ]; } || fail "--primer-ms takes 0 to 50"
fi
if [ -n "$baseline_json" ]; then
    [ -f "$baseline_json" ] || fail "no baseline report at $baseline_json"
fi

mkdir -p build/moving-target
out="$REPO_ROOT/build/moving-target/$(date +%Y%m%dT%H%M%S)-$label"
mkdir "$out"
fixture="$(scripts/lab/moving-target-fixture/build.sh "$out/PerryMovingTarget.app" | tail -1)"

# The bench test compiles against the reaction engine in every mode, so both must be in the project.
regenerate=0
for needle in MovingTargetBenchTests PerryReactionEngine; do
    grep -q "$needle" Perry.xcodeproj/project.pbxproj 2>/dev/null || regenerate=1
done
if [ "$regenerate" = 1 ]; then
    xcodegen="$(command -v xcodegen || echo build/tools/xcodegen/bin/xcodegen)"
    echo "== generating Perry.xcodeproj: it does not list the bench test and the reaction engine yet =="
    "$xcodegen" generate --spec project.yml
fi

export TEST_RUNNER_PERRY_MT=1
export TEST_RUNNER_PERRY_MT_MODE="$mode"
export TEST_RUNNER_PERRY_MT_HOST="$(scutil --get LocalHostName 2>/dev/null || echo unknown)"
export TEST_RUNNER_PERRY_MT_FIXTURE="$fixture"
export TEST_RUNNER_PERRY_MT_OUT="$out/data"
export TEST_RUNNER_PERRY_MT_LABEL="$label"
export TEST_RUNNER_PERRY_MT_RUNS="$runs"
export TEST_RUNNER_PERRY_MT_SECONDS="$seconds"
export TEST_RUNNER_PERRY_MT_SEED="$seed"
export TEST_RUNNER_PERRY_MT_DECOYS="$decoys"
export TEST_RUNNER_PERRY_MT_DECOYSET="$decoy_set"
export TEST_RUNNER_PERRY_MT_PAUSE="$pause"
if [ "$mode" = reaction ]; then
    export TEST_RUNNER_PERRY_MT_GAPS="$gaps"
    export TEST_RUNNER_PERRY_MT_MATCHER="$matcher"
    [ -z "$primer" ] || export TEST_RUNNER_PERRY_MT_PRIMER="$primer"
    only=(-only-testing:PerryTests/MovingTargetBenchTests/testMovingTargetReaction)
    shape="gaps=$gaps matcher=$matcher primer=${primer:-default}"
else
    export TEST_RUNNER_PERRY_MT_MATCHED="$matched"
    export TEST_RUNNER_PERRY_MT_CONFIGS="$configs"
    export TEST_RUNNER_PERRY_MT_LOOP="$loop"
    only=(-only-testing:PerryTests/MovingTargetBenchTests/testMovingTargetLatency
          -only-testing:PerryTests/MovingTargetBenchTests/testMovingTargetLatencyExperimentalPush)
    shape="configs=$configs loop=$loop matched-control=$matched"
fi

echo "== $label: mode=$mode $runs runs x ${seconds}s, $shape, seed=$seed, decoys=$decoys/$decoy_set, pause=$pause, out=$out =="
status=0
xcodebuild test -project Perry.xcodeproj -scheme Perry -configuration Debug \
    -derivedDataPath build/debug-p1 -destination 'platform=macOS,arch=arm64' \
    "${only[@]}" > "$out/xcodebuild.log" 2>&1 || status=$?

if [ ! -f "$out/data/meta.json" ]; then
    echo "moving-target-bench: the test wrote no results (exit $status). Tail of $out/xcodebuild.log:" >&2
    tail -25 "$out/xcodebuild.log" >&2
    [ "$status" -ne 0 ] && exit "$status"
    exit 1
fi

# The test records which path it measured. A skip, a stale build or a renamed test must not pass for the
# path that was asked for.
python3 -I - "$out/data/meta.json" "$mode" "$label" "$runs" "$gaps" "$matched" "$primer" <<'PY' || exit 3
import json, sys
meta_path, mode, label, runs, gaps, matched, primer = sys.argv[1:8]
meta = json.load(open(meta_path))
problems = []
if meta.get("mode") != mode:
    problems.append(f"meta.json says mode={meta.get('mode')!r}, this run asked for {mode!r}")
if meta.get("label") != label:
    problems.append(f"meta.json says label={meta.get('label')!r}, expected {label!r}")
if len(meta.get("runs", [])) != int(runs):
    problems.append(f"meta.json lists {len(meta.get('runs', []))} runs, expected {runs}")
if mode == "reaction":
    expected = {f"reaction-gap{g}" + (f"-primer{primer}" if primer else "") for g in gaps.split(",")}
    if set(meta.get("configs", [])) != expected or {r.get("config") for r in meta.get("runs", [])} - expected:
        problems.append(f"configs {meta.get('configs')} do not match the requested gaps {sorted(expected)}")
    policy = meta.get("reaction", {}).get("policy", {})
    if bool(primer) != bool(policy.get("primer_explicit")) or (primer and policy.get("primer_settle_ms") != float(primer)):
        problems.append(f"meta.json primer {policy.get('primer_settle_ms')!r} (explicit={policy.get('primer_explicit')!r}) does not match --primer-ms {primer or 'unset'}")
    if meta.get("reaction", {}).get("engine") != "PerryReactionEngine":
        problems.append("meta.json does not name the PerryReactionEngine")
    if "ScreenWorkerHandle.armReaction" not in meta.get("reaction", {}).get("route", ""):
        problems.append("meta.json does not record the ScreenWorkerService.armReaction route; the engine may have been armed directly")
else:
    if meta.get("reaction"):
        problems.append("a control run carries reaction metadata")
    if bool(meta.get("matched_control")) != (matched == "1"):
        problems.append(f"meta.json says matched_control={meta.get('matched_control')!r}, this run asked for {matched == '1'}")
if problems:
    print("moving-target-bench: wrong mode or shape: " + "; ".join(problems), file=sys.stderr)
    sys.exit(1)
PY

score() {
    local data=$1 stem=$2
    local report=(python3 -I scripts/lab/moving-target-report.py "$data" --json "$out/$stem.json")
    if [ "$gate" = 1 ]; then
        if [ "$mode" = reaction ]; then report+=(--reaction-gate); else report+=(--gate); fi
    fi
    [ -n "$baseline_json" ] && report+=(--baseline-json "$baseline_json")
    [ -n "$baseline_key" ] && report+=(--baseline-key "$baseline_key")
    "${report[@]}" | tee "$out/$stem.txt"
}

scored=0
score "$out/data" report || scored=$?
if [ "$mode" = control ] && [ -n "${TEST_RUNNER_PERRY_MT_EXPERIMENTAL_SHA256:-}" ]; then
    echo "== experimental driver =="
    if [ -f "$out/data-experimental/meta.json" ]; then
        score "$out/data-experimental" report-experimental || { code=$?; [ "$scored" -ne 0 ] || scored=$code; }
    else
        echo "moving-target-bench: the experimental driver produced no results in $out/data-experimental" >&2
        [ "$scored" -ne 0 ] || scored=1
    fi
fi
echo "moving-target-bench: $mode results on $(scutil --get LocalHostName):$out (xcodebuild exit $status)"
[ "$status" -eq 0 ] || echo "moving-target-bench: the test run failed validity checks; see $out/xcodebuild.log" >&2
[ "$status" -eq 0 ] && exit "$scored"
exit "$status"
