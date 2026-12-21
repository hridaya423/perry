# Prints the foreground window: handle, owning process, title.
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class PerryLabForeground {
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    public static string Describe() {
        var hwnd = GetForegroundWindow(); uint pid; GetWindowThreadProcessId(hwnd, out pid);
        var title = new StringBuilder(256); GetWindowText(hwnd, title, 256);
        return String.Format("0x{0:x} pid={1} title={2}", hwnd.ToInt64(), pid, title);
    }
}
'@
[PerryLabForeground]::Describe()
