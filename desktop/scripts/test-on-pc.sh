#!/usr/bin/env bash
set -euo pipefail

usage() {
    cat >&2 <<'EOF'
usage: test-on-pc.sh [crate ...]
       test-on-pc.sh --private <crate> <test>...
       test-on-pc.sh --mutate <crate> [--timeout <s>] <patch>... -- <test>...
       test-on-pc.sh --regen
       test-on-pc.sh --release

--private keeps only the named entries of crates/<crate>/tests (file or directory
names, shell patterns allowed) and builds, lints and tests that crate in one fixed
snapshot directory per system.
--mutate applies each patch (unified diff relative to desktop/, -p1) alone, runs
the named integration tests (lib for unit tests) with a per-test timeout
(default 300 s), restores the files and writes a results table.
--regen rewrites ui/src/contract.ts and ui/fixtures/*.json from the Rust contract
(PERRY_UPDATE_CONTRACT=1) on Windows, in the private snapshot directory, and copies
them back here.
--release builds perry and its helpers with --release in each system's shared target
directory and packages them (a Velopack installer on Windows, a deb on Linux), then
copies the packages to build/evidence/pc-tests/<run>/dist.
PERRY_PC_SYSTEMS=windows or linux runs one system only.
PERRY_PC_JOBS=<n> limits each build to n jobs, for when the PC is short of memory.
PERRY_PC_DESKTOP=1 also runs the live suites that drive the logged-in Windows desktop
(perry-platform's live_desktop_windows and live_input_windows); only when the owner has opened it.
EOF
    exit 2
}

mode=shared crate= filters=() patches=() tests=() timeout_s=300
case ${1:-} in
--private)
    mode=private
    crate=${2:-}
    [ $# -ge 3 ] || usage
    shift 2
    filters=("$@")
    ;;
--mutate)
    mode=mutate
    crate=${2:-}
    [ $# -ge 2 ] || usage
    shift 2
    while [ $# -gt 0 ] && [ "$1" != -- ]; do
        case $1 in
        --timeout) timeout_s=${2:?--timeout needs seconds}; shift 2 ;;
        *) patches+=("$1"); shift ;;
        esac
    done
    [ "${1:-}" = -- ] || usage
    shift
    tests=("$@")
    [ ${#patches[@]} -gt 0 ] && [ ${#tests[@]} -gt 0 ] || usage
    ;;
--regen)
    mode=regen
    [ $# -eq 1 ] || usage
    shift
    ;;
--release)
    mode=release
    crate=perry-app
    [ $# -eq 1 ] || usage
    ;;
-*) usage ;;
esac

case $mode in private | mutate | release) set -- "$crate" ;; esac
systems=${PERRY_PC_SYSTEMS:-both}
[ "$mode" = regen ] && systems=windows
case $systems in windows | linux | both) ;; *) usage ;; esac
host=${PERRY_PC_HOST:-win-pc}
pc_dir=perry-desktop
runner=pc-run.sh
desktop=$(cd "$(dirname "$0")/.." && pwd)
repo=$(dirname "$desktop")
needs_ui=0
[ "$#" -ne 0 ] || needs_ui=1
for name in "$@"; do
    if [[ ! $name =~ ^[a-zA-Z0-9_-]+$ ]] || [ ! -f "$desktop/crates/$name/Cargo.toml" ]; then
        echo "no crate named $name in $desktop/crates" >&2
        exit 2
    fi
    [ "$name" != perry-app ] || needs_ui=1
done
crates="$*"
suffix=${crates:+-${crates// /-}}
[ "$mode" = shared ] || suffix+=-$mode
evidence=$repo/build/evidence/pc-tests/$(date +%Y%m%d-%H%M%S)$suffix
run=$(hostname -s)/$(basename "$evidence")/$$
inbox=/d/$pc_dir/inbox/$(basename "$evidence")-$$
for patch in ${patches[@]+"${patches[@]}"}; do
    if ! patch -p1 --dry-run --silent -d "$desktop" < "$patch" > /dev/null; then
        echo "patch does not apply to $desktop: $patch" >&2
        exit 2
    fi
done
for test in ${tests[@]+"${tests[@]}"}; do
    if [ "$test" != lib ] && [ ! -f "$desktop/crates/$crate/tests/$test.rs" ] && [ ! -f "$desktop/crates/$crate/tests/$test/main.rs" ]; then
        echo "no test target $test in crates/$crate/tests" >&2
        exit 2
    fi
done
mkdir -p "$evidence"

stage=$(mktemp -d)
ui_lock=/d/$pc_dir/ui-build.lock
cleanup() {
    rm -rf "$stage" "$stage.sha256"
    ssh "$host" "rm -rf $inbox; [ \"\$(cat $ui_lock/owner 2>/dev/null)\" = '$run' ] && rm -rf $ui_lock" 2>/dev/null || true
}
trap cleanup EXIT
trap 'kill $(jobs -p) 2>/dev/null; exit 130' INT TERM HUP

build_ui() {
    local ui_dir=/d/$pc_dir/ui-build
    echo "== ui: build desktop/ui on $host"
    COPYFILE_DISABLE=1 tar -C "$desktop/ui" --no-xattrs --no-mac-metadata --exclude node_modules --exclude dist -cf "$stage/ui.tar" .
    ssh "$host" "said=; until mkdir $ui_lock 2>/dev/null; do
        [ -n \"\$(find $ui_lock -maxdepth 0 -mmin +20 2>/dev/null)\" ] && { echo \"breaking a ui build lock older than 20 min: \$(cat $ui_lock/owner 2>/dev/null)\"; rm -rf $ui_lock; continue; }
        [ -z \"\$said\" ] && { echo \"waiting for the ui build of \$(cat $ui_lock/owner 2>/dev/null)\"; said=1; }
        sleep 5
    done; echo '$run' > $ui_lock/owner"
    ssh "$host" "mkdir -p $ui_dir && find $ui_dir -mindepth 1 -maxdepth 1 ! -name node_modules -exec rm -rf {} +"
    scp -q "$stage/ui.tar" "$host:D:/$pc_dir/ui-build/ui.tar"
    ssh "$host" "cd $ui_dir && mkdir -p tmp && export TMP='D:\\$pc_dir\\ui-build\\tmp' TEMP='D:\\$pc_dir\\ui-build\\tmp' npm_config_cache='D:\\$pc_dir\\npm-cache' && tar -xf ui.tar && rm ui.tar && npm install --no-audit --no-fund --loglevel=error && node build.mjs && tar -cf dist.tar dist" > "$evidence/ui.log" 2>&1 || {
        tail -30 "$evidence/ui.log" >&2
        echo "the ui build failed; logs: $evidence/ui.log" >&2
        exit 1
    }
    scp -q "$host:D:/$pc_dir/ui-build/dist.tar" "$stage/dist.tar"
    rm -rf "$desktop/ui/dist"
    tar -xf "$stage/dist.tar" -C "$desktop/ui"
    ssh "$host" "rm -rf $ui_lock"
    rm "$stage/ui.tar" "$stage/dist.tar"
}
if [ "$mode" != regen ] && [ "$needs_ui" = 1 ]; then
    build_ui
fi

echo "== bundle $desktop${filters:+ (private: $crate tests ${filters[*]})}"
(cd "$desktop" &&
    find . \( -path ./target -o -path ./tools/swift-golden/.build -o -path ./ui/node_modules \) -prune -o -type f ! -name .DS_Store -print |
    LC_ALL=C sort > "$stage/files")
if grep -q '[[:space:]\\]' "$stage/files"; then
    echo "file names with spaces or backslashes cannot be synced:" >&2
    grep '[[:space:]\\]' "$stage/files" >&2
    exit 2
fi
if [ "$mode" = private ]; then
    tests_dir=./crates/$crate/tests/
    : > "$stage/matched"
    while IFS= read -r path; do
        case $path in
        "$tests_dir"*)
            entry=${path#"$tests_dir"}
            entry=${entry%%/*}
            for filter in "${filters[@]}"; do
                case $entry in $filter)
                    echo "$filter" >> "$stage/matched"
                    echo "$path"
                    break
                    ;;
                esac
            done
            ;;
        *) echo "$path" ;;
        esac
    done < "$stage/files" > "$stage/kept"
    for filter in "${filters[@]}"; do
        grep -qxF -- "$filter" "$stage/matched" || {
            echo "nothing in crates/$crate/tests matches $filter" >&2
            exit 2
        }
    done
    mv "$stage/kept" "$stage/files"
    rm "$stage/matched"
fi
(cd "$desktop" && tr '\n' '\0' < "$stage/files" | xargs -0 shasum -a 256) |
    awk '{ print $1 "  " substr($0, 67) }' | LC_ALL=C sort -k2,2 > "$stage/manifest"
COPYFILE_DISABLE=1 tar -C "$desktop" --no-xattrs --no-mac-metadata -cf "$stage/tree.tar" -T "$stage/files"
(cd "$repo" && {
    find App AppTests Packages -type d -name .build -prune -o -name '*.swift' -type f -print
    ls App/Info.plist README.md
} | LC_ALL=C sort > "$stage/swift-files")
COPYFILE_DISABLE=1 tar -C "$repo" --no-xattrs --no-mac-metadata -cf "$stage/swift.tar" -T "$stage/swift-files"
rm "$stage/swift-files"
cp "$desktop/scripts/$runner" "$stage/pc-run.sh"
echo "$mode" > "$stage/mode"
[ "${PERRY_PC_DESKTOP:-}" = 1 ] && touch "$stage/desktop"
[ "$mode" = release ] && echo "$(git -C "$repo" rev-parse --short HEAD) $(date +%Y-%m-%d)" > "$stage/build"
if [ "$mode" = mutate ]; then
    mkdir "$stage/patches"
    n=0
    for patch in "${patches[@]}"; do
        n=$((n + 1))
        cp "$patch" "$stage/patches/$(printf %02d $n)-$(basename "${patch%.patch}").patch"
    done
    printf '%s\n' "${tests[@]}" > "$stage/tests"
    echo "$timeout_s $((timeout_s * 4 > 1800 ? timeout_s * 4 : 1800))" > "$stage/limits"
fi
rm "$stage/files"
(cd "$stage" && find . -type f | sed 's|^\./||' | LC_ALL=C sort | tr '\n' '\0' | xargs -0 shasum -a 256) > "$stage.sha256"
mv "$stage.sha256" "$stage/bundle.sha256"

echo "== copy bundle to $host:$inbox"
ssh "$host" "mkdir -p /d/$pc_dir/inbox && find /d/$pc_dir/inbox -mindepth 1 -maxdepth 1 -mmin +1440 -exec rm -rf {} +"
scp -q -r "$stage" "$host:D:/$pc_dir/inbox/$(basename "$inbox")"

if [ "$systems" != windows ]; then
    ssh "$host" "MSYS_NO_PATHCONV=1 wsl.exe -d Ubuntu -u root -- bash -c 'command -v cc >/dev/null && command -v patch >/dev/null || { apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq build-essential patch rsync curl; }; mountpoint -q /mnt/perry-tmp || { mkdir -p /mnt/perry-tmp && mount -t tmpfs -o size=4g,mode=1777 perry-tmp /mnt/perry-tmp; }'"
fi

run_on() {
    local system=$1 command
    case $system in
    windows) command="${PERRY_PC_JOBS:+CARGO_BUILD_JOBS=$PERRY_PC_JOBS }bash $inbox/pc-run.sh windows $pc_dir $run $crates" ;;
    linux) command="MSYS_NO_PATHCONV=1 wsl.exe -d Ubuntu -- ${PERRY_PC_JOBS:+env CARGO_BUILD_JOBS=$PERRY_PC_JOBS }bash /mnt$inbox/pc-run.sh linux $pc_dir $run $crates" ;;
    esac
    set +e
    ssh "$host" "$command" 2>&1 | tee "$evidence/$system.log" | grep --line-buffered -E '^== (lock|[a-z]+: (disk|refusing))' | sed -l -E "s/^== (lock )?/== /"
    echo "${PIPESTATUS[0]}" > "$evidence/$system.status"
}

if [ "$mode" = regen ]; then
    echo "== regen on windows"
    set +e
    ssh "$host" "bash $inbox/pc-run.sh windows $pc_dir $run" > "$evidence/windows.log" 2>&1
    status=$?
    set -e
    if [ $status -ne 0 ]; then
        tail -30 "$evidence/windows.log" >&2
        echo "regen failed with exit $status; logs: $evidence" >&2
        exit 1
    fi
    scp -q "$host:D:/$pc_dir/inbox/$(basename "$inbox")/generated.tar" "$stage/generated.tar"
    tar -tf "$stage/generated.tar" | sed 's/^/   /'
    tar -xf "$stage/generated.tar" -C "$desktop"
    echo "== regenerated; logs: $evidence"
    exit 0
fi

echo "== $mode run on $systems, each system under its own lock"
case $systems in
both)
    run_on windows &
    run_on linux &
    wait
    ;;
*) run_on "$systems" ;;
esac

summary() {
    [ -f "$evidence/$1.status" ] || return 0
    awk -v os="$1" -v status="$(cat "$evidence/$1.status")" '
        /^test result:/ { passed += $4; failed += $6; ignored += $8 }
        /^mutation-table / { sub(/^mutation-table /, ""); table = table "         " $0 "\n" }
        /^error(\[|:)/ && !shown++ { first = $0 }
        /^== .*(manifest|damaged|refusing|baseline fails|does not build)/ && !shown++ { first = $0 }
        END {
            if (table != "") printf "%-8s exit %s:\n%s", os, status, table
            else printf "%-8s exit %s: %d passed, %d failed, %d ignored\n", os, status, passed, failed, ignored
            if (first != "") print "         first error: " first
        }' "$evidence/$1.log"
    sed -n 's/^mutation-table //p' "$evidence/$1.log" > "$evidence/mutations-$1.md"
    [ -s "$evidence/mutations-$1.md" ] || rm "$evidence/mutations-$1.md"
}
if [ "$mode" = release ]; then
    mkdir -p "$evidence/dist"
    if [ "$systems" = both ]; then
        scp -q -r "$host:D:/$pc_dir/dist" "$evidence/" || echo "no packages to copy back" >&2
    else
        scp -q -r "$host:D:/$pc_dir/dist/$systems" "$evidence/dist/" || echo "no packages to copy back" >&2
    fi
    find "$evidence/dist" -type f -exec du -h {} + | sed 's/^/   /'
fi
summary windows | tee "$evidence/summary.txt"
summary linux | tee -a "$evidence/summary.txt"
echo "logs: $evidence"

status=0
for system in windows linux; do
    if [ -f "$evidence/$system.status" ]; then
        [ "$(cat "$evidence/$system.status")" = 0 ] || status=1
        rm "$evidence/$system.status"
    fi
done
exit $status
