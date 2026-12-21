$node = "C:\Program Files\nodejs\node.exe"
function Ctl($c) { & $node D:\perry-port-shell-spike\launch\ctl.js $c.Split(" ") | Add-Content "$Root\logs\interact.log" }
function Crop($n) { Shot $n 460 0 1000 640 }
Remove-Item "$Root\logs\target.json", "$Root\logs\interact.log", "$Root\logs\spike.log" -ErrorAction SilentlyContinue
$form = Start-Process powershell -PassThru -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File D:\perry-port-shell-spike\launch\target.ps1 -Top"
try {
for ($i = 0; $i -lt 200 -and -not (Test-Path "$Root\logs\target.json"); $i++) { Start-Sleep -Milliseconds 200 }
Start-Process wscript -ArgumentList "D:\perry-port-shell-spike\launch\app.vbs"
for ($i = 0; $i -lt 300 -and -not ((Test-Path "$Root\logs\spike.log") -and (Select-String -Quiet first_paint "$Root\logs\spike.log")); $i++) { Start-Sleep -Milliseconds 200 }
Start-Sleep -Milliseconds 1500
Crop "01-notch-rest"
Ctl "notch peek"; Start-Sleep -Milliseconds 900
Crop "03-notch-peek"
Ctl "notch work"; Start-Sleep -Milliseconds 900
Crop "05-notch-workspace"
Ctl "notch close"; Start-Sleep -Milliseconds 900
Crop "04-notch-collapsed"
Ctl "talk down"; Start-Sleep -Milliseconds 500
Crop "06-notch-listening"
Ctl "talk up"
KeyDown 0xA2; KeyDown 0xA4; Start-Sleep -Milliseconds 300; KeyDown 0xA0; Start-Sleep -Milliseconds 100; KeyUp 0xA0; Start-Sleep -Milliseconds 200; KeyUp 0xA4; KeyUp 0xA2
Start-Sleep -Milliseconds 200
KeyDown 0xA2; KeyDown 0xA4; Start-Sleep -Milliseconds 400; KeyUp 0xA4; KeyUp 0xA2
} finally { Stop-Process -Id $form.Id -Force -ErrorAction SilentlyContinue; Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match "target.ps1" -and $_.ProcessId -ne $PID } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force } }
