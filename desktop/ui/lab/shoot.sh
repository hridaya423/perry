#!/usr/bin/env bash
set -euo pipefail
ui=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$ui/../.." && pwd)
host=${PERRY_PC_HOST:-win-pc}
out=$repo/build/evidence/ui${PERRY_LAB_COMPOSITE:+/composited}
mkdir -p "$out"
names=("$@")
[ ${#names[@]} -gt 0 ] || names=($(cd "$ui/fixtures/surfaces" && ls *.json | sed 's/\.json$//'))
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
COPYFILE_DISABLE=1 tar -C "$ui" --no-xattrs --no-mac-metadata -cf "$stage/lab.tar" fixtures/surfaces lab/xvfb-shots.sh
ssh "$host" "MSYS_NO_PATHCONV=1 wsl.exe -d Ubuntu -- bash -c 'mkdir -p \$HOME/perry-desktop/ui-lab'"
scp -q "$stage/lab.tar" "$host:D:/perry-desktop/ui-lab.tar"
ssh "$host" "MSYS_NO_PATHCONV=1 wsl.exe -d Ubuntu -- bash -c 'cd \$HOME/perry-desktop/ui-lab && rm -rf surfaces && tar -xf /mnt/d/perry-desktop/ui-lab.tar && mv fixtures/surfaces surfaces && rm -rf fixtures && PERRY_LAB_COMPOSITE=${PERRY_LAB_COMPOSITE:-} bash lab/xvfb-shots.sh ${names[*]}; status=\$?; tar -C shots -cf /mnt/d/perry-desktop/ui-shots.tar .; exit \$status'" && status=0 || status=$?
scp -q "$host:D:/perry-desktop/ui-shots.tar" "$stage/shots.tar"
tar -xf "$stage/shots.tar" -C "$out"
ls "$out"
exit "$status"
