#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
host=
for machine in ${PERRY_CUA_MINI_HOST:-mac-mini mac-tailscale}; do
  [[ "$machine" =~ ^[a-zA-Z0-9._-]+$ && "$machine" != -* ]] || exit 2
  if ssh -o BatchMode=yes -o ConnectTimeout=5 "$machine" true; then
    host=$machine
    break
  fi
done
[[ -n "$host" ]] || { echo "Mac mini unreachable" >&2; exit 2; }
remote=Honey/perry-test/build/cua-experimental
cd build/cua-experimental
baseline=out
previous=0
if [[ -n "${PERRY_CUA_BASELINE:-}" ]]; then
  baseline=$PERRY_CUA_BASELINE
  previous=1
fi
control=$(shasum -a 256 "$baseline/cua-driver" | awk '{print $1}')
candidate=$(shasum -a 256 out-cold/cua-driver | awk '{print $1}')
[[ "$candidate" != "$control" ]]
grep -Fxq "patch_sha256=$(shasum -a 256 ../../scripts/lab/cua-experimental-cold.patch | awk '{print $1}')" out-cold/manifest.env
for folder in out out-cold; do
  source_dir=$folder
  if [[ "$folder" == out ]]; then source_dir=$baseline; fi
  grep -Fxq "signed_sha256=$(shasum -a 256 "$source_dir/cua-driver" | awk '{print $1}')" "$source_dir/manifest.env"
  codesign --verify --strict "$source_dir/cua-driver"
  ssh "$host" "mkdir -p $remote/$folder"
  scp -q "$source_dir/cua-driver" "$host:$remote/$folder/"
done
echo "control=$control candidate=$candidate baseline=$baseline"
trace=
if [[ "${PERRY_CUA_PROFILE:-0}" == 1 ]]; then
  trace=$(ssh "$host" 'cd Honey/perry-test && mktemp "$PWD/build/cua-trace.XXXXXXXX"')
  [[ "$trace" =~ ^/[a-zA-Z0-9._/-]+/build/cua-trace\.[a-zA-Z0-9]+$ ]] || exit 2
  ssh "$host" "umask 077; set -C; : > '$trace.frames'; : > '$trace.backing'"
fi
cd ../..
status=0
PERRY_MINI_HOST="$host" scripts/test-on-mini.sh env \
  TEST_RUNNER_PERRY_COMPARE_BACKING="${PERRY_CUA_BACKING:-0}" \
  TEST_RUNNER_PERRY_COMPARE_PREVIOUS="$previous" TEST_RUNNER_PERRY_CUA_LIVE_TRACE="$trace" \
  TEST_RUNNER_PERRY_COMPARE_SAMPLED=1 TEST_RUNNER_PERRY_COLD_DRIVER_SHA="$candidate" TEST_RUNNER_PERRY_CONTROL_DRIVER_SHA="$control" \
  TEST_RUNNER_PERRY_REAL_PLAN_REPEATS="${1:-10}" \
  xcodebuild test -project Perry.xcodeproj -scheme Perry -configuration Debug \
  -derivedDataPath build/debug-p1 -destination 'platform=macOS,arch=arm64' \
  -only-testing:PerryTests/RealPlanLiveTests/testColdDriverComparison || status=$?
if [[ -n "$trace" ]]; then
  mkdir -p build/evidence/cua-cold
  scp -q "$host:$trace" build/evidence/cua-cold/last-trace.jsonl
  scp -q "$host:$trace.frames" build/evidence/cua-cold/last-frames.log
  scp -q "$host:$trace.backing" build/evidence/cua-cold/last-backing.log
  ssh "$host" "rm -f '$trace' '$trace.frames' '$trace.backing'"
fi
exit "$status"
