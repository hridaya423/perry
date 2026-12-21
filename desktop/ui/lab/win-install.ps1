# Walks the Velopack setup per user inside the drill guard: the uninstall keeps the data folder,
# an upgrade from the earlier NSIS installer leaves one program and one Start menu entry, then Start
# menu launch, tray, deep link, single instance, idle cost, install over itself and uninstall.
# Run in the desktop session (win-session.sh). Every process it starts is registered with the lab.
# win-install.ps1 <Perry-win-Setup.exe> [<release 5 NSIS setup.exe>]
param([Parameter(Mandatory)][string]$Setup, [string]$Legacy)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$drive = Join-Path $here 'perry-drive.ps1'
$send = Join-Path $here 'win-input.ps1'
$evidence = 'D:\perry-desktop\ui-lab\evidence\install'
New-Item -ItemType Directory -Force $evidence | Out-Null
$env:PERRY_LAB_EVIDENCE = $evidence
. (Join-Path $here 'win-lab.ps1')
$installDir = Join-Path $env:LOCALAPPDATA 'PerryApp'
$exe = Join-Path $installDir 'current\perry.exe'
$legacyDir = Join-Path $env:LOCALAPPDATA 'Programs\Perry'
$dataDir = Join-Path $env:LOCALAPPDATA 'Perry'
$roamingDir = Join-Path $env:APPDATA 'Perry'
$marker = Join-Path $dataDir 'lab-marker.txt'
$startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$desktopLink = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Perry.lnk'
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\PerryApp'
$legacyKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Perry'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$velopackLogs = Join-Path $env:LOCALAPPDATA 'Velopack'
$velopackLogsBefore = Test-Path $velopackLogs
$results = [ordered]@{}

function Note([string]$Key, $Value) { $results[$Key] = $Value; "$Key = $(ConvertTo-Json -Compress -Depth 4 $Value)" }
function Perry-Processes { @(Get-CimInstance Win32_Process -Filter "Name = 'perry.exe'" | Where-Object { $_.ExecutablePath -like "$installDir\*" -or $_.ExecutablePath -like "$legacyDir\*" }) }
function Installed-Perry { @(Perry-Processes | Where-Object { $_.ExecutablePath -eq $exe }) }
function Register-New([string]$Name, [scriptblock]$Find, [int]$Seconds = 20) {
    $known = @{}
    for ($i = 0; $i -lt $Seconds * 10; $i++) {
        foreach ($process in & $Find) {
            if (-not $known.ContainsKey($process.ProcessId)) {
                $known[$process.ProcessId] = 1
                try { [PerryLab]::Register([int]$process.ProcessId, $Name) } catch {}
            }
        }
        if ($known.Count) { return @($known.Keys) }
        Start-Sleep -Milliseconds 100
    }
    @()
}
function Run-Program([string]$Path, [string[]]$Arguments, [string]$Name) {
    $process = Start-Process $Path -ArgumentList $Arguments -PassThru
    [PerryLab]::Register($process.Id, $Name)
    if (-not $process.WaitForExit(180000)) { throw "$Name did not finish in 180 s" }
    $process.ExitCode
}
function Stop-Perry {
    Register-New 'perry' { Perry-Processes } 3 | Out-Null
    foreach ($process in Perry-Processes) { Stop-Process -Id $process.ProcessId -Force -ErrorAction SilentlyContinue }
    for ($i = 0; (Perry-Processes) -and $i -lt 40; $i++) { Start-Sleep -Milliseconds 250 }
}
function Install-Velopack {
    $code = Run-Program $Setup @('--silent') 'setup'
    Start-Sleep -Seconds 4
    Stop-Perry
    $code
}
function Uninstall-Velopack {
    $command = (Get-ItemProperty $uninstallKey -ErrorAction SilentlyContinue).UninstallString
    if (-not $command) { return 'no uninstall entry' }
    if ($command -notmatch '^"([^"]+)"\s*(.*)$') { throw "unexpected uninstall command $command" }
    $code = Run-Program $Matches[1] @($Matches[2], '--silent') 'uninstall'
    # Velopack removes the install folder from a `choice /T 3 & rmdir` it schedules on exit; an
    # install before that runs is deleted with it.
    for ($i = 0; ((Test-Path $exe) -or (Test-Path $uninstallKey) -or (Test-Path $installDir)) -and $i -lt 120; $i++) { Start-Sleep -Milliseconds 250 }
    $code
}
function Data-Listing { @(Get-ChildItem -Force -LiteralPath $dataDir -ErrorAction SilentlyContinue | ForEach-Object { "$($_.Name) $($_.CreationTime.ToString('HH:mm:ss')) $($_.LastWriteTime.ToString('HH:mm:ss'))" }) }
function Start-Menu-Links { @(Get-ChildItem -LiteralPath $startMenu -Recurse -Filter 'Perry*.lnk' -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($startMenu.Length) }) }
function Link-Target([string]$Path) { (New-Object -ComObject WScript.Shell).CreateShortcut($Path).TargetPath }
function Footprint {
    [ordered]@{
        install_dir = Test-Path $installDir
        program = Test-Path $exe
        legacy_program = Test-Path $legacyDir
        start_menu_links = Start-Menu-Links
        desktop_link = Test-Path $desktopLink
        uninstall_key = Test-Path $uninstallKey
        legacy_uninstall_key = Test-Path $legacyKey
        run_value = (Get-ItemProperty $runKey -Name Perry -ErrorAction SilentlyContinue).Perry
        scheme = (Get-ItemProperty 'HKCU:\Software\Classes\dev.perry.perry\shell\open\command' -ErrorAction SilentlyContinue).'(default)'
        data_dir = Test-Path $dataDir
        marker = if (Test-Path -LiteralPath $marker) { [IO.File]::ReadAllText($marker) } else { $null }
        roaming_data = Test-Path $roamingDir
    }
}
function Launch-Start-Menu {
    $link = Get-ChildItem -LiteralPath $startMenu -Recurse -Filter 'Perry.lnk' | Select-Object -First 1
    Start-Process $link.FullName
    $ids = Register-New 'perry' { Installed-Perry }
    Start-Sleep -Seconds 6
    $ids
}
function Tray-Click([int]$Y) {
    $perry = (Installed-Perry | Select-Object -First 1).ProcessId
    & $send move 1700 1000
    & $send tray $perry
    Start-Sleep -Milliseconds 1200
    & $send click 1765 $Y
}
function Quit-Perry {
    Tray-Click 986
    for ($i = 0; (Installed-Perry) -and $i -lt 40; $i++) { Start-Sleep -Milliseconds 250 }
    (Installed-Perry).Count -eq 0
}

if (Perry-Processes) { 'a Perry from an install folder is already running'; exit 2 }
$before = [ordered]@{}
foreach ($path in @($installDir, $legacyDir, $dataDir, $roamingDir, $desktopLink, $uninstallKey, $legacyKey)) { $before[$path] = Test-Path $path }
$before['run_value'] = $null -ne (Get-ItemProperty $runKey -Name Perry -ErrorAction SilentlyContinue)
$linksBefore = Start-Menu-Links
if ($before.Values -contains $true) { 'Perry is installed or has data on this account; not touching it'; ConvertTo-Json $before; exit 2 }
Note 'before' (Footprint)
$env:PERRY_LAB_DRIVER = $PID
$env:PERRY_LAB_DEADLINE_SECONDS = 1500
$guard = & $drive guard-start
$guard
if (-not ($guard -match '^guard: on')) { exit 5 }
try {
    Note 'install_exit' (Install-Velopack)
    Note 'after_install' (Footprint)
    Note 'installed_files' @(Get-ChildItem -LiteralPath $installDir | ForEach-Object Name)
    Note 'uninstall_entry' ((Get-ItemProperty $uninstallKey) | Select-Object DisplayName, DisplayVersion, InstallLocation, UninstallString)
    New-Item -ItemType Directory -Force $dataDir | Out-Null
    Set-Content -NoNewline -Path $marker -Value 'kept'
    Note 'data_before_uninstall' (Data-Listing)
    Note 'uninstall_exit' (Uninstall-Velopack)
    Start-Sleep -Seconds 2
    Note 'after_uninstall' (Footprint)
    Note 'data_after_uninstall' (Data-Listing)
    Note 'uninstall_kept_data' ((Test-Path $marker) -and -not (Test-Path $exe))

    if ($Legacy) {
        Note 'legacy_install_exit' (Run-Program $Legacy @('/S') 'legacy-setup')
        Start-Sleep -Seconds 2
        Stop-Perry
        Set-ItemProperty $runKey -Name Perry -Value ('"{0}"' -f (Join-Path $legacyDir 'perry.exe'))
        Note 'after_legacy_install' (Footprint)
        Note 'upgrade_from_legacy_exit' (Install-Velopack)
        Start-Sleep -Seconds 2
        $after = Footprint
        Note 'after_upgrade_from_legacy' $after
        Note 'start_menu_targets' @(Get-ChildItem -LiteralPath $startMenu -Recurse -Filter 'Perry*.lnk' | ForEach-Object { Link-Target $_.FullName })
        Note 'legacy_upgrade_clean' ((-not $after.legacy_program) -and (-not $after.legacy_uninstall_key) -and ($after.start_menu_links.Count -eq 1) -and ($after.marker -eq 'kept') -and ($after.run_value -eq ('"{0}"' -f $exe)))
    } else {
        Note 'reinstall_exit' (Install-Velopack)
    }

    $defaults = Join-Path $roamingDir 'defaults.json'
    New-Item -ItemType Directory -Force $roamingDir | Out-Null
    $saved = Get-Content -Raw $defaults -ErrorAction SilentlyContinue
    $settings = if ($saved) { $saved | ConvertFrom-Json } else { [pscustomobject]@{} }
    $settings | Add-Member -Force NoteProperty 'perry.onboarding.completed' $true
    [IO.File]::WriteAllText($defaults, ($settings | ConvertTo-Json))
    Note 'start_menu_launch' (Launch-Start-Menu)
    & $drive shot 'install-first-launch' | Out-Null
    Tray-Click 955
    Start-Sleep -Seconds 2
    & $drive shot 'install-settings' | Out-Null
    & $send keys esc
    Start-Sleep -Seconds 1
    Start-Process 'dev.perry.perry://open'
    Start-Sleep -Seconds 4
    Note 'processes_after_deep_link' @(Installed-Perry).Count
    Start-Process $exe
    Start-Sleep -Seconds 4
    Note 'processes_after_second_launch' @(Installed-Perry).Count
    & $send keys esc
    Start-Sleep -Seconds 2
    & $send click 1700 900
    Start-Sleep -Seconds 5
    $root = (Installed-Perry | Select-Object -First 1).ProcessId
    Note 'idle' (& python (Join-Path $here 'idle-probe.py') --pid $root --seconds 60 --json)
    Note 'quit_from_tray' (Quit-Perry)

    Note 'install_over_itself_exit' (Install-Velopack)
    Note 'after_install_over_itself' (Footprint)
    Note 'launch_after_install_over_itself' (Launch-Start-Menu)
    & $drive shot 'install-after-upgrade' | Out-Null
    Note 'quit_after_install_over_itself' (Quit-Perry)

    Note 'final_uninstall_exit' (Uninstall-Velopack)
    Start-Sleep -Seconds 2
    Note 'after_final_uninstall' (Footprint)
    Note 'left_in_install_dir' @(if (Test-Path -LiteralPath $installDir) { Get-ChildItem -LiteralPath $installDir -Recurse -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($installDir.Length) } | Select-Object -First 40 })
    Note 'data_after_final_uninstall' @(Get-ChildItem -Force -LiteralPath $dataDir -ErrorAction SilentlyContinue | ForEach-Object Name)
} finally {
    Stop-Perry
    if (Test-Path $uninstallKey) { try { Uninstall-Velopack | Out-Null; $results['cleanup_uninstall'] = $true } catch { $results['cleanup_uninstall'] = "$_" } }
    if ((Test-Path (Join-Path $legacyDir 'uninstall.exe')) -and -not $before[$legacyDir]) {
        $cleanup = Start-Process (Join-Path $legacyDir 'uninstall.exe') -ArgumentList '/S', "_?=$legacyDir" -PassThru
        $cleanup.WaitForExit(60000) | Out-Null
        $results['cleanup_legacy_uninstall'] = $true
    }
    foreach ($path in @($installDir, $legacyDir, $dataDir, $roamingDir, $desktopLink)) {
        if ((Test-Path $path) -and -not $before[$path]) { Remove-Item -Recurse -Force $path; $results["cleanup_removed $path"] = $true }
    }
    foreach ($key in @($uninstallKey, $legacyKey)) {
        if ((Test-Path $key) -and -not $before[$key]) { Remove-Item -Recurse -Force $key; $results["cleanup_removed $key"] = $true }
    }
    if ((Get-ItemProperty $runKey -Name Perry -ErrorAction SilentlyContinue) -and -not $before['run_value']) {
        Remove-ItemProperty $runKey -Name Perry; $results['cleanup_removed run value'] = $true
    }
    foreach ($link in Get-ChildItem -LiteralPath $startMenu -Recurse -Filter 'Perry*.lnk' -ErrorAction SilentlyContinue) {
        if ($linksBefore -notcontains $link.FullName.Substring($startMenu.Length)) { Remove-Item -Force $link.FullName; $results["cleanup_removed $($link.Name)"] = $true }
    }
    if (Test-Path $velopackLogs) {
        Copy-Item -Force (Join-Path $velopackLogs '*.log') $evidence -ErrorAction SilentlyContinue
        if (-not $velopackLogsBefore) { Remove-Item -Recurse -Force $velopackLogs; $results['cleanup_removed velopack logs'] = $true }
    }
    & (Join-Path $here 'win-cleanup.ps1')
    [IO.File]::WriteAllText("$evidence\results.json", ($results | ConvertTo-Json -Depth 6))
}
