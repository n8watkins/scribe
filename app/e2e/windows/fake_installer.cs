// A stand-in for Scribe's NSIS installer, for the update scenario in run.py.
//
// The updater starts the installer and then ends Scribe at once, so this
// records what is still around at the moment the installer starts: whether
// Scribe Dev's dictation-state discovery file is still there and which speech
// engine processes are running. It writes that, with its own arguments, to the
// file named by SCRIBE_E2E_UPDATE_REPORT (Scribe passes its environment on to
// the installer) and exits without installing anything.
//
// The e2e workflow compiles it with Windows PowerShell's Add-Type and signs it
// with a throwaway updater key (.github/workflows/e2e-windows.yml).
using System;
using System.Diagnostics;
using System.IO;
using System.Text;

public static class FakeInstaller
{
    static readonly string[] SpeechEngines = { "whisper-server", "scribe-parakeet", "whisper-cli" };

    static string Quote(string text)
    {
        return "\"" + text.Replace("\\", "\\\\").Replace("\"", "\\\"") + "\"";
    }

    public static int Main(string[] args)
    {
        string report = Environment.GetEnvironmentVariable("SCRIBE_E2E_UPDATE_REPORT");
        if (String.IsNullOrEmpty(report))
        {
            return 2;
        }
        string controlFile = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".scribe", "control.dev.json");
        StringBuilder engines = new StringBuilder();
        foreach (string name in SpeechEngines)
        {
            foreach (Process process in Process.GetProcessesByName(name))
            {
                if (engines.Length > 0)
                {
                    engines.Append(",");
                }
                engines.Append("{\"name\":" + Quote(name + ".exe") + ",\"pid\":" + process.Id + "}");
            }
        }
        StringBuilder argList = new StringBuilder();
        foreach (string arg in args)
        {
            if (argList.Length > 0)
            {
                argList.Append(",");
            }
            argList.Append(Quote(arg));
        }
        string json = "{\"args\":[" + argList + "]"
            + ",\"controlFileExists\":" + (File.Exists(controlFile) ? "true" : "false")
            + ",\"speechEngines\":[" + engines + "]}";
        File.WriteAllText(report + ".tmp", json, new UTF8Encoding(false));
        File.Move(report + ".tmp", report);
        return 0;
    }
}
