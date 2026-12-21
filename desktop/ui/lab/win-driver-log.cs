// The Windows twin of driver-log.sh's wrapper: stands in for cua-driver.exe, runs the real one
// (cua-driver.real.exe beside it) and appends every JSON-RPC line each way, and the exit code, to
// D:\perry-desktop\ui-lab\evidence\driver-calls.log. While D:\perry-desktop\ui-lab\run\stall-snapshot exists, a
// get_window_state request hangs for 30 s and fails instead, as a stuck accessibility tree would.
// Built by win-driver-log.ps1.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading;

static class DriverLog {
    const string Log = @"D:\perry-desktop\ui-lab\evidence\driver-calls.log";
    static readonly object Gate = new object();

    static string Quote(string argument) {
        return argument.Length > 0 && argument.IndexOfAny(new[] { ' ', '\t', '"' }) < 0 ? argument : "\"" + argument.Replace("\"", "\\\"") + "\"";
    }

    static void Note(string prefix, string text) {
        lock (Gate) File.AppendAllText(Log, "== " + DateTime.Now.ToString("HH:mm:ss.fff") + " " + prefix + " " + (text.Length > 1500 ? text.Substring(0, 1500) : text).TrimEnd() + "\r\n");
    }

    static int Main(string[] arguments) {
        string here = AppDomain.CurrentDomain.BaseDirectory;
        var start = new ProcessStartInfo(Path.Combine(here, "cua-driver.real.exe"), string.Join(" ", arguments.Select(Quote))) {
            UseShellExecute = false, RedirectStandardInput = true, RedirectStandardOutput = true,
            StandardOutputEncoding = new UTF8Encoding(false), StandardInputEncoding = new UTF8Encoding(false), CreateNoWindow = true,
        };
        using (var process = Process.Start(start)) {
            Note("start", string.Join(" ", arguments));
            var pump = new Thread(() => {
                string line;
                var input = new StreamReader(Console.OpenStandardInput(), new UTF8Encoding(false));
                while ((line = input.ReadLine()) != null) {
                    Note("in", line);
                    if (line.Contains("\"get_window_state\"") && File.Exists(@"D:\perry-desktop\ui-lab\run\stall-snapshot")) {
                        Note("in", "stalled by the lab");
                        Thread.Sleep(30000);
                        Environment.Exit(1);
                    }
                    try { process.StandardInput.WriteLine(line); process.StandardInput.Flush(); } catch (IOException) { break; }
                }
                try { process.StandardInput.Close(); } catch (IOException) { }
            }) { IsBackground = true };
            pump.Start();
            var stdout = new StreamWriter(Console.OpenStandardOutput(), new UTF8Encoding(false)) { AutoFlush = true };
            string answer;
            while ((answer = process.StandardOutput.ReadLine()) != null) {
                Note("out", answer);
                stdout.WriteLine(answer);
            }
            process.WaitForExit();
            Note("exit", process.ExitCode.ToString());
            return process.ExitCode;
        }
    }
}
