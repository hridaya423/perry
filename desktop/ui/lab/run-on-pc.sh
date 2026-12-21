#!/usr/bin/env bash
# Runs a Linux lab command in WSL on the PC inside session.sh and copies its evidence to
# build/evidence/lab-linux/. Usage: run-on-pc.sh [--setup] <command relative to lab/> [args...]
set -euo pipefail
lab=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$lab/../../.." && pwd)
host=${PERRY_PC_HOST:-win-pc}
setup=
[ "${1:-}" = "--setup" ] && { setup=1; shift; }
out=$repo/build/evidence/lab-linux
mkdir -p "$out"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
COPYFILE_DISABLE=1 tar -C "$lab/.." --no-xattrs --no-mac-metadata -cf "$stage/lab.tar" lab
COPYFILE_DISABLE=1 tar -C "$repo/desktop" --no-xattrs --no-mac-metadata -rf "$stage/lab.tar" crates/perry-platform/live/fetch-pdfium.sh
scp -q "$stage/lab.tar" "$host:D:/perry-desktop/lab.tar"
quoted=$(printf '%q ' "$@")
remote="set -e; root=\$HOME/perry-desktop/ui-lab; mkdir -p \$root/src; tar -xf /mnt/d/perry-desktop/lab.tar -C \$root/src; rm -rf \$root/evidence; mkdir -p \$root/evidence
export PERRY_FETCH_PDFIUM=\$root/src/crates/perry-platform/live/fetch-pdfium.sh
cd \$root/src/lab
${PERRY_LAB_APP:+export PERRY_LAB_APP=$PERRY_LAB_APP}
${PERRY_LAB_PROFILE:+export PERRY_LAB_PROFILE=$PERRY_LAB_PROFILE}
${setup:+bash perry-drive.sh setup}
set +e; bash session.sh $quoted; status=\$?
tar -C \$root/evidence -cf /mnt/d/perry-desktop/lab-evidence.tar .; exit \$status"
printf '%s\n' "$remote" > "$stage/remote.sh"
scp -q "$stage/remote.sh" "$host:D:/perry-desktop/lab-remote.sh"
ssh "$host" "MSYS_NO_PATHCONV=1 wsl.exe -d Ubuntu -- bash /mnt/d/perry-desktop/lab-remote.sh" && status=0 || status=$?
scp -q "$host:D:/perry-desktop/lab-evidence.tar" "$stage/evidence.tar" && tar -xf "$stage/evidence.tar" -C "$out"
echo "evidence: $out"
exit "$status"
