#!/usr/bin/env bash
set -euo pipefail
ui=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$ui/../.." && pwd)
host=${PERRY_PC_HOST:-win-pc}
out=$repo/build/evidence/ui/talk
mkdir -p "$out"
scp -q "$ui/lab/xvfb-talk.sh" "$host:D:/perry-desktop/xvfb-talk.sh"
request=${1:-What can you do?}
ssh "$host" "MSYS_NO_PATHCONV=1 wsl.exe -d Ubuntu -- bash -c 'mkdir -p \$HOME/perry-desktop/ui-lab && bash /mnt/d/perry-desktop/xvfb-talk.sh \"$request\" && tar -C \$HOME/perry-desktop/ui-lab/talk -cf /mnt/d/perry-desktop/ui-talk.tar .'"
scp -q "$host:D:/perry-desktop/ui-talk.tar" "$out/talk.tar"
tar -xf "$out/talk.tar" -C "$out" && rm "$out/talk.tar"
ls "$out"
