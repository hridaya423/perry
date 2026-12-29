#!/bin/sh
set -eu

HERE="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "${HERE}/../.." && pwd)"
TLA_VERSION="1.7.4"
TLA_URL="https://github.com/tlaplus/tlaplus/releases/download/v${TLA_VERSION}/tla2tools.jar"
TLA_SHA256="936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"
JAR="${REPO_ROOT}/build/tools/tla/${TLA_VERSION}/tla2tools.jar"
OUT="${REPO_ROOT}/build/evidence/verification/agent-run-controls"
INVARIANTS="PauseReachesLoop ReportCountsEveryAction StopIsHonest NoToolFromBeforeASteer"
KNOWN_VIOLATIONS=""

die() {
  echo "agent-run-controls: $*" >&2
  exit 2
}

command -v java >/dev/null 2>&1 || die "java is required (any JDK 11 or newer)"

if [ ! -f "${JAR}" ] || [ "$(shasum -a 256 "${JAR}" | awk '{print $1}')" != "${TLA_SHA256}" ]; then
  mkdir -p "$(dirname "${JAR}")"
  curl -fsSL "${TLA_URL}" -o "${JAR}.download"
  [ "$(shasum -a 256 "${JAR}.download" | awk '{print $1}')" = "${TLA_SHA256}" ] \
    || die "downloaded tla2tools.jar checksum mismatch"
  mv "${JAR}.download" "${JAR}"
fi

rm -rf "${OUT}"
mkdir -p "${OUT}"
cp "${HERE}/AgentRunControls.tla" "${OUT}/"

run_model() {
  (cd "${OUT}" && java -XX:+UseParallelGC -cp "${JAR}" tlc2.TLC -workers 1 \
    -metadir "${OUT}/states-$1" -config "$1.cfg" AgentRunControls.tla > "$1.out" 2>&1)
}

unexpected=0
if [ -z "${KNOWN_VIOLATIONS}" ]; then
  cp "${HERE}/AgentRunControls.cfg" "${OUT}/all.cfg"
  rules="$(awk '$1 == "INVARIANT" { print $2 }' "${OUT}/all.cfg" | paste -sd ' ' -)"
  [ "${rules}" = "${INVARIANTS}" ] || die "invariants in AgentRunControls.cfg and check.sh differ"
  if run_model all && grep -Fq "Model checking completed. No error has been found." "${OUT}/all.out"; then
    states="$(grep -Eo '[0-9,]+ distinct states found' "${OUT}/all.out" | tail -1)"
    for invariant in ${INVARIANTS}; do
      echo "ok        ${invariant}: holds (expected) ${states:+[${states}]}"
    done
    exit 0
  fi
  unexpected=1
  echo "combined check failed, checking each rule separately. See ${OUT}/all.out" >&2
fi

for invariant in ${INVARIANTS}; do
  config="${OUT}/${invariant}.cfg"
  log="${OUT}/${invariant}.out"
  sed -e '/^INVARIANT /d' "${HERE}/AgentRunControls.cfg" > "${config}"
  echo "INVARIANT ${invariant}" >> "${config}"
  run_model "${invariant}" || true
  if grep -q "Model checking completed. No error has been found." "${log}"; then
    result="holds"
  elif grep -q "Invariant ${invariant} is violated." "${log}"; then
    result="violated"
  elif grep -q "Deadlock reached." "${log}"; then
    result="deadlock"
  else
    result="error"
  fi
  case " ${KNOWN_VIOLATIONS} " in
    *" ${invariant} "*) expected="violated" ;;
    *) expected="holds" ;;
  esac
  states="$(grep -Eo '[0-9,]+ distinct states found' "${log}" | tail -1 || true)"
  if [ "${result}" = "${expected}" ]; then
    echo "ok        ${invariant}: ${result} (expected) ${states:+[${states}]}"
  else
    echo "CHANGED   ${invariant}: ${result}, expected ${expected}. See ${log}"
    unexpected=1
  fi
done

[ "${unexpected}" -eq 0 ] || exit 1
