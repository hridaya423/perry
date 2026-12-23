param([Parameter(Mandatory)][ValidateSet('start', 'stop')][string]$Action, [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9._-]+$')][string]$Name, [int]$Hours = 4)

$holds = 'D:\perry-desktop\holds'
$pidFile = Join-Path $holds "$Name.pid"
$command = 'C:\Windows\System32\wsl.exe -d Ubuntu --exec /bin/sleep '

if ($Action -eq 'start') {
    New-Item -ItemType Directory -Force $holds | Out-Null
    $result = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = $command + ($Hours * 3600) }
    if ($result.ReturnValue -ne 0) { Write-Error "wsl-hold: could not start wsl.exe ($($result.ReturnValue))"; exit 1 }
    Set-Content -NoNewline -Path $pidFile -Value $result.ProcessId
    "held by wsl.exe pid $($result.ProcessId) for at most $Hours h"
    exit 0
}

if (-not (Test-Path $pidFile)) { "no hold named $Name"; exit 0 }
$holder = [int](Get-Content $pidFile)
$process = Get-CimInstance Win32_Process -Filter "ProcessId = $holder"
if ($process -and $process.CommandLine -like "$command*") {
    Stop-Process -Id $holder
    "released wsl.exe pid $holder"
} else {
    "hold pid $holder already gone"
}
Remove-Item $pidFile
