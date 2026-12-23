# Upgrades an install made by an old-layout setup (program and data both in %LOCALAPPDATA%\Perry) with a
# new-layout setup (program in %LOCALAPPDATA%\Programs\Perry), inside the drill guard, and reports what
# moved and what stayed. Removes everything it installed at the end.
# win-migrate.ps1 <old setup.exe> <new setup.exe>
param([Parameter(Mandatory)][string]$Old, [Parameter(Mandatory)][string]$New)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$drive = Join-Path $here 'perry-drive.ps1'
$evidence = 'D:\perry-desktop\ui-lab\evidence\migrate'
New-Item -ItemType Directory -Force $evidence | Out-Null
$env:PERRY_LAB_EVIDENCE = $evidence
. (Join-Path $here 'win-lab.ps1')
$data = Join-Path $env:LOCALAPPDATA 'Perry'
$programs = Join-Path $env:LOCALAPPDATA 'Programs'
$program = Join-Path $programs 'Perry'
$roaming = Join-Path $env:APPDATA 'Perry'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$results = [ordered]@{}
function Note([string]$Key, $Value) { $results[$Key] = $Value; "$Key = $(ConvertTo-Json -Compress -Depth 4 $Value)" }
function Setup([string]$Path) { $process = Start-Process $Path -ArgumentList '/S' -PassThru; [PerryLab]::Register($process.Id, 'setup'); $process.WaitForExit(); $process.ExitCode }
function Perry-In([string]$Folder) { @(Get-CimInstance Win32_Process -Filter "Name = 'perry.exe'" | Where-Object { $_.ExecutablePath -like "$Folder\*" }) }

if ((Test-Path $data) -or (Test-Path $program) -or (Test-Path $roaming)) { 'Perry folders already exist; not touching them'; exit 2 }
$programsExisted = Test-Path $programs
$start = Get-Date
$env:PERRY_LAB_DRIVER = $PID
$env:PERRY_LAB_DEADLINE_SECONDS = 900
$guard = & $drive guard-start
$guard
if (-not ($guard -match '^guard: on')) { exit 5 }
try {
    Note 'old_install_exit' (Setup $Old)
    Note 'old_exe' (Test-Path "$data\perry.exe")
    $first = Start-Process "$data\perry.exe" -PassThru
    [PerryLab]::Register($first.Id, 'perry-old')
    Start-Sleep -Seconds 8
    Stop-Process -Id $first.Id -Force
    Start-Sleep -Seconds 2
    New-Item -ItemType Directory -Force "$data\workspace" | Out-Null
    [IO.File]::WriteAllText("$data\workspace\kept.txt", 'data written before the upgrade')
    Set-ItemProperty $run -Name Perry -Value "`"$data\perry.exe`""
    Note 'data_before' @(Get-ChildItem -Force $data | ForEach-Object Name)
    Note 'roaming_before' @(Get-ChildItem -Force $roaming -ErrorAction SilentlyContinue | ForEach-Object Name)

    Note 'new_install_exit' (Setup $New)
    Note 'new_exe' (Test-Path "$program\perry.exe")
    Note 'old_program_files_left' @(Get-ChildItem -Force $data | Where-Object { $_.Name -match '\.(exe|dll)$' -or $_.Name -eq 'resources' } | ForEach-Object Name)
    Note 'data_after' @(Get-ChildItem -Force $data | ForEach-Object Name)
    Note 'kept_file' (Get-Content -Raw "$data\workspace\kept.txt" -ErrorAction SilentlyContinue)
    Note 'roaming_after' @(Get-ChildItem -Force $roaming -ErrorAction SilentlyContinue | ForEach-Object Name)
    Note 'run_value' (Get-ItemProperty $run -Name Perry -ErrorAction SilentlyContinue).Perry
    Note 'install_location' (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Perry').InstallLocation
    Note 'shortcut_target' ((New-Object -ComObject WScript.Shell).CreateShortcut("$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Perry.lnk").TargetPath)
    $second = Start-Process "$program\perry.exe" -PassThru
    [PerryLab]::Register($second.Id, 'perry-new')
    Start-Sleep -Seconds 8
    Note 'new_launch_running' (-not $second.HasExited)
    & $drive shot 'migrate-new-launch' | Out-Null
    Stop-Process -Id $second.Id -Force
} finally {
    foreach ($process in (Perry-In $program) + (Perry-In $data)) { Stop-Process -Id $process.ProcessId -Force -ErrorAction SilentlyContinue }
    foreach ($uninstaller in "$program\uninstall.exe", "$data\uninstall.exe") {
        if (Test-Path $uninstaller) { $process = Start-Process $uninstaller -ArgumentList '/S' -PassThru; $process.WaitForExit(60000) | Out-Null; Start-Sleep -Seconds 3 }
    }
    Remove-ItemProperty $run -Name Perry -ErrorAction SilentlyContinue
    foreach ($folder in $program, $data, $roaming) { if (Test-Path $folder) { Remove-Item -Recurse -Force $folder } }
    if (-not $programsExisted -and (Test-Path $programs) -and -not (Get-ChildItem -Force $programs)) { Remove-Item $programs }
    & (Join-Path $here 'win-cleanup.ps1')
    Get-ChildItem $env:TEMP -Directory -Filter '~nsu*' -Force | Where-Object { $_.CreationTime -ge $start } | Remove-Item -Recurse -Force
    [IO.File]::WriteAllText("$evidence\results.json", ($results | ConvertTo-Json -Depth 6))
}
