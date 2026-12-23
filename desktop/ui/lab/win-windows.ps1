# Lists a process's top-level windows: handle, visibility, extended styles, rectangle in physical pixels.
# win-windows.ps1 <pid>
param([Parameter(Mandatory)][int]$ProcessId)
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class PerryLabWindows {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lParam);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr hwnd, int index);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] static extern bool GetWindowDisplayAffinity(IntPtr hwnd, out uint affinity);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    public static List<string> List(uint owner) {
        SetProcessDpiAwarenessContext(new IntPtr(-4));
        var rows = new List<string>();
        EnumWindows((hwnd, _) => {
            uint pid; GetWindowThreadProcessId(hwnd, out pid);
            if (pid != owner) return true;
            RECT r; GetWindowRect(hwnd, out r);
            var title = new StringBuilder(256); GetWindowText(hwnd, title, 256);
            var cls = new StringBuilder(256); GetClassName(hwnd, cls, 256);
            uint affinity; GetWindowDisplayAffinity(hwnd, out affinity);
            rows.Add(String.Format("0x{0:x} visible={1} exstyle=0x{2:x8} affinity=0x{3:x} rect={4},{5} {6}x{7} class={8} title={9}",
                hwnd.ToInt64(), IsWindowVisible(hwnd), GetWindowLong(hwnd, -20), affinity, r.Left, r.Top, r.Right - r.Left, r.Bottom - r.Top, cls, title));
            return true;
        }, IntPtr.Zero);
        return rows;
    }
}
'@
[PerryLabWindows]::List([uint32]$ProcessId)
