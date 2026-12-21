# Runs one ignored live test binary inside the drill guard, with its process registered with the lab.
# win-live.ps1 <test.exe> <name>
param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string]$Name)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$drive = Join-Path $here 'perry-drive.ps1'
$evidence = "D:\perry-desktop\ui-lab\evidence\live-$Name"
New-Item -ItemType Directory -Force $evidence | Out-Null
. (Join-Path $here 'win-lab.ps1')
$env:PERRY_LAB_DRIVER = $PID
$guard = & $drive guard-start
$guard
if (-not ($guard -match '^guard: on')) { exit 5 }
try {
    $process = Start-Process $Exe -ArgumentList '--ignored', '--test-threads=1', '--nocapture' -NoNewWindow -PassThru `
        -RedirectStandardOutput "$evidence\out.txt" -RedirectStandardError "$evidence\err.txt"
    [PerryLab]::Register($process.Id, $Name)
    if (-not $process.WaitForExit(180000)) { Stop-Process -Id $process.Id -Force; 'timed out' }
    "exit $($process.ExitCode)"
} finally {
    & (Join-Path $here 'win-cleanup.ps1')
}
Get-Content "$evidence\out.txt"
