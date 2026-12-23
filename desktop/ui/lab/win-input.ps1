# Sends real input in the desktop session through SendInput. Coordinates are physical pixels.
# win-input.ps1 move <x> <y> | click <x> <y> [right] | scroll <x> <y> <notches down> | down <key>... | up <key>... | keys <key>... | type <text> | cursor
#               tap <key>... | typevk <lowercase letters, digits, spaces> | doubletap <key> | circle <cx> <cy> <rx> <ry> | tray <pid> [left|right]
# Keys: lctrl rctrl lalt ralt lshift rshift lwin enter esc tab space back up down left right f1..f12, or one character.
# Every command but cursor runs only inside a guarded drill (perry-drive.ps1 guard-start) while the
# foreground belongs to the lab, and a click only onto a lab window.
param([Parameter(Position = 0, Mandatory)][string]$Command, [Parameter(Position = 1, ValueFromRemainingArguments)][string[]]$Rest)
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class PerryLabInput {
    [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint data, flags, time; public IntPtr extra; }
    [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort vk, scan; public uint flags, time; public IntPtr extra; }
    [StructLayout(LayoutKind.Explicit)] struct UNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public UNION u; }
    [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern bool GetCursorPos(out POINT point);
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    static PerryLabInput() { SetProcessDpiAwarenessContext(new IntPtr(-4)); }
    static void Send(INPUT input) {
        if (SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT))) != 1) throw new Exception("SendInput failed: " + Marshal.GetLastWin32Error());
    }
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    public static void Move(int x, int y) {
        POINT from; GetCursorPos(out from);
        for (int step = 1; step <= 8; step++) {
            MoveTo(from.X + (x - from.X) * step / 8, from.Y + (y - from.Y) * step / 8);
            System.Threading.Thread.Sleep(12);
        }
    }
    public static void MoveTo(int x, int y) {
        int width = GetSystemMetrics(78), height = GetSystemMetrics(79), left = GetSystemMetrics(76), top = GetSystemMetrics(77);
        var input = new INPUT { type = 0 };
        input.u.mi.dx = (int)Math.Round((x - left) * 65535.0 / (width - 1));
        input.u.mi.dy = (int)Math.Round((y - top) * 65535.0 / (height - 1));
        input.u.mi.flags = 0x0001 | 0x8000 | 0x4000;
        Send(input);
    }
    public static void Button(bool right, bool down) {
        var input = new INPUT { type = 0 };
        input.u.mi.flags = right ? (down ? 0x0008u : 0x0010u) : (down ? 0x0002u : 0x0004u);
        Send(input);
    }
    public static void Wheel(int notches) {
        var input = new INPUT { type = 0 };
        input.u.mi.data = unchecked((uint)(notches * 120));
        input.u.mi.flags = 0x0800u;
        Send(input);
    }
    public static void Key(ushort vk, bool down) {
        var input = new INPUT { type = 1 };
        input.u.ki.vk = vk;
        input.u.ki.flags = (down ? 0u : 0x0002u) | (IsExtended(vk) ? 0x0001u : 0u);
        Send(input);
    }
    public static void Char(char c) {
        foreach (var down in new[] { true, false }) {
            var input = new INPUT { type = 1 };
            input.u.ki.scan = c;
            input.u.ki.flags = 0x0004u | (down ? 0u : 0x0002u);
            Send(input);
        }
    }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string className, string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    public static bool Tray(uint owner, bool left) {
        foreach (var parent in new[] { IntPtr.Zero, new IntPtr(-3) }) {
            for (IntPtr window = FindWindowEx(parent, IntPtr.Zero, "tray_icon_app", null); window != IntPtr.Zero; window = FindWindowEx(parent, window, "tray_icon_app", null)) {
                uint pid; GetWindowThreadProcessId(window, out pid);
                if (pid != owner) continue;
                PostMessage(window, 6002, IntPtr.Zero, new IntPtr(left ? 0x0201 : 0x0204));
                PostMessage(window, 6002, IntPtr.Zero, new IntPtr(left ? 0x0202 : 0x0205));
                return true;
            }
        }
        return false;
    }
    public static string Cursor() { POINT p; GetCursorPos(out p); return p.X + "," + p.Y; }
    static bool IsExtended(ushort vk) { return vk == 0xA3 || vk == 0xA5 || (vk >= 0x21 && vk <= 0x28) || vk == 0x5B || vk == 0x2D || vk == 0x2E; }
}
'@
if ($Command -ne 'cursor') {
    . (Join-Path $PSScriptRoot 'win-lab.ps1')
    $why = if ($env:PERRY_LAB_GUARD_BOOTSTRAP -ne '1') { [PerryLab]::StepViolation() }
    $point = if ($Command -eq 'circle') { @(([int]$Rest[0] + [int]$Rest[2]), [int]$Rest[1]) } elseif ($Command -in 'click', 'scroll') { @([int]$Rest[0], [int]$Rest[1]) }
    if (-not $why -and $point -and -not [PerryLab]::PointBelongsToLab($point[0], $point[1])) {
        $why = "the point $($point[0]),$($point[1]) is not on a lab window ($([PerryLab]::DescribePoint($point[0], $point[1])))"
    }
    if ($why) { throw "guard: $why" }
}
$codes = @{ lctrl = 0xA2; rctrl = 0xA3; lalt = 0xA4; ralt = 0xA5; lshift = 0xA0; rshift = 0xA1; lwin = 0x5B; enter = 0x0D; esc = 0x1B; tab = 0x09; space = 0x20; back = 0x08; up = 0x26; down = 0x28; left = 0x25; right = 0x27; delete = 0x2E; ',' = 0xBC; '.' = 0xBE; '/' = 0xBF; ';' = 0xBA; '-' = 0xBD; '=' = 0xBB }
function Get-KeyCode([string]$Name) {
    if ($codes.ContainsKey($Name)) { return [uint16]$codes[$Name] }
    if ($Name -match '^f(\d+)$') { return [uint16](0x6F + [int]$Matches[1]) }
    if ($Name.Length -eq 1) { return [uint16][char]$Name.ToUpper() }
    throw "unknown key $Name"
}
switch ($Command) {
    'move' { [PerryLabInput]::Move([int]$Rest[0], [int]$Rest[1]) }
    'click' {
        [PerryLabInput]::Move([int]$Rest[0], [int]$Rest[1]); Start-Sleep -Milliseconds 60
        $right = $Rest.Count -gt 2 -and $Rest[2] -eq 'right'
        [PerryLabInput]::Button($right, $true); Start-Sleep -Milliseconds 40; [PerryLabInput]::Button($right, $false)
    }
    'scroll' {
        [PerryLabInput]::Move([int]$Rest[0], [int]$Rest[1]); Start-Sleep -Milliseconds 60
        foreach ($step in 1..([Math]::Abs([int]$Rest[2]))) { [PerryLabInput]::Wheel([Math]::Sign(-[int]$Rest[2])); Start-Sleep -Milliseconds 40 }
    }
    'down' { foreach ($key in $Rest) { [PerryLabInput]::Key((Get-KeyCode $key), $true); Start-Sleep -Milliseconds 30 } }
    'up' { foreach ($key in $Rest) { [PerryLabInput]::Key((Get-KeyCode $key), $false); Start-Sleep -Milliseconds 30 } }
    'keys' {
        foreach ($key in $Rest) { [PerryLabInput]::Key((Get-KeyCode $key), $true); Start-Sleep -Milliseconds 30 }
        [array]::Reverse($Rest)
        foreach ($key in $Rest) { [PerryLabInput]::Key((Get-KeyCode $key), $false); Start-Sleep -Milliseconds 30 }
    }
    'type' { foreach ($c in ($Rest -join ' ').ToCharArray()) { [PerryLabInput]::Char($c); Start-Sleep -Milliseconds 25 } }
    'cursor' { [PerryLabInput]::Cursor() }
    'tap' {
        $codes = @($Rest | ForEach-Object { Get-KeyCode $_ })
        foreach ($code in $codes) { [PerryLabInput]::Key($code, $true); Start-Sleep -Milliseconds 20 }
        Start-Sleep -Milliseconds 120
        [array]::Reverse($codes)
        foreach ($code in $codes) { [PerryLabInput]::Key($code, $false); Start-Sleep -Milliseconds 20 }
    }
    'typevk' { foreach ($c in ($Rest -join ' ').ToCharArray()) { $code = Get-KeyCode $(if ($c -eq ' ') { 'space' } else { [string]$c }); [PerryLabInput]::Key($code, $true); Start-Sleep -Milliseconds 30; [PerryLabInput]::Key($code, $false); Start-Sleep -Milliseconds 60 } }
    'doubletap' {
        $code = Get-KeyCode $Rest[0]
        foreach ($i in 1, 2) { [PerryLabInput]::Key($code, $true); Start-Sleep -Milliseconds 50; [PerryLabInput]::Key($code, $false); Start-Sleep -Milliseconds 120 }
    }
    'circle' {
        $cx = [int]$Rest[0]; $cy = [int]$Rest[1]; $rx = [int]$Rest[2]; $ry = [int]$Rest[3]
        [PerryLabInput]::Move($cx + $rx, $cy); Start-Sleep -Milliseconds 80
        [PerryLabInput]::Button($false, $true)
        for ($step = 1; $step -le 40; $step++) {
            $angle = $step / 40 * 2 * [Math]::PI
            [PerryLabInput]::MoveTo([int]($cx + $rx * [Math]::Cos($angle)), [int]($cy + $ry * [Math]::Sin($angle))); Start-Sleep -Milliseconds 10
        }
        [PerryLabInput]::Button($false, $false)
    }
    'tray' {
        $process = Get-Process -Id ([int]$Rest[0])
        . (Join-Path $PSScriptRoot 'win-lab.ps1')
        if (-not [PerryLab]::LabPids().Contains([uint32]$process.Id)) { throw "guard: pid $($Rest[0]) is not a lab process" }
        if (-not [PerryLabInput]::Tray([uint32]$process.Id, $Rest.Count -gt 1 -and $Rest[1] -eq 'left')) { throw "no tray icon window for pid $($Rest[0])" }
    }
    default { throw "usage: win-input.ps1 move|click|down|up|keys|type|cursor|tap|typevk|doubletap|circle|tray" }
}
