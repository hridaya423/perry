Add-Type @"
using System; using System.Runtime.InteropServices;
public static class U {
 [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr v);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint f,int dx,int dy,uint d,IntPtr e);
 [DllImport("user32.dll")] public static extern void keybd_event(byte vk,byte sc,uint f,IntPtr e);
 [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
 [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr h);
 [StructLayout(LayoutKind.Sequential)] public struct P { public int X; public int Y; }
 [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(P p);
 [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
 [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, System.Text.StringBuilder s, int n);
 [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);
 [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr h, IntPtr dc);
 [DllImport("gdi32.dll")] public static extern bool BitBlt(IntPtr d,int x,int y,int w,int h,IntPtr s,int sx,int sy,uint rop);
}
"@
[U]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$Root = "D:\perry-port-shell-spike"
function Shot($name, $x = $null, $y = 0, $w = 0, $h = 0) {
  $vx=[U]::GetSystemMetrics(76); $vy=[U]::GetSystemMetrics(77); $vw=[U]::GetSystemMetrics(78); $vh=[U]::GetSystemMetrics(79)
  if ($x -eq $null) { $x=$vx; $y=$vy; $w=$vw; $h=$vh }
  $bmp = New-Object System.Drawing.Bitmap $w, $h
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $hdc = $g.GetHdc(); $sdc = [U]::GetDC([IntPtr]::Zero); [U]::BitBlt($hdc, 0, 0, $w, $h, $sdc, $x, $y, 0x40CC0020) | Out-Null; [U]::ReleaseDC([IntPtr]::Zero, $sdc) | Out-Null; $g.ReleaseHdc($hdc)
  $bmp.Save("$Root\shots\$name.png", [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
}
function Move($x, $y) {
  $vx=[U]::GetSystemMetrics(76); $vy=[U]::GetSystemMetrics(77); $vw=[U]::GetSystemMetrics(78); $vh=[U]::GetSystemMetrics(79)
  $nx = [int](($x - $vx) * 65535 / ($vw - 1)); $ny = [int](($y - $vy) * 65535 / ($vh - 1))
  [U]::mouse_event(0x0001 -bor 0x8000 -bor 0x4000, $nx, $ny, 0, [IntPtr]::Zero)
}
function Click($x, $y) { Move $x $y; Start-Sleep -Milliseconds 60; [U]::mouse_event(0x0002,0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 40; [U]::mouse_event(0x0004,0,0,0,[IntPtr]::Zero) }
function KeyDown($vk) { [U]::keybd_event($vk, 0, 0, [IntPtr]::Zero) }
function KeyUp($vk) { [U]::keybd_event($vk, 0, 2, [IntPtr]::Zero) }
function Norm($x, $y) {
  $vx=[U]::GetSystemMetrics(76); $vy=[U]::GetSystemMetrics(77); $vw=[U]::GetSystemMetrics(78); $vh=[U]::GetSystemMetrics(79)
  @([int](($x - $vx) * 65535 / ($vw - 1)), [int](($y - $vy) * 65535 / ($vh - 1)))
}
function AtomicClick($x, $y) {
  $n = Norm $x $y
  [U]::mouse_event(0x0001 -bor 0x8000 -bor 0x4000 -bor 0x0002, $n[0], $n[1], 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 30
  [U]::mouse_event(0x0001 -bor 0x8000 -bor 0x4000 -bor 0x0004, $n[0], $n[1], 0, [IntPtr]::Zero)
}
function HitTest($x, $y) {
  $p = New-Object U+P; $p.X = $x; $p.Y = $y
  $h = [U]::WindowFromPoint($p); $r = [U]::GetAncestor($h, 2)
  $c = New-Object System.Text.StringBuilder 256; $t = New-Object System.Text.StringBuilder 256
  [U]::GetClassName($h, $c, 256) | Out-Null; [U]::GetWindowText($r, $t, 256) | Out-Null
  "hit ({0},{1}) -> class={2} root='{3}'" -f $x, $y, $c, $t
}
