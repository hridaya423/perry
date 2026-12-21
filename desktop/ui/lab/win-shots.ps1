# Shoots UI fixtures on the Windows desktop: launches the lab Perry once, then forwards each
# fixture with a second launch (`--perry-ui-fixture <name>`) and captures the notch area once two
# frames match. A frame of one color fails. Run in the desktop session (win-session.sh).
# win-shots.ps1 [fixture...]   (default: every file in ui/fixtures/surfaces)
param([Parameter(ValueFromRemainingArguments)][string[]]$Names)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$drive = Join-Path $here 'perry-drive.ps1'
$surfaces = 'D:\perry-desktop\src\ui\fixtures\surfaces'
$evidence = 'D:\perry-desktop\ui-lab\evidence\shots'
if (-not $Names) { $Names = Get-ChildItem $surfaces -Filter *.json | ForEach-Object BaseName }
New-Item -ItemType Directory -Force $evidence | Out-Null
$env:PERRY_LAB_EVIDENCE = $evidence
Add-Type -AssemblyName System.Drawing
function Get-Hash([string]$Path) { (Get-FileHash $Path -Algorithm SHA256).Hash }
$env:PERRY_LAB_DRIVER = $PID
$guard = & $drive guard-start
$guard
if (-not ($guard -match '^guard: on')) { exit 5 }
try {
& $drive reset
& (Join-Path $here 'win-input.ps1') click 300 900
& $drive launch "--perry-ui-fixture" $Names[0] | Out-Null
$app = 'D:\perry-desktop\ui-lab\app\perry.exe'
$failed = @()
foreach ($name in $Names) {
    & $drive open "--perry-ui-fixture" $name
    $previous = $null
    for ($i = 0; $i -lt 12; $i++) {
        Start-Sleep -Milliseconds 700
        $path = & $drive shot $name 440 0 1040 700
        $hash = Get-Hash $path
        if ($hash -eq $previous) { break }
        $previous = $hash
    }
    $bitmap = [Drawing.Bitmap]::FromFile($path)
    $colors = @{}
    for ($y = 0; $y -lt $bitmap.Height; $y += 25) { for ($x = 0; $x -lt $bitmap.Width; $x += 25) { $colors[$bitmap.GetPixel($x, $y).ToArgb()] = 1 } }
    $bitmap.Dispose()
    $line = "$name colors=$($colors.Count)"
    if ($colors.Count -le 1) { $failed += $name; $line += ' FLAT' }
    $line
}
& $drive quit
} finally {
    & (Join-Path $here 'win-cleanup.ps1')
}
if ($failed) { "flat: $($failed -join ', ')"; exit 1 }
