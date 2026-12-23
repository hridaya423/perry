# Wraps the lab app's cua-driver.exe with win-driver-log.cs (on) or puts the real one back (off).
# Debug builds only: a release Perry refuses the unpinned wrapper.
# win-driver-log.ps1 on|off
param([Parameter(Mandatory)][ValidateSet('on', 'off')][string]$Mode)
$ErrorActionPreference = 'Stop'
$bin = 'D:\perry-desktop\ui-lab\app\resources\CuaDriver\bin'
$real = Join-Path $bin 'cua-driver.real.exe'
$driver = Join-Path $bin 'cua-driver.exe'
if ($Mode -eq 'on') {
    if (-not (Test-Path $real)) { Move-Item $driver $real }
    $csc = Join-Path ([Runtime.InteropServices.RuntimeEnvironment]::GetRuntimeDirectory()) 'csc.exe'
    & $csc /nologo /target:exe /out:$driver (Join-Path $PSScriptRoot 'win-driver-log.cs')
    if ($LASTEXITCODE) { throw "csc failed" }
    New-Item -ItemType Directory -Force 'D:\perry-desktop\ui-lab\evidence' | Out-Null
    Set-Content -Path 'D:\perry-desktop\ui-lab\evidence\driver-calls.log' -Value ''
} elseif (Test-Path $real) {
    Move-Item -Force $real $driver
}
