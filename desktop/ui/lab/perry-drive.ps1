# Windows port of scripts/lab/perry-drive.sh. GUI commands must run in the logged-in desktop
# session; from the Mac, go through win-session.sh.
# perry-drive.ps1 {setup|reset|launch [args]|open|post <json>|wait-state <python expr> [seconds]|
#                  shot <name> [x y w h]|windows|backdrop [#rrggbb]|backdrop-off|pid|quit|
#                  guard-start|guard-step|guard-stop|guard-clear|register <pid> <name>|
#                  session <suspend|resume|lock|unlock> (posts that event to the lab Perry's session monitor only)}
# A drill runs between guard-start and guard-stop (see win-lab.cs) under the driver process named by
# PERRY_LAB_DRIVER, for at most PERRY_LAB_DEADLINE_SECONDS (1800): when the driver dies or the deadline
# passes, the watchdog stops every process in lab.pids. It refuses to start while lab.pids still lists
# a live process (win-cleanup.ps1 stops them). It starts only on an unlocked
# session nobody has touched for PERRY_LAB_QUIET_SECONDS (600), and stops the lab's processes by PID
# when a person touches the keyboard or mouse, the session locks, or the foreground leaves the lab.
# Screenshots show only the lab's own windows; everything else is black.
param([Parameter(Position = 0)][string]$Command, [Parameter(Position = 1, ValueFromRemainingArguments)][string[]]$Rest)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$root = if ($env:PERRY_LAB_ROOT) { $env:PERRY_LAB_ROOT } else { 'D:\perry-desktop\ui-lab' }
$profileName = if ($env:PERRY_LAB_PROFILE) { $env:PERRY_LAB_PROFILE } else { 'debug' }
$target = if ($env:PERRY_LAB_TARGET) { $env:PERRY_LAB_TARGET } else { "C:\perry-desktop\target-windows\$profileName" }
$app = Join-Path $root 'app'
$run = if ($env:PERRY_LAB_RUN) { $env:PERRY_LAB_RUN } else { Join-Path $root 'run' }
$evidence = if ($env:PERRY_LAB_EVIDENCE) { $env:PERRY_LAB_EVIDENCE } else { Join-Path $root 'evidence' }
$exe = Join-Path $app 'perry.exe'
$labLibrary = Join-Path $here 'win-lab.ps1'

function Set-PerryEnvironment {
    $env:APPDATA = "$run\roaming"
    $env:LOCALAPPDATA = "$run\local"
    $env:PERRY_LAB_CONTROL = "$run\control.jsonl"
    $env:PERRY_LAB_STATE_LOG = "$run\state.jsonl"
    $env:PERRY_PERFORMANCE_EVENT_LOG = "$run\perf.jsonl"
    $env:PERRY_LAB_CAPTURE_OVERLAY = "1"
    $env:PERRY_LAB_SPEAKER = "$run\speaker"
    $env:PERRY_LAB_NOTIFICATIONS = "$run\notify"
}

function Get-PerryProcess {
    Get-CimInstance Win32_Process -Filter "Name = 'perry.exe'" | Where-Object { $_.ExecutablePath -eq $exe } | Select-Object -First 1
}

function Add-Control([string]$Line) {
    [IO.File]::AppendAllText("$run\control.jsonl", "$Line`n")
}

switch ($Command) {
    'setup' {
        New-Item -ItemType Directory -Force $app | Out-Null
        foreach ($binary in 'perry', 'perry-pdf-text', 'perry-voice-helper', 'perry-speech', 'perry-mcp') {
            if (Test-Path "$target\$binary.exe") { Copy-Item "$target\$binary.exe" $app -Force }
        }
        Get-ChildItem $target -Filter *.dll | Copy-Item -Destination $app -Force
        $resources = ($app -replace '\\', '/') + '/resources'
        if (-not $env:PERRY_FETCH_PDFIUM) { $env:PERRY_FETCH_PDFIUM = '/d/perry-desktop/src/crates/perry-platform/live/fetch-pdfium.sh' }
        if (-not (Test-Path "$app\resources\CuaDriver")) { & bash ((Join-Path $here 'fetch-resources.sh') -replace '\\', '/') windows $resources | Out-Null }
        $app
    }
    'reset' {
        & $PSCommandPath quit
        for ($i = 0; (Test-Path $run) -and $i -lt 40; $i++) {
            Remove-Item -Recurse -Force $run -ErrorAction SilentlyContinue
            if (Test-Path $run) { Start-Sleep -Milliseconds 250 }
        }
        if (Test-Path $run) { throw "$run is still in use" }
        foreach ($folder in 'roaming\Perry', 'local') { New-Item -ItemType Directory -Force "$run\$folder" | Out-Null }
        $wake = '"perry.gesture.wake": "chord:option+command:31"'
        if (-not $env:PERRY_LAB_FIRST_RUN) {
            [IO.File]::WriteAllText("$run\roaming\Perry\defaults.json", "{""perry.onboarding.completed"": true, $wake}")
        } else {
            [IO.File]::WriteAllText("$run\roaming\Perry\defaults.json", "{$wake}")
        }
    }
    'launch' {
        if (Get-PerryProcess) { & $PSCommandPath quit }
        Set-PerryEnvironment
        [IO.File]::WriteAllText("$run\state.jsonl", '')
        [IO.File]::WriteAllText("$run\control.jsonl", '')
        $arguments = @($Rest | Where-Object { $_ })
        $started = if ($arguments) {
            Start-Process -FilePath $exe -ArgumentList $arguments -NoNewWindow -RedirectStandardError "$run\perry.log" -RedirectStandardOutput "$run\perry.out" -PassThru
        } else {
            Start-Process -FilePath $exe -NoNewWindow -RedirectStandardError "$run\perry.log" -RedirectStandardOutput "$run\perry.out" -PassThru
        }
        for ($i = 0; $i -lt 120; $i++) {
            if ((Get-Content -Raw "$run\state.jsonl" -ErrorAction SilentlyContinue) -match '"slice":"notch"') { break }
            Start-Sleep -Milliseconds 250
        }
        . $labLibrary
        [PerryLab]::Register($started.Id, 'perry')
        "pid=$($started.Id)"
    }
    'open' {
        Set-PerryEnvironment
        $arguments = @($Rest | Where-Object { $_ })
        if ($arguments) { Start-Process -FilePath $exe -ArgumentList $arguments -NoNewWindow -Wait } else { Start-Process -FilePath $exe -NoNewWindow -Wait }
    }
    'post' {
        if (-not $Rest) { throw 'usage: perry-drive.ps1 post <ShellEvent json>' }
        Add-Control ($Rest -join ' ')
    }
    'wait-state' {
        $seconds = if ($Rest.Count -gt 1) { $Rest[1] } else { '30' }
        & python (Join-Path $here 'lab_state.py') wait "$run\state.jsonl" $Rest[0] $seconds
        exit $LASTEXITCODE
    }
    'shot' {
        if (-not $Rest) { throw 'usage: perry-drive.ps1 shot <name>' }
        Add-Type -AssemblyName System.Windows.Forms, System.Drawing
        . $labLibrary
        New-Item -ItemType Directory -Force $evidence | Out-Null
        $bounds = [Windows.Forms.SystemInformation]::VirtualScreen
        if ($Rest.Count -ge 5) { $bounds = New-Object Drawing.Rectangle ([int]$Rest[1]), ([int]$Rest[2]), ([int]$Rest[3]), ([int]$Rest[4]) }
        $bitmap = [PerryLab]::CaptureLab($bounds)
        $path = Join-Path $evidence "$($Rest[0]).png"
        $bitmap.Save($path, [Drawing.Imaging.ImageFormat]::Png)
        $bitmap.Dispose()
        $path
    }
    'windows' {
        $current = Get-PerryProcess
        if (-not $current) { 'no perry'; exit 1 }
        & (Join-Path $here 'win-windows.ps1') $current.ProcessId
    }
    'backdrop' {
        & $PSCommandPath backdrop-off
        New-Item -ItemType Directory -Force $root | Out-Null
        $color = if ($Rest) { $Rest[0] } else { '#d9dee4' }
        $form = "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; [Windows.Forms.Application]::EnableVisualStyles(); " +
            "`$f = New-Object Windows.Forms.Form; `$f.Text = 'Perry lab backdrop'; `$f.FormBorderStyle = 'None'; `$f.ShowInTaskbar = `$false; " +
            "`$f.StartPosition = 'Manual'; `$f.Bounds = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea; " +
            "`$f.BackColor = [Drawing.ColorTranslator]::FromHtml('$color'); " +
            "`$f.Add_Shown({ `$f.TopMost = `$true; `$f.TopMost = `$false }); [Windows.Forms.Application]::Run(`$f)"
        $started = Start-Process powershell.exe -ArgumentList '-NoProfile', '-WindowStyle', 'Hidden', '-Command', $form -PassThru
        Set-Content -Path "$root\backdrop.pid" -Value $started.Id
        . $labLibrary
        [PerryLab]::Register($started.Id, 'backdrop')
        Start-Sleep -Milliseconds 1500
        "backdrop pid=$($started.Id)"
    }
    'backdrop-off' {
        if (Test-Path "$root\backdrop.pid") {
            $id = [int](Get-Content "$root\backdrop.pid")
            $process = Get-CimInstance Win32_Process -Filter "ProcessId = $id"
            if ($process -and $process.CommandLine -like '*Perry lab backdrop*') { Stop-Process -Id $id -Force }
            Remove-Item "$root\backdrop.pid"
        }
    }
    'guard-start' {
        . $labLibrary
        Add-Type -AssemblyName System.Windows.Forms
        $quiet = if ($env:PERRY_LAB_QUIET_SECONDS) { [int]$env:PERRY_LAB_QUIET_SECONDS } else { 600 }
        if (-not $env:PERRY_LAB_DRIVER) { "guard: refused: PERRY_LAB_DRIVER names no driver process"; exit 5 }
        $deadline = if ($env:PERRY_LAB_DEADLINE_SECONDS) { [int]$env:PERRY_LAB_DEADLINE_SECONDS } else { 1800 }
        New-Item -ItemType Directory -Force $root | Out-Null
        $left = [PerryLab]::Leftovers()
        if ($left) { "guard: refused: a previous run left processes of ours running ($left); run win-cleanup.ps1"; exit 5 }
        $why = [PerryLab]::StartViolation($quiet * 1000)
        if ($why) { "guard: refused: $why"; exit 5 }
        $quietWas = [PerryLab]::QuietMilliseconds()
        [IO.File]::WriteAllText([PerryLab]::PidsFile, '')
        [PerryLab]::Register([int]$env:PERRY_LAB_DRIVER, 'driver')
        & $PSCommandPath backdrop | Out-Null
        $area = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
        $x = $area.X + [int]($area.Width / 2); $y = $area.Bottom - 40
        for ($i = 0; -not [PerryLab]::PointBelongsToLab($x, $y) -and $i -lt 50; $i++) { Start-Sleep -Milliseconds 200 }
        if (-not [PerryLab]::PointBelongsToLab($x, $y)) { & $PSCommandPath backdrop-off; "guard: refused: another window covers the backdrop at $x,$y"; exit 5 }
        $env:PERRY_LAB_GUARD_BOOTSTRAP = '1'
        & (Join-Path $here 'win-input.ps1') click $x $y
        Remove-Item Env:PERRY_LAB_GUARD_BOOTSTRAP
        for ($i = 0; ($why = [PerryLab]::ForegroundViolation()) -and $i -lt 30; $i++) { Start-Sleep -Milliseconds 100 }
        if ($why) { & $PSCommandPath backdrop-off; "guard: refused: $why"; exit 5 }
        $watch = Start-Process powershell.exe -PassThru -ArgumentList '-NoProfile', '-WindowStyle', 'Hidden', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $here 'win-guard-watch.ps1'), '1500'
        [PerryLab]::Activate($watch.Id, $watch.StartTime.ToFileTimeUtc(), $quietWas, [int]$env:PERRY_LAB_DRIVER, $deadline)
        Start-Sleep -Seconds 3
        $why = [PerryLab]::StepViolation()
        if ($why) { & $PSCommandPath guard-stop; & $PSCommandPath backdrop-off; "guard: refused: $why"; exit 5 }
        "guard: on, watchdog pid=$($watch.Id), quiet for $quietWas ms"
    }
    'guard-step' {
        . $labLibrary
        $why = [PerryLab]::StepViolation()
        if ($why) { "guard: $why"; exit 5 }
    }
    'guard-stop' {
        . $labLibrary
        [PerryLab]::Stop()
    }
    'guard-clear' {
        . $labLibrary
        Remove-Item -Force -ErrorAction SilentlyContinue ([PerryLab]::AbortFile)
    }
    'register' {
        . $labLibrary
        [PerryLab]::Register([int]$Rest[0], $Rest[1])
    }
    'pid' {
        (Get-PerryProcess).ProcessId
    }
    'session' {
        $events = @{ suspend = 0x218, 4; resume = 0x218, 0x12; lock = 0x2B1, 7; unlock = 0x2B1, 8 }
        if (-not $Rest -or -not $events.ContainsKey($Rest[0])) { throw 'usage: perry-drive.ps1 session <suspend|resume|lock|unlock>' }
        $perry = Get-PerryProcess
        if (-not $perry) { throw 'Perry is not running' }
        Add-Type @'
using System; using System.Runtime.InteropServices;
public static class PerryLabSession {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    public static int Post(uint pid, uint message, int code) {
        int posted = 0;
        for (IntPtr window = FindWindowExW(new IntPtr(-3), IntPtr.Zero, "PerrySessionMonitor", null); window != IntPtr.Zero;
             window = FindWindowExW(new IntPtr(-3), window, "PerrySessionMonitor", null)) {
            uint owner; GetWindowThreadProcessId(window, out owner);
            if (owner == pid && PostMessageW(window, message, new IntPtr(code), IntPtr.Zero)) posted++;
        }
        return posted;
    }
}
'@
        $message, $code = $events[$Rest[0]]
        "posted=$([PerryLabSession]::Post([uint32]$perry.ProcessId, [uint32]$message, $code))"
    }
    'quit' {
        $current = Get-PerryProcess
        if (-not $current) { exit 0 }
        Add-Control '{"type":"quit"}'
        for ($i = 0; $i -lt 40; $i++) {
            if (-not (Get-Process -Id $current.ProcessId -ErrorAction SilentlyContinue)) { exit 0 }
            Start-Sleep -Milliseconds 250
        }
        Stop-Process -Id $current.ProcessId -Force -ErrorAction SilentlyContinue
    }
    default {
        Write-Error 'usage: perry-drive.ps1 {setup|reset|launch [args]|open|post <json>|wait-state <expr> [seconds]|shot <name> [x y w h]|windows|backdrop [color]|backdrop-off|pid|quit|guard-start|guard-step|guard-stop|guard-clear|register <pid> <name>|session <suspend|resume|lock|unlock>}'
        exit 2
    }
}
