#!/bin/bash
# Freeze a baseline copy of Perry, with the bench added, so the same benchmark runs against it
# before any speed work lands. Run it on this Mac; it only copies files and never touches the mini.
#
#   scripts/lab/moving-target-baseline.sh working-tree     the files as they are now, uncommitted work included
#   scripts/lab/moving-target-baseline.sh <git-rev>        a commit, tag or branch
#
# It makes a fresh build/moving-target/baseline-<name>/ and refuses to reuse one. It prints the
# command that runs the bench from there. That command syncs the copy to the mini's shared
# Honey/perry-test, so the next scripts/test-on-mini.sh from the real tree puts it back.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../.." && pwd -P)"
cd "$REPO_ROOT"
source_name="${1:-}"
[ -n "$source_name" ] || { sed -n '2,10p' "$0" >&2; exit 2; }
mkdir -p build/moving-target

if [ "$source_name" = working-tree ]; then
    name="working-tree-$(date +%Y%m%dT%H%M%S)"
    dest="$REPO_ROOT/build/moving-target/baseline-$name"
    mkdir "$dest"
    rsync -a \
        --exclude build/ --exclude .git/ --exclude .build/ --exclude DerivedData/ --exclude .swiftpm/ \
        --exclude node_modules/ --exclude .DS_Store --exclude 'Config/*.local.xcconfig' \
        ./ "$dest/"
else
    sha="$(git rev-parse --verify --quiet "$source_name^{commit}")" || { echo "moving-target-baseline: no such revision: $source_name" >&2; exit 2; }
    name="${sha:0:10}"
    dest="$REPO_ROOT/build/moving-target/baseline-$name"
    mkdir "$dest"
    git archive "$sha" | tar -x -C "$dest"
fi

for file in \
    AppTests/MovingTargetBenchTests.swift \
    scripts/lab/moving-target-bench.sh scripts/lab/moving-target-baseline.sh \
    scripts/lab/moving-target-report.py scripts/lab/test_moving_target_report.py \
    scripts/test-on-mini.sh; do
    mkdir -p "$dest/$(dirname "$file")"
    cp "$file" "$dest/$file"
done
mkdir -p "$dest/scripts/lab/moving-target-fixture"
cp scripts/lab/moving-target-fixture/main.swift scripts/lab/moving-target-fixture/build.sh "$dest/scripts/lab/moving-target-fixture/"

echo "baseline copy: $dest"
echo "run it:  cd $dest && scripts/test-on-mini.sh scripts/lab/moving-target-bench.sh --label baseline-$name"
echo "then compare the changed code with:"
echo "  scripts/test-on-mini.sh scripts/lab/moving-target-bench.sh --label changed \\"
echo "    --baseline-json build/moving-target/<stamp>-baseline-$name/report.json --baseline-key baseline-$name:attended-overlay"
