#!/usr/bin/env bash
set -uo pipefail

system=${1:?usage: pc-run.sh windows|linux <dir> <run> [crate ...]}
dir=${2:?usage: pc-run.sh windows|linux <dir> <run> [crate ...]}
run=${3:?usage: pc-run.sh windows|linux <dir> <run> [crate ...]}
crate=${4:-}
bundle=$(cd "$(dirname "$0")" && pwd)
mode=$(cat "$bundle/mode" 2>/dev/null || echo shared)
min_free_gb=10
min_ssd_free_gb=20
min_build_free_gb=40
max_image_gb=140
tmp_cap_mb=4096
stale_hours=24

case $system in
windows)
    root=/d/$dir
    drive=/d
    ssd=/c/$dir
    work=$ssd
    scratch="C:\\$dir"
    ssd_free_gb=$(df -Pk /c | awk 'NR == 2 { printf "%d", $4 / 1048576 }')
    if [ "$ssd_free_gb" -lt $min_ssd_free_gb ]; then
        echo "== $system: disk: C: has $ssd_free_gb GB free, under $min_ssd_free_gb GB; building and keeping temp files on D:"
        work=$root
        scratch="D:\\$dir"
        min_free_gb=$min_build_free_gb
    fi
    image=/d/wsl/Ubuntu/ext4.vhdx
    mkdir -p "$root/cargo-home" "$work"
    export CARGO_HOME="D:\\$dir\\cargo-home"
    tmp_root=$work/tmp
    export TMP="$scratch\\tmp" TEMP="$scratch\\tmp"
    export PERRY_LIVE_TMP_WINDOWS="$scratch\\tmp"
    ;;
linux)
    root=$HOME/$dir
    drive=/mnt/d
    image=/mnt/d/wsl/Ubuntu/ext4.vhdx
    mkdir -p "$root"
    if ! mountpoint -q /mnt/perry-tmp; then
        echo "== $system: refusing to run: /mnt/perry-tmp is not mounted; test-on-pc.sh mounts it (tmpfs, 4 GB)" >&2
        exit 6
    fi
    tmp_root=/mnt/perry-tmp/$dir
    export TMPDIR=$tmp_root
    if [ ! -x "$HOME/.cargo/bin/rustup" ]; then
        curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none || exit 1
    fi
    export PATH=$HOME/.cargo/bin:$PATH
    missing=$(for package in libasound2-dev pkg-config; do dpkg-query -W -f='${Status}' "$package" 2>/dev/null | grep -q 'install ok installed' || printf ' %s' "$package"; done)
    if [ -n "$missing" ]; then
        echo "== $system: refusing to run: missing build packages; run: sudo apt-get install -y$missing" >&2
        exit 9
    fi
    ;;
*)
    echo "unknown system: $system" >&2
    exit 2
    ;;
esac
case $mode in
shared | release)
    src=$root/src
    if [ "$system" = windows ]; then
        export CARGO_TARGET_DIR=$work/target-windows
    elif [ -n "$crate" ] && [ "$mode" = shared ]; then
        export CARGO_TARGET_DIR=$root/target-crate
    else
        export CARGO_TARGET_DIR=$root/target
    fi
    ;;
private | mutate)
    src=$root/$mode
    export CARGO_TARGET_DIR=$root/target-$mode
    ;;
regen)
    src=$root/private
    export CARGO_TARGET_DIR=$root/target-private
    ;;
*)
    echo "unknown mode: $mode" >&2
    exit 2
    ;;
esac
lock=$root/lock
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=line-tables-only

disk_guard() {
    local free_gb image_gb
    free_gb=$(df -Pk "$drive" | awk 'NR == 2 { printf "%d", $4 / 1048576 }')
    image_gb=$(stat -c %s "$image" 2>/dev/null | awk '{ printf "%d", $1 / 1073741824 }')
    echo "== $system: disk: D: has $free_gb GB free (minimum $min_free_gb, temp files included), Ubuntu image ${image_gb:-?} GB (maximum $max_image_gb)"
    if [ "$free_gb" -lt $min_free_gb ]; then
        echo "== $system: refusing to run: D: has $free_gb GB free, under $min_free_gb GB. See \"Disk\" in desktop/AGENTS.md." >&2
        exit 6
    fi
    if [ -z "$image_gb" ]; then
        echo "== $system: Ubuntu image not found at $image; update pc-run.sh if it moved" >&2
    elif [ "$image_gb" -gt $max_image_gb ]; then
        echo "== $system: refusing to run: the Ubuntu image is $image_gb GB, over $max_image_gb GB. It needs compacting; see \"Disk\" in desktop/AGENTS.md." >&2
        exit 6
    fi
}

disk_guard

echo "== $system: check bundle"
(cd "$bundle" && sha256sum --quiet -c bundle.sha256) || {
    echo "== $system: bundle damaged in transfer" >&2
    exit 3
}

age() {
    echo $(($(date +%s) - $(stat -c %Y "$1" 2>/dev/null || date +%s)))
}

started() {
    sed 's/.*) //' "/proc/$1/stat" 2>/dev/null | cut -d' ' -f20
}

holder_is_dead() {
    local pid start now
    pid=$(cat "$lock/pid" 2>/dev/null)
    [ -n "$pid" ] || return 1
    kill -0 "$pid" 2>/dev/null || return 0
    start=$(cat "$lock/start" 2>/dev/null)
    now=$(started "$pid")
    [ -n "$start" ] && [ -n "$now" ] && [ "$start" != "$now" ]
}

break_dead_lock() {
    if ! mkdir "$lock.break" 2>/dev/null; then
        [ "$(age "$lock.break")" -gt 60 ] && rmdir "$lock.break" 2>/dev/null
        return
    fi
    if [ -d "$lock" ] && holder_is_dead; then
        echo "== lock $system: taking over the lock of dead run $(cat "$lock/owner" 2>/dev/null || echo unknown) (pid $(cat "$lock/pid" 2>/dev/null))"
        mv -T "$lock" "$lock.dead.$$" && rm -rf "$lock.dead.$$"
    fi
    rmdir "$lock.break"
}

reap() {
    if [ "$system" = windows ]; then
        local target_windows
        target_windows=$(cygpath -w "$CARGO_TARGET_DIR")
        powershell.exe -NoProfile -Command "Get-CimInstance Win32_Process | Where-Object { [string]\$_.ExecutablePath -like '$target_windows\\*' } | ForEach-Object { Stop-Process -Id \$_.ProcessId -Force -ErrorAction SilentlyContinue }"
    else
        pkill -KILL -f "^$CARGO_TARGET_DIR/" 2>/dev/null
    fi
    return 0
}

acquire_lock() {
    local waiting= candidate=$lock.$$
    rm -rf "$candidate"
    mkdir -p "$candidate" || {
        echo "== lock $system: cannot create $candidate" >&2
        exit 5
    }
    echo $$ > "$candidate/pid"
    started $$ > "$candidate/start"
    echo "$(date '+%Y-%m-%d %H:%M:%S') by $run" > "$candidate/owner"
    touch "$candidate/heartbeat"
    trap 'rm -rf "$lock.$$"' EXIT
    trap 'exit 130' INT TERM HUP
    until mv -T "$candidate" "$lock" 2>/dev/null; do
        if holder_is_dead; then
            break_dead_lock
            continue
        fi
        if [ -z "$waiting" ]; then
            echo "== lock $system: waiting for run started at $(cat "$lock/owner" 2>/dev/null || echo "(starting)")"
            waiting=$(date +%s)
        fi
        sleep 3
    done
    rm -rf "$tmp_root" "$root/tmp"
    mkdir -p "$tmp_root"
    (while kill -0 $$ 2>/dev/null && [ -d "$lock" ]; do
        touch "$lock/heartbeat" 2>/dev/null
        if [ "$(du -sm "$tmp_root" 2>/dev/null | cut -f1)" -gt $tmp_cap_mb ] 2>/dev/null; then
            touch "$lock/tmp-over-cap"
            reap
        fi
        sleep 15
    done) < /dev/null > /dev/null 2>&1 &
    heartbeat=$!
    trap release_lock EXIT
    trap 'exit 130' INT TERM HUP
    echo "== lock $system: held by $run${waiting:+ after waiting $(($(date +%s) - waiting)) s}"
    [ -n "$waiting" ] && disk_guard
}

release_lock() {
    kill "$heartbeat" 2>/dev/null
    rm -rf "$tmp_root"
    [ "$(cat "$lock/pid" 2>/dev/null)" = $$ ] && mv -T "$lock" "$lock.done.$$" && rm -rf "$lock.done.$$"
}

swift_tree() {
    (cd "$root" && rm -rf App AppTests Packages scripts README.md && tar -xmf "$bundle/swift.tar") || return 1
    echo "== $system: Swift sources for citations in $root ($(tar -tf "$bundle/swift.tar" | wc -l) files)"
}

prune_target() {
    local profile=$CARGO_TARGET_DIR/debug
    find "$root"/target*/debug ${ssd:+"$ssd"/target*/debug} -mindepth 1 -maxdepth 1 -name incremental -type d -exec rm -rf {} + 2>/dev/null
    find "$root"/target*/debug/deps ${ssd:+"$ssd"/target*/debug/deps} -mindepth 1 -maxdepth 1 \( -name '*.exe' -o ! -name '*.*' \) -type f -amin +$((stale_hours * 60)) > "$bundle/$system.unused" 2>/dev/null
    sed -n 's/\.exe$/.pdb/p' "$bundle/$system.unused" | cat "$bundle/$system.unused" - > "$bundle/$system.unused-files"
    unused_mb=$(xargs -r du -cm < "$bundle/$system.unused-files" 2> /dev/null | tail -1 | cut -f1)
    xargs -r rm -f < "$bundle/$system.unused-files"
    echo "== $system: deleted $(wc -l < "$bundle/$system.unused") test and tool executables no run has opened for $stale_hours h in $root/target* (${unused_mb:-0} MB with their .pdb files), and every incremental cache"
    if [ "$system" = linux ]; then
        /mnt/c/Windows/System32/wsl.exe -d Ubuntu -u root -- fstrim -v / | sed 's/^/== linux: trimmed /'
    fi
    [ -d "$profile" ] || return 0
    timeout 120 cargo metadata --format-version 1 --offline > "$bundle/$system.metadata" 2> /dev/null || return 0
    grep -o '"name":"[^"]*"' "$bundle/$system.metadata" | sed 's/^"name":"//; s/"$//; s/-/_/g' | sort -u > "$bundle/$system.names"
    (cd "$profile" && {
        for sub in deps .fingerprint build; do
            [ -d "$sub" ] && ls -1 "$sub" | sed "s|^|$sub/|"
        done
        ls -1p | grep -v / | grep -v '^\.' | grep -vE '[.](so|dll|dylib)([.][0-9.]+)?$'
    }) | awk -F/ '
        FILENAME == ARGV[1] { keep[$0]; next }
        {
            base = $NF
            if (match(base, /-[0-9a-f]{16}([.].*)?$/)) base = substr(base, 1, RSTART - 1)
            else sub(/[.][^.]*$/, "", base)
            gsub(/-/, "_", base)
            stripped = base
            sub(/^lib/, "", stripped)
            if (!(base in keep) && !(stripped in keep)) print
        }' "$bundle/$system.names" - > "$bundle/$system.prune"
    (cd "$profile" && tr '\n' '\0' < "$bundle/$system.prune" | xargs -0 -r rm -rf)
    echo "== $system: pruned $(wc -l < "$bundle/$system.prune") build outputs of crates and targets that no longer exist"
    sed 's/^/   pruned /' "$bundle/$system.prune" | head -20
}

manifest() {
    (cd "$1" && find . -type f -print0 | xargs -0 -r sha256sum) |
        awk '{ print $1 "  " substr($0, 67) }' | LC_ALL=C sort -k2,2
}

sync_tree() {
    echo "== $system: sync by content into $src"
    mkdir -p "$src"
    manifest "$src" > "$bundle/$system.before"
    awk 'FILENAME == ARGV[1] { have[$2] = $1; next } have[$2] != $1 { print $2 }' \
        "$bundle/$system.before" "$bundle/manifest" > "$bundle/$system.changed"
    awk 'FILENAME == ARGV[1] { want[$2]; next } !($2 in want) { print $2 }' \
        "$bundle/manifest" "$bundle/$system.before" > "$bundle/$system.deleted"
    (cd "$src" && xargs -r rm -f < "$bundle/$system.deleted")
    find "$src" -mindepth 1 -type d -empty -delete
    if [ -s "$bundle/$system.changed" ]; then
        tar -xmf "$bundle/tree.tar" -C "$src" -T "$bundle/$system.changed" || return 1
    fi
    echo "   $(wc -l < "$bundle/$system.changed") changed, $(wc -l < "$bundle/$system.deleted") deleted, $(wc -l < "$bundle/manifest") files"
    sed 's/^/   changed /' "$bundle/$system.changed" | head -20
    manifest "$src" > "$bundle/$system.after"
    if ! cmp -s "$bundle/manifest" "$bundle/$system.after"; then
        echo "== $system: source on $system does not match the Mac's manifest" >&2
        diff "$bundle/manifest" "$bundle/$system.after" | head -40 >&2
        return 1
    fi
    echo "   verified: $(wc -l < "$bundle/$system.after") files match the Mac's manifest"
}

acquire_lock
sync_tree || { echo "== $system exit 4"; exit 4; }
swift_tree || { echo "== $system exit 4"; exit 4; }

if [ "$system" = linux ]; then
    echo "== linux: file systems"
    df -T /tmp "$root" | sed 's/^/   /'
fi

cd "$src" || exit 1
prune_target
scope=(--workspace)
if [ -n "$crate" ]; then
    crates=("${@:4}")
    scope=()
    for name in "${crates[@]}"; do scope+=(-p "$name"); done
fi

includes_crate() {
    local name
    [ -n "$crate" ] || return 0
    for name in "${crates[@]}"; do
        [ "$name" != "$1" ] || return 0
    done
    return 1
}

step() {
    echo "== $system: $*"
    "$@"
}

run_id=$(basename "$bundle")
case $system in
windows)
    export PERRY_LIVE_LOG_DIR=$root/logs/$run_id
    export PERRY_LIVE_LOG_DIR_WINDOWS="D:\\$dir\\logs\\$run_id"
    find "$root/logs" -mindepth 1 -maxdepth 1 -type d -mmin +1440 -exec rm -rf {} + 2>/dev/null
    ;;
linux) export PERRY_LIVE_LOG_DIR=$root/logs/$run_id ;;
esac
mkdir -p "$PERRY_LIVE_LOG_DIR"

live() {
    local suite
    for suite in perry-platform perry-guide; do
        if includes_crate "$suite"; then
            step bash "crates/$suite/live/run.sh" "$system" || return 1
        fi
    done
    if [ "$system" = linux ] && includes_crate perry-platform; then
        step bash crates/perry-platform/live/desktop-x11.sh || return 1
    fi
    if [ "$system" = windows ] && [ -e "$bundle/desktop" ] && includes_crate perry-platform; then
        step bash crates/perry-platform/live/desktop-windows.sh || return 1
    fi
}

timed() {
    local limit=$1 status
    shift
    timeout -k 10 "$limit" "$@"
    status=$?
    [ $status -eq 124 ] || [ $status -eq 137 ] && reap
    return $status
}

mutate() {
    local timeout_s build_timeout_s targets=() test_args=() t patch name files file status verdict row cells
    read -r timeout_s build_timeout_s < "$bundle/limits"
    mapfile -t targets < "$bundle/tests"
    for t in "${targets[@]}"; do
        if [ "$t" = lib ]; then test_args+=(--lib); else test_args+=(--test "$t"); fi
    done
    run_tests() {
        local t status
        cells=()
        for t in "${targets[@]}"; do
            if [ "$t" = lib ]; then
                timed "$timeout_s" cargo test -p "$crate" --all-features --lib > "$PERRY_LIVE_LOG_DIR/$1-$t.log" 2>&1
            else
                timed "$timeout_s" cargo test -p "$crate" --all-features --test "$t" > "$PERRY_LIVE_LOG_DIR/$1-$t.log" 2>&1
            fi
            status=$?
            grep -E '^test result:|^test .* FAILED$|panicked at' "$PERRY_LIVE_LOG_DIR/$1-$t.log" | head -5 | sed "s/^/   $t: /"
            case $status in
            0) cells+=(pass) ;;
            124 | 137) cells+=(timeout) ;;
            *) cells+=(FAIL) ;;
            esac
        done
    }

    step timed "$build_timeout_s" cargo test -p "$crate" --all-features "${test_args[@]}" --no-run || {
        echo "== $system: mutate: the unmutated tree does not build"
        return 2
    }
    echo "== $system: mutate: baseline, every named test must pass"
    run_tests baseline
    for t in "${cells[@]}"; do
        [ "$t" = pass ] || {
            echo "== $system: mutate: baseline fails (${cells[*]}); fix it before mutating"
            return 2
        }
    done

    local table=$PERRY_LIVE_LOG_DIR/mutations.md caught=0 missed=0 broken=0
    {
        printf '| patch | files |'
        printf ' %s |' "${targets[@]}"
        printf ' verdict |\n|---|---|'
        printf -- '---|%.0s' "${targets[@]}"
        printf -- '---|\n'
    } > "$table"
    for patch in "$bundle"/patches/*.patch; do
        name=$(basename "$patch" .patch)
        files=$(awk '/^\+\+\+ / { sub(/^b\//, "", $2); print $2 }' "$patch" | grep -v '^/dev/null$' | sort -u)
        echo "== $system: mutate: $name ($(echo $files))"
        cells=()
        if ! patch -p1 --forward --batch --silent --no-backup-if-mismatch -r - < "$patch"; then
            verdict="did not apply"
            broken=$((broken + 1))
        elif ! timed "$build_timeout_s" cargo test -p "$crate" --all-features "${test_args[@]}" --no-run > "$PERRY_LIVE_LOG_DIR/$name-build.log" 2>&1; then
            grep -m1 -E '^error' "$PERRY_LIVE_LOG_DIR/$name-build.log" | sed 's/^/   /'
            verdict="did not build"
            broken=$((broken + 1))
        else
            run_tests "$name"
            verdict=MISSED
            for t in "${cells[@]}"; do [ "$t" = pass ] || verdict=caught; done
            if [ "$verdict" = caught ]; then caught=$((caught + 1)); else missed=$((missed + 1)); fi
        fi
        for file in $files; do
            if awk -v f="./$file" '$2 == f { found = 1 } END { exit !found }' "$bundle/manifest"; then
                tar -xmf "$bundle/tree.tar" -C "$src" "./$file"
            else
                rm -f "$file"
            fi
        done
        if ! cmp -s "$bundle/manifest" <(manifest "$src"); then
            echo "== $system: mutate: restoring after $name left the tree different from the Mac's" >&2
            return 3
        fi
        row="| $name | $(echo $files) |"
        for t in "${cells[@]}"; do row+=" $t |"; done
        for ((t = ${#cells[@]}; t < ${#targets[@]}; t++)); do row+=" - |"; done
        echo "$row $verdict |" >> "$table"
        echo "   $verdict; restored"
    done
    echo "== $system: mutate: results ($caught caught, $missed missed, $broken did not apply or build)"
    sed 's/^/mutation-table /' "$table"
    [ $missed -eq 0 ] && [ $broken -eq 0 ]
}

case $mode in
shared)
    step cargo --version &&
        step cargo clippy --version &&
        step cargo build "${scope[@]}" --all-targets --all-features &&
        step cargo clippy "${scope[@]}" --all-targets --all-features -- -D warnings &&
        step cargo test "${scope[@]}" --all-features --no-fail-fast &&
        live
    ;;
private)
    echo "== $system: private snapshot of $crate in $src, target $CARGO_TARGET_DIR"
    step cargo --version &&
        step cargo build -p "$crate" --all-targets --all-features &&
        step cargo clippy -p "$crate" --all-targets --all-features -- -D warnings &&
        step cargo test -p "$crate" --all-features --no-fail-fast
    ;;
mutate)
    echo "== $system: mutation run on $crate in $src, target $CARGO_TARGET_DIR"
    step cargo --version && mutate
    ;;
release)
    echo "== $system: release build and installer in $CARGO_TARGET_DIR/release"
    if [ "$system" = windows ]; then
        export PERRY_VPK=$root/tools/vpk/vpk.exe
        [ -x "$PERRY_VPK" ] || step dotnet tool install vpk --version 1.2.161 --tool-path "$(cygpath -w "$root/tools/vpk")" || exit 1
    fi
    export PERRY_BUILD="$(cat "$bundle/build" 2>/dev/null)"
    rm -rf "${drive:?}/$dir/dist/$system"
    step cargo build --release -p perry-app -p perry-platform -p perry-brain \
        --bin perry --bin perry-pdf-text --bin perry-voice-helper --bin perry-speech --bin perry-mcp &&
        step bash crates/perry-app/package/package.sh "$system" "$CARGO_TARGET_DIR/release" "$drive/$dir/dist/$system" "$root/package-cache" &&
        echo "== $system: release target $(du -sh "$CARGO_TARGET_DIR/release" | cut -f1)"
    ;;
regen)
    echo "== $system: regenerate contract.ts and ui fixtures in $src"
    PERRY_UPDATE_CONTRACT=1 step cargo test -p perry-contract --all-features --test typescript_tests &&
        PERRY_UPDATE_CONTRACT=1 step cargo test -p perry-engine --all-features --test fixtures_tests &&
        tar -cf "$bundle/generated.tar" ui/src/contract.ts ui/fixtures
    ;;
esac
status=$?
if [ -e "$lock/tmp-over-cap" ]; then
    echo "== $system: tests put more than $tmp_cap_mb MB in $tmp_root; their processes were stopped" >&2
    rm -f "$lock/tmp-over-cap"
    status=7
fi
echo "== $system: temp files at the end: $(du -sm "$tmp_root" 2>/dev/null | cut -f1) MB in $tmp_root (cap $tmp_cap_mb MB, removed now)"
echo "== $system exit $status"
exit $status
