#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$(mktemp -d "$PWD/build/plan-fixture.XXXXXXXX")
trap 'rm -rf "$root"' EXIT
profile=
if [[ "${PERRY_GATE_VOICE_ACTION:-0}" == 1 ]]; then
  export TEST_RUNNER_PERRY_VOICE_ONLY=1
  export TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS="${TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS:-30}"
fi
if [[ "${TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS:-0}" -gt 0 ]]; then
  export TEST_RUNNER_PERRY_PERFORMANCE_EVENT_LOG="$root/voice"
fi
if [[ "${1:-}" == --editor-profile ]]; then
  shift
  export TEST_RUNNER_PERRY_REAL_EDITOR_TESTS=1
  profile="$root/editor"
  export TEST_RUNNER_PERRY_PERFORMANCE_EVENT_LOG="$profile"
  set -- -only-testing:PerryTests/RealEditorInputTests/testVisualStudioCode "$@"
elif [[ "${1:-}" == --window ]]; then
  shift
  export TEST_RUNNER_PERRY_WINDOW_BENCH=1
  export TEST_RUNNER_PERRY_REAL_PLAN_REPEATS="${TEST_RUNNER_PERRY_REAL_PLAN_REPEATS:-10}"
  set -- -only-testing:PerryTests/RealPlanLiveTests/testColdWindowStages "$@"
elif [[ "${1:-}" == --observe ]]; then
  shift
  export TEST_RUNNER_PERRY_OBSERVE_BENCH=1
  export TEST_RUNNER_PERRY_REAL_PLAN_REPEATS="${TEST_RUNNER_PERRY_REAL_PLAN_REPEATS:-10}"
  set -- -only-testing:PerryTests/RealPlanLiveTests/testFirstObservationDuringModelDelay "$@"
elif [[ "${1:-}" == --text ]]; then
  shift
  export TEST_RUNNER_PERRY_TORTURE=1 TEST_RUNNER_PERRY_TORTURE_REPEATS="${TEST_RUNNER_PERRY_TORTURE_REPEATS:-20}"
  export TEST_RUNNER_PERRY_TORTURE_OUT="$root/textedit.jsonl"
  set -- -only-testing:PerryTests/DriverTortureLiveTests/testTextEditDocumentGetsTheExactTextAndSaves \
    -only-testing:PerryTests/DriverTortureLiveTests/testTextEditRepeatedBackgroundSavesPreserveSibling \
    -only-testing:PerryTests/DriverTortureLiveTests/testTextEditRepeatedSavesPreserveSibling "$@"
else
  sh scripts/lab/torture-fixture/build.sh "$root/Plan.app"
  export TEST_RUNNER_PERRY_PLAN_FIXTURE="$root/Plan.app"
  if [[ "${1:-}" == --fields ]]; then
    shift
    export TEST_RUNNER_PERRY_FIELD_TRIALS="${TEST_RUNNER_PERRY_FIELD_TRIALS:-30}"
    set -- -only-testing:PerryTests/LocalFieldPlanLiveTests -only-testing:PerryTests/VerifiedPlanCompilerTests \
      -only-testing:PerryTests/LocalPlanControlTests "$@"
  elif [[ "${1:-}" == --cross-app ]]; then
    shift
    export TEST_RUNNER_PERRY_REAL_EDITOR_TESTS=1
    set -- -only-testing:PerryTests/RealEditorInputTests -only-testing:PerryTests/CrossAppInputLiveTests "$@"
  else
    if [[ "${1:-}" == --cold-real ]]; then
      shift
      export TEST_RUNNER_PERRY_PREPARED_ACT=1
      export TEST_RUNNER_PERRY_COLD_TRIALS="${TEST_RUNNER_PERRY_COLD_TRIALS:-10}"
      export TEST_RUNNER_PERRY_REAL_PLAN_BENCH=1
      export TEST_RUNNER_PERRY_TORTURE=1 TEST_RUNNER_PERRY_TORTURE_REPEATS=3
      export TEST_RUNNER_PERRY_TORTURE_OUT="$root/textedit.jsonl"
      set -- -only-testing:PerryTests/RealPlanLiveTests \
        -only-testing:PerryTests/DriverTortureLiveTests/testTextEditDocumentGetsTheExactTextAndSaves "$@"
    fi
    set -- -only-testing:PerryTests/VerifiedPlanLiveTests -only-testing:PerryTests/VerifiedPlanTests "$@"
  fi
fi
status=0
xcodebuild test -project Perry.xcodeproj -scheme Perry -configuration Debug \
  -derivedDataPath build/debug-p1 -destination 'platform=macOS,arch=arm64' "$@" || status=$?
if [[ "$status" == 0 && -n "${TEST_RUNNER_PERRY_STREAMING_SPEECH_DIR:-}" && "${TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS:-0}" -gt 0 ]] &&
   ! grep -q '"speech.stream.accepted"' "$root/voice.markers.jsonl"; then
  echo "No streaming final was accepted during the requested speech benchmark" >&2
  status=1
fi
if [[ ( "${PERRY_GATE_EXECUTION:-0}" == 1 || "${PERRY_GATE_VOICE_ACTION:-0}" == 1 ) && ! -s "$root/voice.markers.jsonl" ]]; then
  echo "The execution latency check requires a recorded speech run" >&2
  exit 1
fi
if [[ -f "$root/voice.markers.jsonl" ]]; then
  grep -oE 'plan\.((read|prepare)_failed\.[[:alnum:]]+|scan_restarted)' "$root/voice.markers.jsonl" || true
  python3 scripts/lab/latency-report.py "$root/voice.markers.jsonl" \
    --reset-at speech.analyzer.start --pair speech.stream.predict:talk.stt.overlap --pair speech.stream.predict:speech.stream.invalidate \
    --pair talk.stt.overlap:talk.stt.agreed_click --pair talk.stt.overlap:talk.stt.quiet_after_release \
    --pair talk.stt.overlap:speech.stream.drained --pair speech.stream.drained:speech.stream.shift --pair speech.stream.shift:speech.stream.final \
    --pair talk.stt.overlap:speech.stream.final --pair talk.stt.overlap:speech.stream.accepted \
    --pair talk.stt.overlap:talk.stt.segment --pair talk.stt.overlap:talk.stt.analyzer_done \
    --pair talk.stt.overlap:talk.stt.release_replay --pair talk.stt.overlap:talk.stt.interrupted_click
  gate=(--under-ms 50)
  if [[ "${PERRY_GATE_VOICE_ACTION:-0}" == 1 ]]; then
    count=$(grep -c '"fixture.speech"' "$root/voice.markers.jsonl" || true)
    if [[ "$count" -ne "$TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS" ]]; then
      echo "Expected $TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS speech turns, recorded $count" >&2
      status=1
    fi
    gate+=(--gate-p95 fixture.speech:plan.verified)
  elif [[ "${PERRY_GATE_EXECUTION:-0}" == 1 ]]; then
    gate+=(--gate-p95 voice.transcript:plan.verified)
  fi
  python3 scripts/lab/latency-report.py "$root/voice.markers.jsonl" --require-marker fixture.speech "${gate[@]}" \
    --pair fixture.speech:voice.released --pair fixture.speech:voice.transcript \
    --pair fixture.speech:fixture.accepted --pair fixture.speech:plan.verified \
    --pair voice.last_buffer:voice.released --pair voice.released:voice.audio_end \
    --pair voice.released:voice.transcript --pair voice.last_buffer:voice.transcript \
    --pair voice.audio_end:voice.transcript --pair voice.transcript:voice.routed \
    --pair voice.transcript:voice.accepted --pair voice.accepted:voice.observed --pair voice.observed:voice.context \
    --pair voice.context:voice.saved --pair voice.saved:voice.routed \
    --pair voice.routed:plan.preflight_reused --pair voice.routed:agent.prepare --pair agent.prepare:plan.prepare --pair plan.prepare:plan.prepared \
    --pair plan.prepared:plan.begin --pair voice.routed:plan.begin --pair plan.begin:plan.perform \
    --pair plan.perform:plan.dispatched --pair plan.begin:plan.dispatched --pair plan.dispatched:fixture.accepted \
    --pair plan.dispatched:plan.pending --pair voice.released:fixture.accepted --pair voice.released:plan.verified \
    --pair voice.last_buffer:fixture.accepted --pair fixture.accepted:plan.verified \
    --pair voice.transcript:plan.verified --pair voice.last_buffer:plan.verified
fi
if [[ -n "${profile:-}" ]]; then
  python3 scripts/lab/latency-report.py "$root/editor.markers.jsonl" \
    --pair editor.insert.begin:editor.insert.dispatch --pair editor.insert.dispatch:editor.insert.verified \
    --pair editor.save.begin:editor.save.dispatch --pair editor.save.dispatch:editor.save.verified
fi
exit "$status"
