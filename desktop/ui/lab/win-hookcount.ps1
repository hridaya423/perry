# Counts low-level keyboard hook calls in a process of its own for <seconds>, writing one tick count
# per call (never the key) to <file>. Tells a hook that Windows skips from keys that never came.
# win-hookcount.ps1 <file> <seconds>
param([Parameter(Mandatory)][string]$Path, [int]$Seconds = 30)
Add-Type @'
using System; using System.IO; using System.Runtime.InteropServices; using System.Windows.Forms;
public static class PerryLabHookCount {
    delegate IntPtr Proc(int code, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] static extern IntPtr SetWindowsHookEx(int id, Proc proc, IntPtr module, uint thread);
    [DllImport("user32.dll")] static extern IntPtr CallNextHookEx(IntPtr hook, int code, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] static extern bool UnhookWindowsHookEx(IntPtr hook);
    [DllImport("kernel32.dll")] static extern IntPtr GetModuleHandle(string name);
    static Proc proc; static StreamWriter log;
    public static void Run(string path, int seconds) {
        log = new StreamWriter(path) { AutoFlush = true };
        proc = (code, w, l) => { log.WriteLine(Environment.TickCount); return CallNextHookEx(IntPtr.Zero, code, w, l); };
        IntPtr hook = SetWindowsHookEx(13, proc, GetModuleHandle(null), 0);
        var timer = new Timer { Interval = seconds * 1000 };
        timer.Tick += (s, e) => Application.ExitThread();
        timer.Start();
        Application.Run();
        UnhookWindowsHookEx(hook);
        log.Dispose();
    }
}
'@ -ReferencedAssemblies System.Windows.Forms
[PerryLabHookCount]::Run($Path, $Seconds)
