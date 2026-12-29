#!/bin/sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "${SCRIPT_DIR}/.." && pwd)"
OUTPUT_DIR="${PERRY_RELEASE_METADATA_DIR:-${REPO_ROOT}/release}"
SBOM_PATH="${PERRY_SBOM_PATH:-${OUTPUT_DIR}/sbom.cdx.json}"
LICENSES_PATH="${PERRY_THIRD_PARTY_LICENSES_PATH:-${OUTPUT_DIR}/third-party-licenses.json}"
SPARKLE_LOCK_FILE="${PERRY_SPARKLE_LOCK:-${SCRIPT_DIR}/sparkle.lock}"
XCODEGEN_LOCK_FILE="${PERRY_XCODEGEN_LOCK:-${SCRIPT_DIR}/xcodegen.lock}"
PYTHON_BIN="$(command -v python3 || true)"

die() {
  echo "release metadata: $*" >&2
  exit 1
}

usage() {
  echo "usage: $0 [--check|--write]" >&2
}

MODE="check"
case "${1:-}" in
  "") ;;
  --check) MODE="check" ;;
  --write) MODE="write" ;;
  --help|-h)
    usage
    exit 0
    ;;
  *)
    usage
    die "unknown option: $1"
    ;;
esac

[ "$#" -le 1 ] || die "expected at most one option"
[ -n "${PYTHON_BIN}" ] || die "python3 is required"
[ -f "${SPARKLE_LOCK_FILE}" ] || die "Sparkle lock not found: ${SPARKLE_LOCK_FILE}"
[ -f "${XCODEGEN_LOCK_FILE}" ] || die "XcodeGen lock not found: ${XCODEGEN_LOCK_FILE}"

PERRY_XCODEGEN_LOCK="${XCODEGEN_LOCK_FILE}" "${SCRIPT_DIR}/fetch-xcodegen.sh" --check-lock >/dev/null

command -v swift >/dev/null 2>&1 || die "swift is required"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/perry-release-metadata.XXXXXX")"
trap 'rm -rf "${TMP}"' EXIT

set --
for package in PerryCore PerryRuntimes PerryOverlay PerryGuide; do
  swift package show-dependencies \
    --package-path "${REPO_ROOT}/Packages/${package}" \
    --format json > "${TMP}/${package}.json" &
  set -- "$@" "$!"
done
failed=0
for pid do
  wait "${pid}" || failed=1
done
[ "${failed}" -eq 0 ] || die "could not read a Swift package graph"

if [ "${MODE}" = "write" ]; then
  mkdir -p "${OUTPUT_DIR}"
  "${PYTHON_BIN}" "${SCRIPT_DIR}/release_metadata.py" \
    --repo-root "${REPO_ROOT}" \
    --sparkle-lock "${SPARKLE_LOCK_FILE}" \
    --xcodegen-lock "${XCODEGEN_LOCK_FILE}" \
    --sbom-path "${SBOM_PATH}" \
    --licenses-path "${LICENSES_PATH}" \
    --graph "${TMP}/PerryCore.json" \
    --graph "${TMP}/PerryRuntimes.json" \
    --graph "${TMP}/PerryOverlay.json" \
    --graph "${TMP}/PerryGuide.json"
  exit 0
fi

GENERATED_DIR="${TMP}/generated"
mkdir -p "${GENERATED_DIR}"
"${PYTHON_BIN}" "${SCRIPT_DIR}/release_metadata.py" \
  --repo-root "${REPO_ROOT}" \
  --sparkle-lock "${SPARKLE_LOCK_FILE}" \
  --xcodegen-lock "${XCODEGEN_LOCK_FILE}" \
  --sbom-path "${GENERATED_DIR}/sbom.cdx.json" \
  --licenses-path "${GENERATED_DIR}/third-party-licenses.json" \
  --graph "${TMP}/PerryCore.json" \
  --graph "${TMP}/PerryRuntimes.json" \
  --graph "${TMP}/PerryOverlay.json" \
  --graph "${TMP}/PerryGuide.json" >/dev/null

[ -f "${SBOM_PATH}" ] || die "missing generated SBOM: ${SBOM_PATH}"
[ -f "${LICENSES_PATH}" ] || die "missing license inventory: ${LICENSES_PATH}"
cmp -s "${GENERATED_DIR}/sbom.cdx.json" "${SBOM_PATH}" || die "SBOM is stale; run ${SCRIPT_DIR}/generate-release-metadata.sh --write"
cmp -s "${GENERATED_DIR}/third-party-licenses.json" "${LICENSES_PATH}" || die "license inventory is stale; run ${SCRIPT_DIR}/generate-release-metadata.sh --write"
echo "release metadata verified: ${SBOM_PATH}, ${LICENSES_PATH}"
