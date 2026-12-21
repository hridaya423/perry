# Open Terminal drill helpers. Window titles are hashed so no person's window text reaches the evidence.
# win-terminal.ps1 snapshot                 every top-level window and every terminal or shell process, as JSON
# win-terminal.ps1 button <pid> <name>      scrolls the named button of process <pid> into view and prints "x y"
# win-terminal.ps1 cwd <pid>                the working folder of process <pid>
# win-terminal.ps1 close <hwnd>             posts WM_CLOSE to one window
# win-terminal.ps1 behavior                 Windows Terminal's windowingBehavior setting, or "default"
param([Parameter(Position = 0, Mandatory)][string]$Command, [Parameter(Position = 1, ValueFromRemainingArguments)][string[]]$Rest)
$ErrorActionPreference = 'Stop'
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class PerryLabTerminal {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] struct BASIC { public IntPtr Reserved1; public IntPtr Peb; public IntPtr Reserved2a; public IntPtr Reserved2b; public IntPtr Pid; public IntPtr Parent; }
    delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lParam);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr hwnd, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll")] static extern bool ReadProcessMemory(IntPtr process, IntPtr address, byte[] buffer, IntPtr size, out IntPtr read);
    [DllImport("ntdll.dll")] static extern int NtQueryInformationProcess(IntPtr process, int kind, ref BASIC info, int size, out int length);
    public static List<object[]> Windows() {
        SetProcessDpiAwarenessContext(new IntPtr(-4));
        var rows = new List<object[]>();
        EnumWindows((hwnd, _) => {
            if (!IsWindowVisible(hwnd)) return true;
            uint pid; GetWindowThreadProcessId(hwnd, out pid);
            RECT r; GetWindowRect(hwnd, out r);
            var title = new StringBuilder(512); GetWindowText(hwnd, title, 512);
            var cls = new StringBuilder(256); GetClassName(hwnd, cls, 256);
            rows.Add(new object[] { hwnd.ToInt64(), (int)pid, cls.ToString(), title.ToString(), String.Format("{0},{1},{2},{3}", r.Left, r.Top, r.Right, r.Bottom) });
            return true;
        }, IntPtr.Zero);
        return rows;
    }
    static byte[] Read(IntPtr process, long address, int size) {
        var buffer = new byte[size]; IntPtr read;
        if (!ReadProcessMemory(process, new IntPtr(address), buffer, new IntPtr(size), out read)) throw new Exception("ReadProcessMemory failed: " + Marshal.GetLastWin32Error());
        return buffer;
    }
    public static string WorkingFolder(int pid) {
        IntPtr process = OpenProcess(0x0410, false, pid);
        if (process == IntPtr.Zero) throw new Exception("OpenProcess failed: " + Marshal.GetLastWin32Error());
        try {
            var info = new BASIC(); int length;
            int status = NtQueryInformationProcess(process, 0, ref info, Marshal.SizeOf(typeof(BASIC)), out length);
            if (status != 0) throw new Exception("NtQueryInformationProcess: " + status);
            long parameters = BitConverter.ToInt64(Read(process, info.Peb.ToInt64() + 0x20, 8), 0);
            var current = Read(process, parameters + 0x38, 16);
            int bytes = BitConverter.ToUInt16(current, 0);
            long buffer = BitConverter.ToInt64(current, 8);
            return Encoding.Unicode.GetString(Read(process, buffer, bytes));
        } finally { CloseHandle(process); }
    }
    public static void Aware() { SetProcessDpiAwarenessContext(new IntPtr(-4)); }
    public static bool Close(long hwnd) { return PostMessage(new IntPtr(hwnd), 0x0010, IntPtr.Zero, IntPtr.Zero); }
}
'@

function Get-Hash([string]$text) {
    $sha = [Security.Cryptography.SHA256]::Create()
    -join ($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($text))[0..7] | ForEach-Object { $_.ToString('x2') })
}

switch ($Command) {
    'snapshot' {
        $names = @{}
        Get-CimInstance Win32_Process | ForEach-Object { $names[[int]$_.ProcessId] = $_.Name }
        $windows = foreach ($row in [PerryLabTerminal]::Windows()) {
            [ordered]@{ hwnd = $row[0]; pid = $row[1]; process = $names[$row[1]]; class = $row[2]; title = (Get-Hash $row[3]); rect = $row[4] }
        }
        $shells = 'WindowsTerminal.exe', 'OpenConsole.exe', 'conhost.exe', 'cmd.exe', 'powershell.exe', 'pwsh.exe', 'wt.exe'
        $processes = Get-CimInstance Win32_Process | Where-Object { $shells -contains $_.Name } | ForEach-Object {
            [ordered]@{ pid = [int]$_.ProcessId; parent = [int]$_.ParentProcessId; name = $_.Name; session = [int]$_.SessionId; created = $_.CreationDate.ToString('o') }
        }
        [ordered]@{ windows = @($windows); processes = @($processes) } | ConvertTo-Json -Depth 4 -Compress
    }
    'button' {
        [PerryLabTerminal]::Aware()
        Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
        $owner = [int]$Rest[0]
        $name = ($Rest[1..($Rest.Count - 1)] -join ' ')
        $condition = New-Object Windows.Automation.AndCondition @(
            (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ProcessIdProperty), $owner),
            (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ControlTypeProperty), ([Windows.Automation.ControlType]::Window)))
        $found = $null
        foreach ($window in [Windows.Automation.AutomationElement]::RootElement.FindAll([Windows.Automation.TreeScope]::Children, $condition)) {
            $match = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), $name
            $found = $window.FindFirst([Windows.Automation.TreeScope]::Descendants, $match)
            if ($found) { break }
        }
        if (-not $found) { throw "no element named '$name' in process $owner" }
        $scroll = $null
        if ($found.TryGetCurrentPattern([Windows.Automation.ScrollItemPattern]::Pattern, [ref]$scroll)) { $scroll.ScrollIntoView(); Start-Sleep -Milliseconds 600 }
        $box = $found.Current.BoundingRectangle
        '{0} {1}' -f [int]($box.X + $box.Width / 2), [int]($box.Y + $box.Height / 2)
    }
    'cwd' { [PerryLabTerminal]::WorkingFolder([int]$Rest[0]) }
    'close' { [PerryLabTerminal]::Close([long]$Rest[0]) }
    'behavior' {
        $settings = Get-ChildItem "$env:SystemDrive\Users\$env:USERNAME\AppData\Local\Packages\Microsoft.WindowsTerminal*\LocalState\settings.json" -ErrorAction SilentlyContinue | Select-Object -First 1
        if (-not $settings) { 'default'; break }
        $match = Select-String -Path $settings.FullName -Pattern '"windowingBehavior"\s*:\s*"([^"]+)"' | Select-Object -First 1
        if ($match) { $match.Matches[0].Groups[1].Value } else { 'default' }
    }
    default { throw 'usage: win-terminal.ps1 snapshot|button|cwd|close|behavior' }
}
