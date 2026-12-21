#!/bin/sh
# Opt-in development build of trycua/cua cua-driver with `experimental-realtime`.
# Writes only under build/cua-experimental. See cua-experimental-realtime.md.
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "${SCRIPT_DIR}/../.." && pwd)"

REPO_URL="https://github.com/trycua/cua"
REV="ee4129a045dc7adcfa74ccd992173576047c0bfb"
FEATURE="experimental-realtime"
TOOLCHAIN="1.97.1"
UNSANDBOXED="apple-cf apple-metal screencapturekit platform-macos cua-driver"
TARGET_CAP_KB=8388608
MIN_FREE_KB=$(( ${PERRY_CUA_MIN_FREE_GB:-6} * 1048576 ))
FLOOR_KB=2097152

ROOT="${REPO_ROOT}/build/cua-experimental"
SRC="${ROOT}/src"
TARGET_DIR="${ROOT}/target"
PATCH_FILE="${SCRIPT_DIR}/cua-experimental-realtime.patch"
TIMING_PATCH_FILE="${SCRIPT_DIR}/cua-experimental-timing.patch"
PATCH="${PERRY_CUA_PATCH:-0}"
TIMING="${PERRY_CUA_TIMING:-0}"
if [ "${TIMING}" = 1 ]; then OUT="${ROOT}/out-timing"; else OUT="${ROOT}/out"; fi
RUST_DIR="${SRC}/libs/cua-driver/rust"
BLAZE="${HOME}/.cargo/bin/blaze"
CARGO="${HOME}/.cargo/bin/cargo"
BUILDER="${PERRY_CUA_BUILDER:-blaze}"
JOBS="${PERRY_CUA_JOBS:-4}"
IDENTITY="${PERRY_CUA_SIGN_IDENTITY:--}"
MINI="${PERRY_CUA_MINI_HOST:-mac-mini}"

die() { echo "cua-experimental: $*" >&2; exit 1; }
sha() { shasum -a 256 "$1" | awk '{print $1}'; }
case "${PERRY_CUA_COLD:-0}" in
  0) ;;
  1)
    [ "$PATCH$TIMING" = 00 ] || die "cold builds require the standalone patch"
    OUT="${ROOT}/out-cold"
    PATCH_FILE="${SCRIPT_DIR}/cua-experimental-cold.patch"
    PATCH=1 ;;
  *) die "PERRY_CUA_COLD must be 0 or 1" ;;
esac
UNSIGNED="${OUT}/cua-driver.unsigned"
SIGNED="${OUT}/cua-driver"
case "${MINI}" in *[!A-Za-z0-9._-]*|"") die "bad PERRY_CUA_MINI_HOST" ;; esac
case "${PATCH}" in 0|1) ;; *) die "PERRY_CUA_PATCH must be 0 or 1" ;; esac
case "${TIMING}" in 0|1) ;; *) die "PERRY_CUA_TIMING must be 0 or 1" ;; esac
case "${PERRY_CUA_MIN_FREE_GB:-6}" in *[!0-9]*|""|0|1|2) die "PERRY_CUA_MIN_FREE_GB must be 3 or more" ;; esac
case "${JOBS}" in *[!0-9]*|""|0) die "bad PERRY_CUA_JOBS" ;; esac

fetch() {
  mkdir -p "${SRC}"
  if [ ! -d "${SRC}/.git" ]; then
    [ -z "$(ls -A "${SRC}")" ] || die "${SRC} is not an empty or owned checkout; remove it yourself"
    git -C "${SRC}" init -q
    git -C "${SRC}" remote add origin "${REPO_URL}"
  fi
  [ "$(git -C "${SRC}" remote get-url origin)" = "${REPO_URL}" ] || die "unexpected origin in ${SRC}"
  clean
  git -C "${SRC}" sparse-checkout set --cone libs/cua-driver libs/cua libs/images
  git -C "${SRC}" fetch -q --depth 1 --filter=blob:none origin "${REV}"
  git -C "${SRC}" checkout -q FETCH_HEAD
  [ "$(git -C "${SRC}" rev-parse HEAD)" = "${REV}" ] || die "fetched revision differs from pin"
  grep -q "^${FEATURE} = \[\]" "${RUST_DIR}/crates/cua-driver/Cargo.toml" || die "${FEATURE} missing at pin"
}

# Refuse a checkout with edits: the script never discards changes it did not make.
clean() {
  [ -z "$(git -C "${SRC}" status --porcelain)" ] \
    || die "${SRC} has edits; inspect them with git -C ${SRC} status and remove them yourself"
}

# Undo only what this run applied; set by unsandbox and patch_source.
SANDBOX_APPLIED=0
PATCH_APPLIED=0
TIMING_APPLIED=0
restore() {
  if [ "${TIMING_APPLIED}" = 1 ]; then
    git -C "${SRC}" apply --reverse "${TIMING_PATCH_FILE}" && TIMING_APPLIED=0
  fi
  if [ "${SANDBOX_APPLIED}" = 1 ]; then
    git -C "${SRC}" checkout -q -- libs/cua-driver/rust/Cargo.toml && SANDBOX_APPLIED=0
  fi
  if [ "${PATCH_APPLIED}" = 1 ]; then
    git -C "${SRC}" apply --reverse "${PATCH_FILE}" && PATCH_APPLIED=0
  fi
}

# Opt-in lab patch, see cua-experimental-realtime.md. Applied only for the build.
patch_source() {
  git -C "${SRC}" apply --check "${PATCH_FILE}" || die "patch does not apply at ${REV}"
  git -C "${SRC}" apply "${PATCH_FILE}"
  PATCH_APPLIED=1
}

# Opt-in route and primer timing marks, off at runtime unless
# CUA_DRIVER_ROUTE_TIMING_LOG names a file. Built into out-timing, never out.
timing_patch_source() {
  git -C "${SRC}" apply --check "${TIMING_PATCH_FILE}" || die "timing patch does not apply at ${REV}"
  git -C "${SRC}" apply "${TIMING_PATCH_FILE}"
  TIMING_APPLIED=1
}

# blaze sandboxes build scripts; these ones run swift/xcodebuild, which cannot nest.
unsandbox() {
  SANDBOX_APPLIED=1
  printf '\n[workspace.metadata.blaze.sandbox]\nunsandboxed-build-scripts = [' >> "${RUST_DIR}/Cargo.toml"
  for crate in ${UNSANDBOXED}; do printf '"%s", ' "${crate}" >> "${RUST_DIR}/Cargo.toml"; done
  printf ']\n' >> "${RUST_DIR}/Cargo.toml"
}

build() {
  [ "$(git -C "${SRC}" rev-parse HEAD 2>/dev/null)" = "${REV}" ] || die "run fetch first"
  free="$(df -k "${ROOT}" | awk 'NR==2 {print $4}')"
  [ "${free}" -ge "${MIN_FREE_KB}" ] || die "need $((MIN_FREE_KB / 1048576)) GB free (incremental rebuilds can lower it with PERRY_CUA_MIN_FREE_GB, minimum 3)"
  clean
  trap restore EXIT
  trap 'exit 130' INT TERM HUP
  if [ "${PATCH}" = 1 ]; then patch_source; patch_sha="$(sha "${PATCH_FILE}")"; else patch_sha=none; fi
  if [ "${TIMING}" = 1 ]; then timing_patch_source; timing_sha="$(sha "${TIMING_PATCH_FILE}")"; else timing_sha=none; fi
  case "${BUILDER}" in
    blaze)
      [ -x "${BLAZE}" ] || die "blaze missing at ${BLAZE}"
      unsandbox
      built="${TARGET_DIR}/release/cua-driver"
      set -- "${BLAZE}" build
      tool="$("${BLAZE}" --version); toolchain $(basename "$("${BLAZE}" toolchain --path)")" ;;
    cargo)
      [ -x "${CARGO}" ] || die "cargo missing at ${CARGO}"
      rustup toolchain list | grep -q "^${TOOLCHAIN}-" || die "toolchain ${TOOLCHAIN} not installed; this script installs nothing"
      built="${TARGET_DIR}/cargo/release/cua-driver"
      set -- "${CARGO}" build --jobs "${JOBS}"
      tool="$(RUSTUP_TOOLCHAIN="${TOOLCHAIN}" "${CARGO}" --version); $(RUSTUP_TOOLCHAIN="${TOOLCHAIN}" rustc --version)" ;;
    *) die "PERRY_CUA_BUILDER must be blaze or cargo" ;;
  esac
  mkdir -p "${TARGET_DIR}" "${OUT}" "${ROOT}/cargo-home"
  rm -f "${UNSIGNED}" "${SIGNED}" "${OUT}/manifest.env"
  (
    cd "${RUST_DIR}"
    export CARGO_HOME="${ROOT}/cargo-home" CUA_DRIVER_GIT_SHA="${REV}" \
      RUSTFLAGS="--remap-path-prefix=${SRC}=/cua --remap-path-prefix=${ROOT}/cargo-home=/cargo"
    if [ "${BUILDER}" = cargo ]; then
      export RUSTUP_TOOLCHAIN="${TOOLCHAIN}" CARGO_TARGET_DIR="${TARGET_DIR}/cargo"
    else
      export CARGO_TARGET_DIR="${TARGET_DIR}"
    fi
    exec "$@" --release --locked -p cua-driver --features "${FEATURE}"
  ) > "${ROOT}/build.log" 2>&1 &
  pid=$!
  while kill -0 "${pid}" 2>/dev/null; do
    if [ "$(du -sk "${TARGET_DIR}" | awk '{print $1}')" -gt "${TARGET_CAP_KB}" ] \
      || [ "$(df -k "${ROOT}" | awk 'NR==2 {print $4}')" -lt "${FLOOR_KB}" ]; then
      pkill -P "${pid}" 2>/dev/null || true
      kill "${pid}" 2>/dev/null || true
      die "target over $((TARGET_CAP_KB / 1048576)) GB or disk under 2 GB free; stopped"
    fi
    sleep 10
  done
  wait "${pid}" || { tail -20 "${ROOT}/build.log" >&2; die "build failed; full log in ${ROOT}/build.log"; }
  cp "${built}" "${UNSIGNED}"
  [ "$(lipo -archs "${UNSIGNED}")" = arm64 ] || die "not a thin arm64 binary"
  printf 'builder=%s\nbuilder_version=%s\npatch_sha256=%s\ntiming_patch_sha256=%s\n' "${BUILDER}" "${tool}" "${patch_sha}" "${timing_sha}" > "${OUT}/builder.env"
  restore
  trap - EXIT
  [ -z "$(git -C "${SRC}" status --porcelain)" ] || die "checkout not restored"
}

sign() {
  [ -f "${UNSIGNED}" ] || die "run build first"
  cp "${UNSIGNED}" "${SIGNED}"
  if [ "${IDENTITY}" = "-" ]; then stamp=--timestamp=none; else stamp=--timestamp; fi
  codesign --force --sign "${IDENTITY}" --identifier cua-driver --options runtime "${stamp}" \
    --entitlements "${RUST_DIR}/scripts/CuaDriver.entitlements" "${SIGNED}"
  codesign --verify --strict "${SIGNED}"
}

check() {
  [ -f "${SIGNED}" ] || die "run sign first"
  strings -a "${SIGNED}" | grep -q 'ai.cua/stream removed; send a complete action batch' \
    || die "not a ${FEATURE} build"
  ! strings -a "${SIGNED}" | grep -q 'ai.cua/push requires the experimental-realtime feature' \
    || die "default-build push refusal present"
  codesign --verify --strict "${SIGNED}"
  if [ "${TIMING}" = 1 ]; then
    strings -a "${SIGNED}" | grep -q 'CUA_DRIVER_ROUTE_TIMING_LOG' || die "timing marks missing"
  else
    ! strings -a "${SIGNED}" | grep -q 'CUA_DRIVER_ROUTE_TIMING_LOG' || die "unexpected timing marks"
  fi
}

digest() {
  check
  {
    echo "source=${REPO_URL}"
    echo "revision=${REV}"
    echo "version=$(tr -d '[:space:]' < "${RUST_DIR}/VERSION")"
    echo "features=${FEATURE}"
    cat "${OUT}/builder.env"
    echo "unsigned_sha256=$(sha "${UNSIGNED}")"
    echo "signed_sha256=$(sha "${SIGNED}")"
    echo "identity=${IDENTITY}"
    echo "binary=${SIGNED}"
  } | tee "${OUT}/manifest.env"
}

# Static checks and --version only: no MCP session, no GUI, no permissions.
validate_mini() {
  check
  want="$(sha "${SIGNED}")"
  dir="$(ssh -o BatchMode=yes "${MINI}" 'mktemp -d "$HOME/Honey/cua-exp.XXXXXX"')"
  case "${dir}" in
    /Users/*/Honey/cua-exp.[A-Za-z0-9][A-Za-z0-9][A-Za-z0-9][A-Za-z0-9][A-Za-z0-9][A-Za-z0-9]) ;;
    *) die "unexpected remote directory" ;;
  esac
  case "${dir}" in *[!A-Za-z0-9._/-]*) die "unexpected remote directory" ;; esac
  scp -q "${SIGNED}" "${MINI}:${dir}/cua-driver"
  status=0
  ssh -o BatchMode=yes "${MINI}" "sh -s ${dir} ${want}" <<'REMOTE' || status=$?
set -eu
cd "$1"
[ "$(shasum -a 256 cua-driver | awk '{print $1}')" = "$2" ]
codesign --verify --strict cua-driver
strings -a cua-driver | grep -q 'ai.cua/stream removed; send a complete action batch'
! strings -a cua-driver | grep -q 'ai.cua/push requires the experimental-realtime feature'
./cua-driver --version
REMOTE
  ssh -o BatchMode=yes "${MINI}" "rm -f ${dir}/cua-driver; rmdir ${dir}"
  [ "${status}" -eq 0 ] || die "mini validation failed"
  echo "mini ok ${want}"
}

case "${1:-}" in
  fetch) fetch ;;
  build) build ;;
  sign) sign ;;
  check) check ;;
  digest) digest ;;
  validate-mini) validate_mini ;;
  all) fetch; build; sign; digest ;;
  *) echo "usage: $0 fetch|build|sign|check|digest|validate-mini|all" >&2; exit 2 ;;
esac
