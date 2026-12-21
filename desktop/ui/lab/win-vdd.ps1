# The NOTCH-09 virtual display: one root-enumerated IddCx monitor from VirtualDrivers' Virtual Display Driver.
# win-vdd.ps1 install <inf>    adds the driver package and a Root\MttVDD device (elevated), prints the device and package
# win-vdd.ps1 remove           removes every Root\MttVDD device and the MttVDD driver package (elevated)
# win-vdd.ps1 layout           screens, taskbar and every visible top-level window rectangle, as JSON (in the person's session)
# win-vdd.ps1 restore <json>   moves windows whose rectangle changed since that layout back (in the person's session)
# win-vdd.ps1 trust <cat>      adds only the catalog's SignPath Foundation signer to LocalMachine\TrustedPublisher, prints its thumbprint
# win-vdd.ps1 untrust <thumb>  removes that certificate and fails unless it is gone
param([Parameter(Position = 0, Mandatory)][string]$Command, [Parameter(Position = 1, ValueFromRemainingArguments)][string[]]$Rest)
$ErrorActionPreference = 'Stop'
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class PerryLabVdd {
    [StructLayout(LayoutKind.Sequential)] public struct DEVINFO { public int Size; public Guid ClassGuid; public int DevInst; public IntPtr Reserved; }
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct PLACEMENT { public int Length, Flags, ShowCmd; public int MinX, MinY, MaxX, MaxY; public RECT Normal; }
    [DllImport("setupapi.dll", SetLastError = true)] static extern IntPtr SetupDiCreateDeviceInfoList(ref Guid cls, IntPtr parent);
    [DllImport("setupapi.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool SetupDiCreateDeviceInfoW(IntPtr set, string name, ref Guid cls, string description, IntPtr parent, int flags, ref DEVINFO info);
    [DllImport("setupapi.dll", SetLastError = true)] static extern bool SetupDiSetDeviceRegistryPropertyW(IntPtr set, ref DEVINFO info, int property, byte[] buffer, int size);
    [DllImport("setupapi.dll", SetLastError = true)] static extern bool SetupDiCallClassInstaller(int function, IntPtr set, ref DEVINFO info);
    [DllImport("setupapi.dll", SetLastError = true)] static extern bool SetupDiDestroyDeviceInfoList(IntPtr set);
    [DllImport("newdev.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool UpdateDriverForPlugAndPlayDevicesW(IntPtr parent, string hardwareId, string inf, int flags, out bool reboot);
    delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lParam);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowPlacement(IntPtr hwnd, ref PLACEMENT placement);
    [DllImport("user32.dll")] static extern bool SetWindowPlacement(IntPtr hwnd, ref PLACEMENT placement);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    public static string Install(string inf, string hardwareId) {
        var cls = new Guid("4D36E968-E325-11CE-BFC1-08002BE10318");
        IntPtr set = SetupDiCreateDeviceInfoList(ref cls, IntPtr.Zero);
        if (set == new IntPtr(-1)) throw new Exception("SetupDiCreateDeviceInfoList " + Marshal.GetLastWin32Error());
        try {
            var info = new DEVINFO { Size = Marshal.SizeOf(typeof(DEVINFO)) };
            if (!SetupDiCreateDeviceInfoW(set, "Display", ref cls, null, IntPtr.Zero, 1, ref info)) throw new Exception("SetupDiCreateDeviceInfo " + Marshal.GetLastWin32Error());
            var ids = Encoding.Unicode.GetBytes(hardwareId + "\0\0");
            if (!SetupDiSetDeviceRegistryPropertyW(set, ref info, 1, ids, ids.Length)) throw new Exception("SetupDiSetDeviceRegistryProperty " + Marshal.GetLastWin32Error());
            if (!SetupDiCallClassInstaller(0x19, set, ref info)) throw new Exception("DIF_REGISTERDEVICE " + Marshal.GetLastWin32Error());
        } finally { SetupDiDestroyDeviceInfoList(set); }
        bool reboot;
        if (!UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero, hardwareId, inf, 1, out reboot)) throw new Exception("UpdateDriverForPlugAndPlayDevices 0x" + Marshal.GetLastWin32Error().ToString("X8"));
        return reboot ? "reboot needed" : "installed";
    }
    public static List<object[]> Windows() {
        SetProcessDpiAwarenessContext(new IntPtr(-4));
        var rows = new List<object[]>();
        EnumWindows((hwnd, _) => {
            if (!IsWindowVisible(hwnd)) return true;
            uint pid; GetWindowThreadProcessId(hwnd, out pid);
            var placement = new PLACEMENT { Length = Marshal.SizeOf(typeof(PLACEMENT)) };
            GetWindowPlacement(hwnd, ref placement);
            RECT r; GetWindowRect(hwnd, out r);
            var cls = new StringBuilder(256); GetClassName(hwnd, cls, 256);
            rows.Add(new object[] { hwnd.ToInt64(), (int)pid, cls.ToString(), placement.ShowCmd,
                String.Format("{0},{1},{2},{3}", placement.Normal.Left, placement.Normal.Top, placement.Normal.Right, placement.Normal.Bottom),
                String.Format("{0},{1},{2},{3}", r.Left, r.Top, r.Right, r.Bottom) });
            return true;
        }, IntPtr.Zero);
        return rows;
    }
    public static string Taskbar() {
        SetProcessDpiAwarenessContext(new IntPtr(-4));
        RECT r; GetWindowRect(FindWindow("Shell_TrayWnd", null), out r);
        return String.Format("{0},{1},{2},{3}", r.Left, r.Top, r.Right, r.Bottom);
    }
    public static bool Restore(long hwnd, int left, int top, int right, int bottom) {
        SetProcessDpiAwarenessContext(new IntPtr(-4));
        var placement = new PLACEMENT { Length = Marshal.SizeOf(typeof(PLACEMENT)) };
        if (!GetWindowPlacement(new IntPtr(hwnd), ref placement)) return false;
        placement.Normal = new RECT { Left = left, Top = top, Right = right, Bottom = bottom };
        placement.Flags = 0;
        return SetWindowPlacement(new IntPtr(hwnd), ref placement);
    }
}
'@
$hardwareId = 'Root\MttVDD'
switch ($Command) {
    'install' {
        $inf = (Resolve-Path $Rest[0]).Path
        [PerryLabVdd]::Install($inf, $hardwareId)
        Start-Sleep 3
        Get-PnpDevice -Class Display | Where-Object { $_.HardwareID -contains $hardwareId } | ForEach-Object { "device $($_.InstanceId) $($_.Status) $($_.FriendlyName)" }
        pnputil /enum-drivers | Out-String -Stream | Select-String -Context 1, 0 'MttVDD.inf' | ForEach-Object { $_.Context.PreContext + $_.Line }
    }
    'remove' {
        foreach ($device in Get-PnpDevice -Class Display | Where-Object { $_.HardwareID -contains $hardwareId }) {
            pnputil /remove-device $device.InstanceId
        }
        $lines = @(pnputil /enum-drivers)
        for ($i = 0; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -match 'Original Name:\s+mttvdd\.inf' -and $lines[$i - 1] -match 'Published Name:\s+(oem\d+\.inf)') { pnputil /delete-driver $Matches[1] /uninstall /force }
        }
        $left = @(Get-PnpDevice -Class Display | Where-Object { $_.HardwareID -contains $hardwareId }).Count
        $package = @(pnputil /enum-drivers | Select-String 'mttvdd.inf').Count
        "left: devices $left, packages $package"
    }
    'layout' {
        Add-Type -AssemblyName System.Windows.Forms
        [void][PerryLabVdd]::Taskbar()
        $screens = foreach ($s in [Windows.Forms.Screen]::AllScreens) { [ordered]@{ name = $s.DeviceName; primary = $s.Primary; bounds = '{0},{1},{2},{3}' -f $s.Bounds.Left, $s.Bounds.Top, $s.Bounds.Right, $s.Bounds.Bottom } }
        $windows = foreach ($row in [PerryLabVdd]::Windows()) { [ordered]@{ hwnd = $row[0]; pid = $row[1]; class = $row[2]; show = $row[3]; normal = $row[4]; rect = $row[5] } }
        [ordered]@{ screens = @($screens); taskbar = [PerryLabVdd]::Taskbar(); windows = @($windows) } | ConvertTo-Json -Depth 4 -Compress
    }
    'restore' {
        $before = Get-Content -Raw $Rest[0] | ConvertFrom-Json
        $now = @{}
        foreach ($row in [PerryLabVdd]::Windows()) { $now[[long]$row[0]] = $row }
        foreach ($w in $before.windows) {
            $current = $now[[long]$w.hwnd]
            if (-not $current -or $current[4] -eq $w.normal -or $w.show -eq 2) { continue }
            $n = $w.normal -split ','
            "restored $($w.hwnd) $($w.class) $($current[4]) -> $($w.normal): " + [PerryLabVdd]::Restore([long]$w.hwnd, $n[0], $n[1], $n[2], $n[3])
        }
    }
    'trust' {
        $leaf = (Get-AuthenticodeSignature (Resolve-Path $Rest[0]).Path).SignerCertificate
        if ($leaf.Subject -notmatch '^CN=SignPath Foundation,') { throw "unexpected signer: $($leaf.Subject)" }
        $store = New-Object Security.Cryptography.X509Certificates.X509Store 'TrustedPublisher', 'LocalMachine'
        $store.Open('ReadWrite'); $store.Add($leaf); $store.Close()
        "trusted $($leaf.Thumbprint) $($leaf.Subject)"
    }
    'untrust' {
        $thumbprint = $Rest[0]
        $store = New-Object Security.Cryptography.X509Certificates.X509Store 'TrustedPublisher', 'LocalMachine'
        $store.Open('ReadWrite')
        foreach ($certificate in @($store.Certificates | Where-Object { $_.Thumbprint -eq $thumbprint })) { $store.Remove($certificate) }
        $store.Close()
        $left = @(Get-ChildItem Cert:\LocalMachine\TrustedPublisher | Where-Object { $_.Thumbprint -eq $thumbprint }).Count
        "untrusted $thumbprint, left in TrustedPublisher: $left"
        if ($left) { exit 1 }
    }
    default { throw 'usage: win-vdd.ps1 install|remove|layout|restore|trust|untrust' }
}
