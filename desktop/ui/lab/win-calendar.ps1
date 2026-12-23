# A lab calendar in the Windows appointment store, owned by this script, so drills never write to anyone's own calendars.
# win-calendar.ps1 create <name> <start unix seconds> <minutes> <subject> <location>
# win-calendar.ps1 delete <name>
param([Parameter(Position = 0, Mandatory)][string]$Command, [Parameter(Position = 1, ValueFromRemainingArguments)][string[]]$Rest)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$methods = [System.WindowsRuntimeSystemExtensions].GetMethods()
$asTask = ($methods | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
$asAction = ($methods | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' })[0]
function Await($op, [Type]$t) { $task = $asTask.MakeGenericMethod($t).Invoke($null, @($op)); if (-not $task.Wait(30000)) { throw 'timed out' }; $task.Result }
function AwaitAction($op) { $task = $asAction.Invoke($null, @($op)); if (-not $task.Wait(30000)) { throw 'timed out' }; $task.GetAwaiter().GetResult() }
[void][Windows.ApplicationModel.Appointments.AppointmentManager, Windows.ApplicationModel.Appointments, ContentType = WindowsRuntime]
$store = Await ([Windows.ApplicationModel.Appointments.AppointmentManager]::RequestStoreAsync('AppCalendarsReadWrite')) ([Windows.ApplicationModel.Appointments.AppointmentStore])
$owned = Await ($store.FindAppointmentCalendarsAsync()) ([System.Collections.Generic.IReadOnlyList[Windows.ApplicationModel.Appointments.AppointmentCalendar]])
$name = $Rest[0]
foreach ($calendar in $owned) { if ($calendar.DisplayName -eq $name) { AwaitAction ($calendar.DeleteAsync()); "deleted $name" } }
if ($Command -eq 'delete') { return }
if ($Command -ne 'create') { throw 'usage: win-calendar.ps1 create|delete <name> ...' }
$calendar = Await ($store.CreateAppointmentCalendarAsync($name)) ([Windows.ApplicationModel.Appointments.AppointmentCalendar])
$event = New-Object Windows.ApplicationModel.Appointments.Appointment
$event.Subject = $Rest[3]
$event.Location = $Rest[4]
$event.StartTime = [DateTimeOffset]::FromUnixTimeSeconds([long]$Rest[1]).ToLocalTime()
$event.Duration = [TimeSpan]::FromMinutes([int]$Rest[2])
AwaitAction ($calendar.SaveAppointmentAsync($event))
"created $name event $($event.LocalId) at $($event.StartTime)"
