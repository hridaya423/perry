# The drill guard's watchdog, started by perry-drive.ps1 guard-start: aborts the drill when a person
# touches the keyboard or mouse, the session locks, or the foreground leaves the lab's windows.
param([int]$GraceMilliseconds = 1500)
. (Join-Path $PSScriptRoot 'win-lab.ps1')
[PerryLab]::Watch($GraceMilliseconds)
