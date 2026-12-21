# Ends a lab run: stops the guard, then every process in lab.pids and every descendant the tracker
# recorded (Lab Notes, stub brains, MCP servers, Perry and its WebView2, test apps, uninstaller
# copies, the backdrop), by PID. Exits 1 if any of them is still running.
. (Join-Path $PSScriptRoot 'win-lab.ps1')
& (Join-Path $PSScriptRoot 'perry-drive.ps1') guard-stop
[PerryLab]::Cleanup()
& (Join-Path $PSScriptRoot 'perry-drive.ps1') backdrop-off
$left = [PerryLab]::Leftovers()
if ($left) { "left running: $left"; exit 1 }
