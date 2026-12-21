# Prints how long the desktop session has had no keyboard or mouse input, and the foreground window.
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class PerryLabIdle {
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint size, time; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO info);
    public static long Milliseconds() {
        var info = new LASTINPUTINFO { size = 8 };
        GetLastInputInfo(ref info);
        return (uint)Environment.TickCount - info.time;
    }
}
'@
"idle_ms=$([PerryLabIdle]::Milliseconds())"
& (Join-Path $PSScriptRoot 'win-foreground.ps1')
