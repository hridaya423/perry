using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;

public static class PerryLab {
    public static readonly string Root = Environment.GetEnvironmentVariable("PERRY_LAB_ROOT") ?? @"D:\perry-desktop\ui-lab";
    public static string PidsFile { get { return Path.Combine(Root, "lab.pids"); } }
    public static string AbortFile { get { return Path.Combine(Root, "guard.abort"); } }
    public static string ActiveFile { get { return Path.Combine(Root, "guard.active"); } }
    public static string LastFile { get { return Path.Combine(Root, "guard.last"); } }

    [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint size, time; }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct PROCESSENTRY32 {
        public uint size, usage, id; public IntPtr heap; public uint module, threads, parent; public int priority; public uint flags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string exe;
    }
    delegate bool EnumProc(IntPtr window, IntPtr parameter);
    delegate IntPtr HookProc(int code, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO info);
    [DllImport("user32.dll", SetLastError = true)] static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "GetUserObjectInformationW")]
    static extern bool GetUserObjectInformation(IntPtr handle, int index, StringBuilder info, int length, out int needed);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc callback, IntPtr parameter);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr window);
    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr window, int index);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out RECT rect);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr window, uint flags);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out RECT value, int size);
    [DllImport("dwmapi.dll", EntryPoint = "DwmGetWindowAttribute")] static extern int DwmGetCloaked(IntPtr window, int attribute, out int value, int size);
    [DllImport("user32.dll", SetLastError = true)] static extern IntPtr SetWindowsHookEx(int id, HookProc procedure, IntPtr module, uint thread);
    [DllImport("user32.dll")] static extern IntPtr CallNextHookEx(IntPtr hook, int code, IntPtr wParam, IntPtr lParam);
    [DllImport("kernel32.dll")] static extern IntPtr GetModuleHandle(string name);
    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr CreateToolhelp32Snapshot(uint flags, uint pid);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, EntryPoint = "Process32FirstW")] static extern bool Process32First(IntPtr snapshot, ref PROCESSENTRY32 entry);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, EntryPoint = "Process32NextW")] static extern bool Process32Next(IntPtr snapshot, ref PROCESSENTRY32 entry);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);

    static PerryLab() { SetProcessDpiAwarenessContext(new IntPtr(-4)); }

    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")] static extern bool GetProcessTimes(IntPtr process, out long creation, out long exit, out long kernel, out long user);
    [DllImport("kernel32.dll")] static extern bool GetExitCodeProcess(IntPtr process, out uint code);

    static long StartTime(uint pid) {
        if (pid == 0) return -1;
        IntPtr process = OpenProcess(0x1000, false, pid);
        if (process == IntPtr.Zero) return -1;
        try {
            long creation, exit, kernel, user; uint code;
            if (!GetProcessTimes(process, out creation, out exit, out kernel, out user)) return -1;
            if (GetExitCodeProcess(process, out code) && code != 259) return -1;
            return creation;
        } finally { CloseHandle(process); }
    }

    class Entry { public uint Pid; public long Start, Seen, Died; public string Name; }

    static T Locked<T>(Func<T> body) {
        using (var mutex = new System.Threading.Mutex(false, @"Local\PerryLabPids")) {
            try { mutex.WaitOne(); } catch (System.Threading.AbandonedMutexException) { }
            try { return body(); } finally { mutex.ReleaseMutex(); }
        }
    }

    static List<Entry> Read() {
        var entries = new List<Entry>();
        if (!File.Exists(PidsFile)) return entries;
        foreach (var line in File.ReadAllLines(PidsFile)) {
            var parts = line.Split(' ');
            uint pid; long start;
            if (parts.Length < 3 || !uint.TryParse(parts[0], out pid) || !long.TryParse(parts[1], out start)) continue;
            var entry = new Entry { Pid = pid, Start = start, Name = parts[2] };
            for (int i = 3; i < parts.Length; i++) {
                if (parts[i].StartsWith("seen=")) long.TryParse(parts[i].Substring(5), out entry.Seen);
                if (parts[i].StartsWith("died=")) long.TryParse(parts[i].Substring(5), out entry.Died);
            }
            entries.Add(entry);
        }
        return entries;
    }

    static void Write(List<Entry> entries) {
        var text = new StringBuilder();
        foreach (var entry in entries) {
            text.Append(entry.Pid).Append(' ').Append(entry.Start).Append(' ').Append(entry.Name.Replace(' ', '_'));
            if (entry.Seen != 0) text.Append(" seen=").Append(entry.Seen);
            if (entry.Died != 0) text.Append(" died=").Append(entry.Died);
            text.Append("\r\n");
        }
        File.WriteAllText(PidsFile, text.ToString());
    }

    public static void Register(int pid, string name) {
        long start = StartTime((uint)pid);
        if (start < 0) throw new Exception("process " + pid + " is not running");
        Locked(() => {
            var entries = Read();
            if (!entries.Exists(e => e.Pid == (uint)pid && e.Start == start)) entries.Add(new Entry { Pid = (uint)pid, Start = start, Seen = DateTime.UtcNow.ToFileTimeUtc(), Name = name });
            Write(entries);
            return true;
        });
    }

    static List<KeyValuePair<uint, uint>> Parents() {
        var parents = new List<KeyValuePair<uint, uint>>();
        IntPtr snapshot = CreateToolhelp32Snapshot(2, 0);
        var entry = new PROCESSENTRY32 { size = (uint)Marshal.SizeOf(typeof(PROCESSENTRY32)) };
        for (bool more = Process32First(snapshot, ref entry); more; more = Process32Next(snapshot, ref entry)) {
            parents.Add(new KeyValuePair<uint, uint>(entry.id, entry.parent));
        }
        CloseHandle(snapshot);
        return parents;
    }

    static List<Entry> Grow(List<Entry> entries, out bool changed) {
        changed = false;
        long now = DateTime.UtcNow.ToFileTimeUtc();
        foreach (var entry in entries) {
            if (entry.Died != 0) continue;
            if (StartTime(entry.Pid) == entry.Start) {
                if (now - entry.Seen > 10000000) { entry.Seen = now; changed = true; }
            } else {
                entry.Died = Math.Max(entry.Seen, entry.Start) + 20000000;
                changed = true;
            }
        }
        var parents = Parents();
        for (bool grew = true; grew;) {
            grew = false;
            foreach (var pair in parents) {
                long start = -2;
                bool known = false;
                foreach (var entry in entries) {
                    if (entry.Pid != pair.Key) continue;
                    if (start == -2) start = StartTime(pair.Key);
                    if (entry.Start == start) { known = true; break; }
                }
                if (known) continue;
                foreach (var parent in entries) {
                    if (parent.Pid != pair.Value) continue;
                    if (start == -2) start = StartTime(pair.Key);
                    if (start < 0 || start < parent.Start) continue;
                    if (parent.Died != 0 && start > parent.Died) continue;
                    if (parent.Died == 0 && StartTime(parent.Pid) != parent.Start) continue;
                    entries.Add(new Entry { Pid = pair.Key, Start = start, Seen = now, Name = "child-of-" + parent.Pid });
                    grew = true; changed = true;
                    break;
                }
            }
        }
        if (entries.RemoveAll(e => e.Died != 0 && now - e.Died > 600000000) > 0) changed = true;
        return entries;
    }

    public static void Track() {
        Locked(() => {
            bool changed;
            var entries = Grow(Read(), out changed);
            if (changed) Write(entries);
            return true;
        });
    }

    public static HashSet<uint> LabPids() {
        bool changed;
        var entries = Locked(() => Grow(Read(), out changed));
        var live = new HashSet<uint>();
        foreach (var entry in entries) if (entry.Died == 0 && StartTime(entry.Pid) == entry.Start) live.Add(entry.Pid);
        return live;
    }

    public static string Describe(HashSet<uint> pids) {
        var names = new List<string>();
        foreach (uint pid in pids) {
            try { names.Add(Process.GetProcessById((int)pid).ProcessName + " " + pid); } catch { names.Add(pid.ToString()); }
        }
        return string.Join(", ", names.ToArray());
    }

    public static string Cleanup() {
        var spared = new HashSet<uint>();
        var parents = Parents();
        for (uint pid = (uint)Process.GetCurrentProcess().Id; pid != 0 && spared.Add(pid);) {
            uint next = 0;
            foreach (var pair in parents) if (pair.Key == pid) { next = pair.Value; break; }
            pid = next;
        }
        var killed = new List<string>();
        for (int round = 0; round < 5; round++) {
            Track();
            var live = LabPids();
            live.ExceptWith(spared);
            if (live.Count == 0) break;
            foreach (uint pid in live) {
                try { var process = Process.GetProcessById((int)pid); killed.Add(process.ProcessName + " " + pid); process.Kill(); } catch { }
            }
            System.Threading.Thread.Sleep(300);
        }
        var left = LabPids();
        left.ExceptWith(spared);
        if (left.Count == 0) Locked(() => { Write(new List<Entry>()); return true; });
        return "stopped: " + (killed.Count == 0 ? "nothing" : string.Join(", ", killed.ToArray())) + (left.Count == 0 ? "; left: nothing" : "; left: " + Describe(left));
    }

    public static string Leftovers() {
        var left = LabPids();
        return left.Count == 0 ? null : Describe(left);
    }

    public static uint ForegroundPid() {
        IntPtr window = GetForegroundWindow();
        if (window == IntPtr.Zero) return 0;
        uint pid; GetWindowThreadProcessId(window, out pid);
        return pid;
    }

    public static long IdleMilliseconds() {
        var info = new LASTINPUTINFO { size = 8 };
        GetLastInputInfo(ref info);
        return (uint)Environment.TickCount - info.time;
    }

    public static bool Locked() {
        IntPtr desktop = OpenInputDesktop(0, false, 0x0001);
        if (desktop == IntPtr.Zero) return true;
        var name = new StringBuilder(256); int needed;
        GetUserObjectInformation(desktop, 2, name, name.Capacity * 2, out needed);
        CloseDesktop(desktop);
        if (!string.Equals(name.ToString(), "Default", StringComparison.OrdinalIgnoreCase)) return true;
        uint foreground = ForegroundPid();
        if (foreground == 0) return false;
        try {
            string process = Process.GetProcessById((int)foreground).ProcessName;
            return process.Equals("LockApp", StringComparison.OrdinalIgnoreCase) || process.Equals("LogonUI", StringComparison.OrdinalIgnoreCase);
        } catch { return false; }
    }

    public static long QuietMilliseconds() {
        long idle = IdleMilliseconds();
        if (!File.Exists(LastFile)) return idle;
        var parts = File.ReadAllText(LastFile).Trim().Split(' ');
        long stopped, quietSince;
        if (parts.Length < 2 || !long.TryParse(parts[0], out stopped) || !long.TryParse(parts[1], out quietSince)) return idle;
        long now = DateTime.UtcNow.ToFileTimeUtc();
        if (now - idle * 10000 > stopped + 2500000) return idle;
        return Math.Max(idle, (now - quietSince) / 10000);
    }

    public static string StartViolation(long quietMilliseconds) {
        if (File.Exists(AbortFile)) return "the last drill was aborted (" + File.ReadAllText(AbortFile).Trim() + "); confirm the desktop is free, then run guard-clear";
        if (Locked()) return "the session is locked";
        long quiet = QuietMilliseconds();
        if (quiet < quietMilliseconds) return "someone used this PC " + quiet / 1000 + " s ago; a drill needs " + quietMilliseconds / 1000 + " s without input";
        return null;
    }

    public static string LogFile { get { return Path.Combine(Root, "guard.log"); } }

    public static void Activate(int watcher, long watcherStart, long quiet, int driver, int deadlineSeconds) {
        long driverStart = StartTime((uint)driver);
        if (driverStart < 0) throw new Exception("driver process " + driver + " is not running");
        long now = DateTime.UtcNow.ToFileTimeUtc();
        File.WriteAllText(ActiveFile, watcher + " " + watcherStart + " " + (now - quiet * 10000) + " " + driver + " " + driverStart + " " + (now + deadlineSeconds * 10000000L));
    }

    static string RunViolation() {
        if (!File.Exists(ActiveFile)) return null;
        var parts = File.ReadAllText(ActiveFile).Trim().Split(' ');
        uint driver; long driverStart, deadline;
        if (parts.Length < 6 || !uint.TryParse(parts[3], out driver) || !long.TryParse(parts[4], out driverStart) || !long.TryParse(parts[5], out deadline)) return "the run named no driver process";
        if (StartTime(driver) != driverStart) return "the driver process " + driver + " ended without stopping the guard";
        if (DateTime.UtcNow.ToFileTimeUtc() > deadline) return "the run passed its deadline";
        return null;
    }

    static void Log(string line) {
        File.AppendAllText(LogFile, DateTime.Now.ToString("s") + " " + line + "\r\n");
    }

    public static void Expire(string why) {
        File.Delete(ActiveFile);
        File.Delete(LastFile);
        Log("expired: " + why + "; " + Cleanup());
    }

    public static void Stop() {
        if (File.Exists(ActiveFile) && StepViolation() == null) {
            var parts = File.ReadAllText(ActiveFile).Trim().Split(' ');
            if (parts.Length >= 3) File.WriteAllText(LastFile, DateTime.UtcNow.ToFileTimeUtc() + " " + parts[2]);
        } else {
            File.Delete(LastFile);
        }
        File.Delete(ActiveFile);
    }

    public static string ForegroundViolation() {
        if (Locked()) return "the session is locked";
        uint foreground = ForegroundPid();
        if (foreground == 0 || !LabPids().Contains(foreground)) return "the foreground window belongs to pid " + foreground + ", not to a process the lab started";
        return null;
    }

    public static string StepViolation() {
        if (File.Exists(AbortFile)) return "the drill was aborted: " + File.ReadAllText(AbortFile).Trim();
        if (!File.Exists(ActiveFile)) return "no drill guard is running (perry-drive.ps1 guard-start)";
        var parts = File.ReadAllText(ActiveFile).Trim().Split(' ');
        uint watcher; long start;
        if (parts.Length < 2 || !uint.TryParse(parts[0], out watcher) || !long.TryParse(parts[1], out start) || StartTime(watcher) != start) {
            return "the drill guard's watchdog is not running";
        }
        return ForegroundViolation();
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr window, System.Text.StringBuilder name, int count);

    public static string DescribePoint(int x, int y) {
        IntPtr window = GetAncestor(WindowFromPoint(new Point(x, y)), 2);
        uint pid; GetWindowThreadProcessId(window, out pid);
        var kind = new System.Text.StringBuilder(128); GetClassName(window, kind, 128);
        string name; try { name = Process.GetProcessById((int)pid).ProcessName; } catch { name = "?"; }
        return "pid " + pid + " " + name + ", class " + kind + (LabPids().Contains(pid) ? ", ours" : ", not ours");
    }

    public static bool PointBelongsToLab(int x, int y) {
        IntPtr window = GetAncestor(WindowFromPoint(new Point(x, y)), 2);
        uint pid; GetWindowThreadProcessId(window, out pid);
        return window != IntPtr.Zero && LabPids().Contains(pid);
    }

    public static Bitmap CaptureLab(Rectangle bounds) {
        var lab = LabPids();
        var shown = new Region(); shown.MakeEmpty();
        var covered = new Region(); covered.MakeEmpty();
        EnumWindows((window, parameter) => {
            if (!IsWindowVisible(window) || IsIconic(window)) return true;
            int cloaked;
            if (DwmGetCloaked(window, 14, out cloaked, 4) == 0 && cloaked != 0) return true;
            RECT rect;
            if (DwmGetWindowAttribute(window, 9, out rect, 16) != 0 && !GetWindowRect(window, out rect)) return true;
            var area = Rectangle.FromLTRB(rect.Left, rect.Top, rect.Right, rect.Bottom);
            if (area.Width <= 0 || area.Height <= 0) return true;
            uint pid; GetWindowThreadProcessId(window, out pid);
            bool ours = lab.Contains(pid);
            if (ours && (GetWindowLong(window, -20) & 0x20) != 0) return true;
            if (ours) { var part = new Region(area); part.Exclude(covered); shown.Union(part); part.Dispose(); }
            covered.Union(area);
            return true;
        }, IntPtr.Zero);
        var screen = new Bitmap(bounds.Width, bounds.Height);
        using (var graphics = Graphics.FromImage(screen)) graphics.CopyFromScreen(bounds.Location, Point.Empty, bounds.Size);
        var output = new Bitmap(bounds.Width, bounds.Height);
        using (var graphics = Graphics.FromImage(output)) {
            graphics.Clear(Color.Black);
            shown.Translate(-bounds.X, -bounds.Y);
            graphics.SetClip(shown, CombineMode.Replace);
            graphics.DrawImageUnscaled(screen, 0, 0);
        }
        screen.Dispose(); shown.Dispose(); covered.Dispose();
        return output;
    }

    static HookProc keyboard, mouse;
    static volatile string reason;

    public static void Watch(int graceMilliseconds) {
        keyboard = (code, wParam, lParam) => {
            if (code >= 0 && (Marshal.ReadInt32(lParam, 8) & 0x10) == 0 && reason == null) reason = "a person pressed a key";
            return CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
        };
        mouse = (code, wParam, lParam) => {
            if (code >= 0 && (Marshal.ReadInt32(lParam, 12) & 0x01) == 0 && reason == null) reason = "a person moved or clicked the mouse";
            return CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
        };
        IntPtr module = GetModuleHandle(null);
        if (SetWindowsHookEx(13, keyboard, module, 0) == IntPtr.Zero || SetWindowsHookEx(14, mouse, module, 0) == IntPtr.Zero) {
            Abort("the watchdog could not watch the keyboard and mouse");
            return;
        }
        var checker = new System.Threading.Thread(() => Check(graceMilliseconds)) { IsBackground = true };
        checker.Start();
        Application.Run();
    }

    static void Check(int graceMilliseconds) {
        bool armed = false;
        DateTime? strayForeground = null;
        while (true) {
            System.Threading.Thread.Sleep(100);
            if (!File.Exists(ActiveFile)) {
                if (armed) Environment.Exit(0);
                continue;
            }
            armed = true;
            Track();
            string expired = RunViolation();
            if (expired != null) { Expire(expired); Environment.Exit(0); }
            string why = reason;
            if (why == null && Locked()) why = "the session locked";
            if (why == null) {
                uint foreground = ForegroundPid();
                if (foreground != 0 && LabPids().Contains(foreground)) strayForeground = null;
                else if (strayForeground == null) strayForeground = DateTime.UtcNow;
                else if ((DateTime.UtcNow - strayForeground.Value).TotalMilliseconds > graceMilliseconds) why = "the foreground moved to pid " + foreground;
            }
            if (why != null) { Abort(why); Environment.Exit(0); }
        }
    }

    public static void Abort(string why) {
        File.WriteAllText(AbortFile, DateTime.Now.ToString("s") + " " + why);
        File.Delete(ActiveFile);
        File.Delete(LastFile);
        Log("aborted: " + why + "; " + Cleanup());
    }
}
