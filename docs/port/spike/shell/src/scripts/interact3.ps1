$node = "C:\Program Files\nodejs\node.exe"
function Ctl($c) { & $node D:\perry-port-shell-spike\launch\ctl.js $c.Split(" ") | Add-Content "$Root\logs\interact.log" }
function Crop($n) { Shot $n 460 0 1000 640 }
function Clicks { if (Test-Path "$Root\logs\clicks.log") { @(Get-Content "$Root\logs\clicks.log").Count } else { 0 } }
function Guarded($name) {
  $h = HitTest $script:bx $script:by
  Add-Content "$Root\logs\interact.log" ("{0} {1}" -f $name, $h)
  if ($h -notmatch "BUTTON.*Click-through target") { Add-Content "$Root\logs\interact.log" "$name skipped: button not under point"; return }
  $before = Clicks; $sw = [Diagnostics.Stopwatch]::StartNew()
  AtomicClick $script:bx $script:by
  while ((Clicks) -eq $before -and $sw.ElapsedMilliseconds -lt 4000) { Start-Sleep -Milliseconds 50 }
  Start-Sleep -Milliseconds 250
  Add-Content "$Root\logs\interact.log" ("{0} clicks {1}->{2} after {3} ms" -f $name, $before, (Clicks), $sw.ElapsedMilliseconds)
  Crop $name
}
Remove-Item "$Root\logs\target.json", "$Root\logs\clicks.log", "$Root\logs\interact.log" -ErrorAction SilentlyContinue
$form = Start-Process powershell -PassThru -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File D:\perry-port-shell-spike\launch\target.ps1 -Top"
try {
for ($i = 0; $i -lt 200 -and -not (Test-Path "$Root\logs\target.json"); $i++) { Start-Sleep -Milliseconds 200 }
Start-Sleep -Milliseconds 1000
$t = (Get-Content "$Root\logs\target.json").Split(" ") | ForEach-Object { [int]$_ }
$script:bx = $t[0] + $t[2] / 2; $script:by = $t[1] + $t[3] / 2
Ctl "a on"; Start-Sleep -Milliseconds 3000
Ctl ("target {0} {1} {2} {3}" -f $t[0], $t[1], $t[2], $t[3]); Start-Sleep -Milliseconds 1200
Crop "07-overlay-a"
Guarded "08-clickthrough-overlay-a"
Ctl "a off"; Start-Sleep -Milliseconds 500
Ctl "b on"; Start-Sleep -Milliseconds 1500
Crop "09-overlay-b"
Guarded "10-clickthrough-overlay-b"
Ctl "b off"
} finally { Stop-Process -Id $form.Id -Force -ErrorAction SilentlyContinue; Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match "target.ps1" -and $_.ProcessId -ne $PID } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force } }
