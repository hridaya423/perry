#!/bin/sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "${SCRIPT_DIR}/.." && pwd)"
PROJECT="${REPO_ROOT}/Perry.xcodeproj"
DERIVED_DATA="${PERRY_DERIVED_DATA_PATH:-${REPO_ROOT}/build/release}"
XCODEGEN="${PERRY_XCODEGEN_BINARY:-${REPO_ROOT}/build/tools/xcodegen/bin/xcodegen}"

die() {
  echo "release verification: $*" >&2
  exit 1
}

[ "$(uname -s)" = "Darwin" ] || die "macOS is required"
[ "$(uname -m)" = "arm64" ] || die "Apple Silicon is required; found $(uname -m)"
[ -x "${XCODEGEN}" ] || die "pinned xcodegen is required at ${XCODEGEN}"
command -v xcodebuild >/dev/null 2>&1 || die "xcodebuild is required"
command -v lipo >/dev/null 2>&1 || die "lipo is required"

"${SCRIPT_DIR}/fetch-xcodegen.sh" --check-lock
"${SCRIPT_DIR}/fetch-xcodegen.sh" --check
"${SCRIPT_DIR}/generate-release-metadata.sh" --check
"${SCRIPT_DIR}/verify-artifact-manifest.sh" --check
"${SCRIPT_DIR}/verify-sparkle-lock.sh"
"${XCODEGEN}" generate --spec "${REPO_ROOT}/project.yml" --project "${REPO_ROOT}"

BUILD_SETTINGS="$(xcodebuild \
  -project "${PROJECT}" \
  -scheme Perry \
  -configuration Release \
  -arch arm64 \
  -derivedDataPath "${DERIVED_DATA}" \
  -showBuildSettings \
  CODE_SIGNING_ALLOWED=NO \
  CODE_SIGNING_REQUIRED=NO \
  CODE_SIGN_IDENTITY=- \
  DEVELOPMENT_TEAM= \
  DEPLOYMENT_POSTPROCESSING=YES \
  STRIP_INSTALLED_PRODUCT=YES 2>&1)"

printf '%s\n' "${BUILD_SETTINGS}" | grep -Eq '^[[:space:]]+CONFIGURATION = Release$' || die "Release configuration was not selected"
printf '%s\n' "${BUILD_SETTINGS}" | grep -Eq '^[[:space:]]+ARCHS = arm64$' || die "Release build is not arm64-only"
printf '%s\n' "${BUILD_SETTINGS}" | grep -Eq '^[[:space:]]+ONLY_ACTIVE_ARCH = NO$' || die "Release build must compile its configured architecture"
printf '%s\n' "${BUILD_SETTINGS}" | grep -Eq '^[[:space:]]+CODE_SIGNING_ALLOWED = NO$' || die "Release verification must not require signing"
printf '%s\n' "${BUILD_SETTINGS}" | grep -Eq '^[[:space:]]+DEPLOYMENT_POSTPROCESSING = YES$' || die "Release verification must post-process the distributable"
printf '%s\n' "${BUILD_SETTINGS}" | grep -Eq '^[[:space:]]+STRIP_INSTALLED_PRODUCT = YES$' || die "Release verification must measure a stripped distributable"

xcodebuild \
  -project "${PROJECT}" \
  -scheme Perry \
  -configuration Release \
  -arch arm64 \
  -derivedDataPath "${DERIVED_DATA}" \
  CODE_SIGNING_ALLOWED=NO \
  CODE_SIGNING_REQUIRED=NO \
  CODE_SIGN_IDENTITY=- \
  DEVELOPMENT_TEAM= \
  DEPLOYMENT_POSTPROCESSING=YES \
  STRIP_INSTALLED_PRODUCT=YES \
  build

APP="${DERIVED_DATA}/Build/Products/Release/Perry.app"
EXECUTABLE="${APP}/Contents/MacOS/Perry"
SPARKLE_FRAMEWORK="${APP}/Contents/Frameworks/Sparkle.framework"
PRIVACY_MANIFEST="${APP}/Contents/Resources/PrivacyInfo.xcprivacy"

[ -x "${EXECUTABLE}" ] || die "missing Release app executable: ${EXECUTABLE}"
[ "$(lipo -archs "${EXECUTABLE}")" = "arm64" ] || die "Release app executable is not arm64-only"

[ -d "${SPARKLE_FRAMEWORK}" ] || die "missing embedded Sparkle framework"
[ -f "${PRIVACY_MANIFEST}" ] || die "missing privacy manifest"
plutil -lint "${PRIVACY_MANIFEST}" >/dev/null || die "privacy manifest is invalid"
collected_count="$(plutil -extract NSPrivacyCollectedDataTypes raw "${PRIVACY_MANIFEST}" 2>/dev/null || echo -1)"
[ "${collected_count}" = "0" ] || die "privacy manifest must declare zero collected data types"
[ "$(plutil -extract NSPrivacyTracking raw "${PRIVACY_MANIFEST}")" = "false" ] \
  || die "privacy manifest must declare tracking disabled"
"${SCRIPT_DIR}/verify-sparkle-lock.sh" --package-manifest "${DERIVED_DATA}/SourcePackages/checkouts/Sparkle/Package.swift"
"${SCRIPT_DIR}/verify-bundle-contents.sh" "${APP}"

echo "verified unsigned arm64 Perry Release at ${APP}"
