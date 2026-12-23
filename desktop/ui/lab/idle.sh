#!/usr/bin/env bash
# Idle budget run inside session.sh: launch Perry at rest, let it settle, then idle-probe.py.
# Usage: idle.sh [settle seconds] [probe seconds]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=${PERRY_LAB_ROOT:-$HOME/perry-desktop/ui-lab}
evidence=$root/evidence/idle${PERRY_LAB_PROFILE:+-$PERRY_LAB_PROFILE}
mkdir -p "$evidence"
bash "$here/perry-drive.sh" reset
pid=$(bash "$here/perry-drive.sh" launch | sed -n 's/^pid=//p')
sleep "${1:-30}"
PERRY_LAB_EVIDENCE=$evidence bash "$here/perry-drive.sh" shot idle-at-rest > /dev/null
set +e
python3 "$here/idle-probe.py" --pid "$pid" --seconds "${2:-60}" --csv "$evidence/idle.csv" --json | tee "$evidence/idle.json"
status=${PIPESTATUS[0]}
ps -o pid,rss,comm --ppid "$pid" -p "$pid" > "$evidence/processes.txt"
bash "$here/perry-drive.sh" quit
exit "$status"
