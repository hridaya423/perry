#!/usr/bin/env bash
# Runs a PowerShell command line in the logged-in Windows desktop session on the PC and prints
# its output. An ssh logon has no desktop, so the command runs as a one-off scheduled task
# (`schtasks /IT`) under `conhost.exe --headless`; processes it starts with Start-Process keep
# running after it returns. The lab folder is synced to D:\perry-desktop\ui-lab\src first, so
# `$lab` in the command is this folder on the PC.
# Usage: win-session.sh [--timeout <s>] '<powershell>'
#        win-session.sh shot <name>       PNG of the lab's own windows (the rest black) to build/evidence/windows-live/<name>.png
#        win-session.sh fetch <file>...   copy files from D:\perry-desktop\ui-lab\evidence to build/evidence/windows-live/
set -euo pipefail
lab=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$lab/../../.." && pwd)
host=${PERRY_PC_HOST:-win-pc}
out=${PERRY_WIN_EVIDENCE:-$repo/build/evidence/windows-live}
timeout=300
[ "${1:-}" = --timeout ] && { timeout=$2; shift 2; }
mkdir -p "$out"

if [ "${1:-}" = fetch ]; then
    shift
    for file in "$@"; do scp -rq "$host:D:/perry-desktop/ui-lab/evidence/$file" "$out/"; done
    exit 0
fi

sync_lab() {
    local stage
    stage=$(mktemp -d)
    COPYFILE_DISABLE=1 tar -C "$lab" --no-xattrs --no-mac-metadata -cf "$stage/lab.tar" .
    ssh "$host" 'mkdir -p /d/perry-desktop/ui-lab/src /d/perry-desktop/ui-lab/jobs /d/perry-desktop/ui-lab/evidence'
    scp -q "$stage/lab.tar" "$host:D:/perry-desktop/ui-lab/lab.tar"
    rm -rf "$stage"
    ssh "$host" 'tar -xf /d/perry-desktop/ui-lab/lab.tar -C /d/perry-desktop/ui-lab/src'
}

run_in_session() {
    local command=$1 id stage
    id=$(date +%H%M%S)-$$-$RANDOM
    stage=$(mktemp -d)
    {
        printf 'trap { $_ | Out-String; exit 1 }\r\n'
        printf '$lab = "D:\\perry-desktop\\ui-lab\\src"\r\n'
        printf 'Set-Location $lab\r\n'
        printf '%s\r\n' "$command"
        printf 'exit $(if ($LASTEXITCODE) { $LASTEXITCODE } else { 0 })\r\n'
    } > "$stage/command.ps1"
    {
        printf '$job = "D:\\perry-desktop\\ui-lab\\jobs\\%s"\r\n' "$id"
        printf '$run = Start-Process cmd.exe -ArgumentList "/c", "powershell.exe -NoProfile -ExecutionPolicy Bypass -File $job.command.ps1 > $job.out 2>&1" -WindowStyle Hidden -PassThru\r\n'
        printf '$null = $run.Handle\r\n'
        printf '$deadline = (Get-Date).AddSeconds(%s)\r\n' "$timeout"
        printf '$stopped = $null\r\n'
        printf 'while (-not $run.WaitForExit(500)) {\r\n'
        printf '    $size = (Get-Item -LiteralPath "$job.out" -ErrorAction SilentlyContinue).Length\r\n'
        printf '    if ($size -gt 50MB) { $stopped = "its output passed 50 MB" } elseif ((Get-Date) -gt $deadline) { $stopped = "it ran past %s s" }\r\n' "$timeout"
        printf '    if ($stopped) { taskkill.exe /T /F /PID $run.Id | Out-Null; $run.WaitForExit(10000) | Out-Null; break }\r\n'
        printf '}\r\n'
        printf 'if ($stopped) { Add-Content -LiteralPath "$job.out" -Value "win-session: job stopped because $stopped"; Set-Content -LiteralPath "$job.status" -Value 124 } else { Set-Content -LiteralPath "$job.status" -Value $run.ExitCode }\r\n'
    } > "$stage/job.ps1"
    scp -q "$stage/job.ps1" "$host:D:/perry-desktop/ui-lab/jobs/$id.ps1"
    scp -q "$stage/command.ps1" "$host:D:/perry-desktop/ui-lab/jobs/$id.command.ps1"
    rm -rf "$stage"
    ssh "$host" "id=$id; timeout=$timeout"'
        task=PerryLabSession-$id
        script=$(cygpath -w "/d/perry-desktop/ui-lab/jobs/$id.ps1")
        MSYS_NO_PATHCONV=1 schtasks.exe /Create /TN "$task" /TR "conhost.exe --headless powershell.exe -NoProfile -ExecutionPolicy Bypass -File $script" /SC ONCE /ST 00:00 /IT /F >/dev/null 2>&1 &&
            MSYS_NO_PATHCONV=1 schtasks.exe /Run /TN "$task" >/dev/null || { echo "win-session: could not start the task"; exit 3; }
        for _ in $(seq $((timeout * 4 + 60))); do
            [ -e "/d/perry-desktop/ui-lab/jobs/$id.status" ] && break
            sleep 0.25
        done
        MSYS_NO_PATHCONV=1 schtasks.exe /Delete /TN "$task" /F >/dev/null 2>&1
        [ -e "/d/perry-desktop/ui-lab/jobs/$id.out" ] && head -c 52428800 "/d/perry-desktop/ui-lab/jobs/$id.out" | iconv -f UTF-8 -t UTF-8 -c | sed "1s/^\xEF\xBB\xBF//; s/\r$//"
        [ "$(stat -c %s "/d/perry-desktop/ui-lab/jobs/$id.out" 2>/dev/null || echo 0)" -gt 52428800 ] && { echo; echo "win-session: output passed 50 MB, so the job was stopped and its output cut there"; }
        if [ ! -e "/d/perry-desktop/ui-lab/jobs/$id.status" ]; then
            echo "win-session: no result in $timeout s; is a user logged in at the console?"
            exit 3
        fi
        status=$(tr -dc "0-9" < "/d/perry-desktop/ui-lab/jobs/$id.status")
        rm -f "/d/perry-desktop/ui-lab/jobs/$id".*
        exit "${status:-1}"'
}

sync_lab
if [ "${1:-}" = shot ]; then
    name=${2:?usage: win-session.sh shot <name>}
    run_in_session "& \$lab\\perry-drive.ps1 shot '$name'"
    scp -q "$host:D:/perry-desktop/ui-lab/evidence/$name.png" "$out/$name.png"
    echo "$out/$name.png"
else
    run_in_session "${1:?usage: win-session.sh [--timeout <s>] '<powershell>' | shot <name> | fetch <file>...}"
fi
