# Prints the integrity level of each given process and of the process that owns the keyboard focus.
# win-integrity.ps1 <pid>...
param([Parameter(ValueFromRemainingArguments)][int[]]$Ids)
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class PerryLabIntegrity {
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int l, t, r, b; }
    [StructLayout(LayoutKind.Sequential)] struct GUITHREADINFO { public int size, flags; public IntPtr active, focus, capture, menuOwner, moveSize, caret; public RECT caretRect; }
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("advapi32.dll")] static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
    [DllImport("advapi32.dll")] static extern bool GetTokenInformation(IntPtr token, int kind, IntPtr data, int length, out int needed);
    [DllImport("advapi32.dll")] static extern IntPtr GetSidSubAuthorityCount(IntPtr sid);
    [DllImport("advapi32.dll")] static extern IntPtr GetSidSubAuthority(IntPtr sid, uint index);
    public static int FocusPid() {
        var info = new GUITHREADINFO { size = Marshal.SizeOf(typeof(GUITHREADINFO)) };
        if (!GetGUIThreadInfo(0, ref info)) return 0;
        uint pid; GetWindowThreadProcessId(info.focus != IntPtr.Zero ? info.focus : info.active, out pid);
        return (int)pid;
    }
    public static string Level(int pid) {
        IntPtr process = OpenProcess(0x1000, false, pid), token;
        if (process == IntPtr.Zero) return "unknown";
        try {
            if (!OpenProcessToken(process, 0x8, out token)) return "unknown";
            int needed; GetTokenInformation(token, 25, IntPtr.Zero, 0, out needed);
            IntPtr data = Marshal.AllocHGlobal(needed);
            try {
                if (!GetTokenInformation(token, 25, data, needed, out needed)) return "unknown";
                IntPtr sid = Marshal.ReadIntPtr(data);
                int count = Marshal.ReadByte(GetSidSubAuthorityCount(sid));
                int rid = Marshal.ReadInt32(GetSidSubAuthority(sid, (uint)(count - 1)));
                return rid >= 0x4000 ? "system" : rid >= 0x3000 ? "high" : rid >= 0x2000 ? "medium" : rid >= 0x1000 ? "low" : "untrusted";
            } finally { Marshal.FreeHGlobal(data); CloseHandle(token); }
        } finally { CloseHandle(process); }
    }
}
'@
$focus = [PerryLabIntegrity]::FocusPid()
$name = (Get-Process -Id $focus -ErrorAction SilentlyContinue).ProcessName
"focus pid=$focus name=$name level=$([PerryLabIntegrity]::Level($focus))"
foreach ($id in $Ids) { "pid=$id name=$((Get-Process -Id $id -ErrorAction SilentlyContinue).ProcessName) level=$([PerryLabIntegrity]::Level($id))" }
