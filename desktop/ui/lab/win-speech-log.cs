// Stands in for perry-speech.exe in the lab app: runs perry-speech.real.exe beside it with the
// same arguments and environment, and appends its stderr to D:\perry-desktop\ui-lab\evidence\speech-stderr.log.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;

static class SpeechLog {
    static int Main(string[] arguments) {
        string here = AppDomain.CurrentDomain.BaseDirectory;
        string log = @"D:\perry-desktop\ui-lab\evidence\speech-stderr.log";
        var start = new ProcessStartInfo(Path.Combine(here, "perry-speech.real.exe"), string.Join(" ", arguments.Select(a => "\"" + a + "\""))) {
            UseShellExecute = false, RedirectStandardError = true, CreateNoWindow = true,
        };
        File.AppendAllText(log, "== " + DateTime.Now.ToString("HH:mm:ss.fff") + " start " + string.Join(" ", arguments) + "\r\n");
        var process = Process.Start(start);
        string line;
        while ((line = process.StandardError.ReadLine()) != null) File.AppendAllText(log, DateTime.Now.ToString("HH:mm:ss.fff") + " " + line + "\r\n");
        process.WaitForExit();
        File.AppendAllText(log, "== exit " + process.ExitCode + "\r\n");
        return process.ExitCode;
    }
}
