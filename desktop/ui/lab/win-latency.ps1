# Measures how long a double-tap of Left Control takes to show Perry's notch: sends the taps with
# SendInput, then samples the notch region of the screen every few milliseconds and records, per
# sample, the time since the second key-up, the mean brightness and the share of near-white pixels.
# Saves no image. Run inside a guarded drill with the backdrop up.
# win-latency.ps1 <out.json> [x y w h]
param([Parameter(Mandatory)][string]$Out, [int]$X = 660, [int]$Y = 0, [int]$W = 600, [int]$H = 400)
. (Join-Path $PSScriptRoot 'win-lab.ps1')
$why = [PerryLab]::StepViolation()
if ($why) { "guard: $why"; exit 5 }
Add-Type -ReferencedAssemblies System.Drawing @'
using System; using System.Collections.Generic; using System.Diagnostics; using System.Drawing; using System.Runtime.InteropServices;
public static class PerryLatency {
    [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort vk, scan; public uint flags, time; public IntPtr extra; }
    [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public KEYBDINPUT ki; public long pad; }
    [DllImport("user32.dll")] static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct DEVMODE {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string name; public short specVersion, driverVersion, size, extra; public int fields;
        public int x, y, orientation, fixedOutput; public short color, duplex, yResolution, ttOption, collate;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string form; public short logPixels; public int bitsPerPel, width, height, flags, frequency;
    }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool EnumDisplaySettings(string device, int mode, ref DEVMODE devmode);
    static void Key(ushort vk, bool up) {
        var input = new INPUT { type = 1, ki = new KEYBDINPUT { vk = vk, flags = up ? 2u : 0u } };
        SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT)));
    }
    public static int RefreshRate() { var mode = new DEVMODE(); mode.size = (short)Marshal.SizeOf(typeof(DEVMODE)); EnumDisplaySettings(null, -1, ref mode); return mode.frequency; }
    public static List<double[]> Run(int x, int y, int w, int h, int milliseconds) {
        var samples = new List<double[]>();
        var bitmap = new Bitmap(w, h);
        var graphics = Graphics.FromImage(bitmap);
        Key(0xA2, false); System.Threading.Thread.Sleep(40); Key(0xA2, true); System.Threading.Thread.Sleep(90);
        Key(0xA2, false); System.Threading.Thread.Sleep(40);
        var clock = Stopwatch.StartNew();
        Key(0xA2, true);
        while (clock.ElapsedMilliseconds < milliseconds) {
            double at = clock.Elapsed.TotalMilliseconds;
            graphics.CopyFromScreen(x, y, 0, 0, new Size(w, h));
            var data = bitmap.LockBits(new Rectangle(0, 0, w, h), System.Drawing.Imaging.ImageLockMode.ReadOnly, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
            var bytes = new byte[data.Stride * h];
            Marshal.Copy(data.Scan0, bytes, 0, bytes.Length);
            bitmap.UnlockBits(data);
            long sum = 0; int white = 0, count = 0;
            for (int i = 0; i < bytes.Length; i += 16) {
                int luma = (bytes[i] + bytes[i + 1] + bytes[i + 2]) / 3;
                sum += luma; count++;
                if (bytes[i] > 245 && bytes[i + 1] > 245 && bytes[i + 2] > 245) white++;
            }
            samples.Add(new[] { Math.Round(at, 1), Math.Round((double)sum / count, 1), Math.Round((double)white / count, 4) });
        }
        graphics.Dispose(); bitmap.Dispose();
        return samples;
    }
}
'@
$samples = [PerryLatency]::Run($X, $Y, $W, $H, 1500)
$base = $samples[0][1]
$first = $samples | Where-Object { [math]::Abs($_[1] - $base) -gt 3 } | Select-Object -First 1
$last = $samples[-1][1]
$settled = $samples | Where-Object { [math]::Abs($_[1] - $last) -lt 1 } | Select-Object -First 1
$result = [ordered]@{
    refresh_hz = [PerryLatency]::RefreshRate()
    samples = $samples.Count
    sample_ms = [math]::Round(1500 / $samples.Count, 1)
    first_change_ms = if ($first) { $first[0] } else { $null }
    settled_ms = $settled[0]
    max_white_fraction = ($samples | ForEach-Object { $_[2] } | Measure-Object -Maximum).Maximum
    trace = $samples
}
[IO.File]::WriteAllText($Out, ($result | ConvertTo-Json -Depth 4 -Compress))
"first_change_ms=$($result.first_change_ms) settled_ms=$($result.settled_ms) max_white=$($result.max_white_fraction) refresh=$($result.refresh_hz) sample_ms=$($result.sample_ms)"
