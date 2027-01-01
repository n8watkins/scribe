# Stage 2 of the native Windows interface (docs/NATIVE-PHASE3.md): a real
# dictation through the native shell, with no web view, on a hosted Windows
# runner, read back from the outside the way a person would see it.
#
#   T  the tray: the icon is registered with Windows, it is drawn again when
#      the taskbar turns light or dark, its right-click menu has the eight
#      items, and its items start and stop a dictation and open the window;
#      Quit ends the shell and takes the icon away.
#   P  the pill: shown for a dictation, a never-activated tool window, the
#      waveform and the live text while recording, "Transcribed" with the
#      words and Copy after it, gone once the confirmation is over; a click
#      stops a dictation, Copy copies, a drag moves it and saves the spot.
#   L  all-day listening's marks and questions, with made-up states: nothing
#      listens on a runner, so the test-only `e2e-audio` build is told what to
#      show (`--show-listening=paused`). The on-screen mark takes no focus, says
#      "Recording room" for ten seconds, takes a click and a drag, goes while
#      a full-screen app is in front and is back in its place on the next
#      start; the tray icon has a mark, its tooltip the words and its menu
#      the lines for each state; and all of it goes when it is not set up.
#      Each of the three questions stands on a card beside the mark, is
#      answered by a click, and is not shown over a full-screen app; the
#      window in front never changes meanwhile. "Are you still here?" stays a
#      moment after a touch of the PC answered it, for the click on its way.
#   C  the recording of a call, with made-up states too: nothing is recorded.
#      The card of a call that can be recorded, in an app, in a browser and
#      with all-day listening off; a hand that was clicking when it came up
#      answers nothing; an answer that fails brings it back. The red mark with
#      the app, the time and Stop, also over a full-screen app; each warning
#      beside it, and that OK puts it away; a Stop that fails; the tray.
#   D  the dictation itself: the default speech model (Whisper Small, from
#      SCRIBE_MODEL_DIR) transcribes a WAV clip that stands in for the
#      microphone (the test-only `e2e-audio` build) and the words are pasted
#      into a stand-in app (app/e2e/windows/target.ps1) that kept the focus.
#   A  Copy audio in History: the recording of a dictation on the real
#      clipboard as a file, read back as another app reads it (the file
#      list, the "Preferred DropEffect" and the file's bytes), pasted into a
#      folder by Explorer, and still there after the next dictation borrowed
#      the clipboard for its paste.
#   M  memory: the shell's own process, started as at sign-in (no window),
#      with the engine and the tray; while the pill animates; and idle again
#      after dictations, with the pill made and hidden.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse, the
# clipboard and the foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\dictation.ps1 `
#     -Exe native\target\release\scribe-native.exe -Clip app\src-tauri\tests\fixtures\jfk.wav `
#     -ModelDir <folder with ggml-small.en-q5_1.bin> -Out dictation-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence), pictures of the pill, the UI Automation tree of the pill and the
# tray menu, and the shell's logs. Exits 1 when a check failed, after the
# report is written.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [Parameter(Mandatory)] [string]$Clip,
  [Parameter(Mandatory)] [string]$ModelDir,
  [string]$Out = "dictation-out",
  [int]$LimitSeconds = 1500
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "dictation.ps1 takes the keyboard, the mouse and the clipboard: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
$clipPath = (Resolve-Path $Clip).Path
$modelPath = (Resolve-Path $ModelDir).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP "scribe-native-dictation"
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
New-Item -ItemType Directory -Force $work | Out-Null
$dataDir = Join-Path $work "data"
$started = Get-Date
$PILL_TITLE = "Scribe Pill"
$MARK_TITLE = "Scribe Listening"
$CARD_TITLE = "Scribe Question"
# The flavor's name, which starts the tray icon's tooltip.
$script:appName = "Scribe Dev"
# What the clip says (app/e2e/windows/run.py, JFK_WORDS).
$JFK_WORDS = @("fellow", "americans", "ask", "country", "can", "do", "for", "you")
# The tray menu, top to bottom (app/src-tauri/src/tray.rs).
# (PowerShell names ignore case: not $MENU, which `$menu` would hide.)
$TRAY_ITEMS = @("Start Dictation", "Stop Dictation", "Paste Last Transcript", "Open Scribe", "Open History", "Settings", "Launch at startup", "Quit")
# The engine's log line once the clip has been played whole.
$CLIP_FINISHED = "E2E test audio: clip finished"

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -ReferencedAssemblies System.Drawing @"
using System; using System.Drawing; using System.Drawing.Imaging; using System.Runtime.InteropServices; using System.Text;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct NOTIFYICONIDENTIFIER { public uint cbSize; public IntPtr hWnd; public uint uID; public Guid guidItem; }
  public delegate bool EnumProc(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr p);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string title);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, StringBuilder l);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr h, uint msg, IntPtr w, string l, uint flags, uint ms, out IntPtr result);
  // What Windows' own Settings sends every window once it wrote a new theme
  // (WM_SETTINGCHANGE to HWND_BROADCAST, passing over a window that hangs).
  public static void ThemeChanged() { IntPtr r; SendMessageTimeout(new IntPtr(0xffff), 0x001A, IntPtr.Zero, "ImmersiveColorSet", 2, 2000, out r); }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int index);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("shell32.dll")] public static extern int Shell_NotifyIconGetRect(ref NOTIFYICONIDENTIFIER id, out RECT r);
  [DllImport("user32.dll")] public static extern int GetMenuItemCount(IntPtr m);
  [DllImport("user32.dll")] public static extern uint GetMenuState(IntPtr m, uint id, uint flags);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetMenuStringW(IntPtr m, uint id, StringBuilder s, int n, uint flags);
  [DllImport("user32.dll")] public static extern bool GetMenuItemRect(IntPtr h, IntPtr m, uint item, out RECT r);
  // The items of an open popup menu (a "#32768" window), read through
  // Windows itself: "text|checked|separator|x,y,w,h" per item, top to bottom.
  public static string[] MenuItems(IntPtr menuWindow) {
    var list = new System.Collections.Generic.List<string>();
    IntPtr m = SendMessage(menuWindow, 0x01E1, IntPtr.Zero, IntPtr.Zero); // MN_GETHMENU
    if (m == IntPtr.Zero) return list.ToArray();
    int n = GetMenuItemCount(m);
    for (uint i = 0; i < n; i++) {
      uint state = GetMenuState(m, i, 0x400); // MF_BYPOSITION
      // Of an item with a submenu, the high byte is how many items that has.
      if ((state & 0x10) != 0) state &= 0xff;
      var s = new StringBuilder(256); GetMenuStringW(m, i, s, 256, 0x400);
      RECT r; GetMenuItemRect(IntPtr.Zero, m, i, out r);
      list.Add(s.ToString().Replace("&", "") + "|" + ((state & 0x8) != 0 ? "1" : "0") + "|" + ((state & 0x800) != 0 ? "1" : "0") + "|" + r.L + "," + r.T + "," + (r.R - r.L) + "," + (r.B - r.T));
    }
    return list.ToArray();
  }
  public static IntPtr Find(uint pid, string title) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid) { var s = new StringBuilder(256); GetWindowText(h, s, 256); if (s.ToString() == title) { found = h; return false; } } return true; }, IntPtr.Zero);
    return found;
  }
  public static IntPtr FindClass(uint pid, string cls, bool visibleOnly) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid && (!visibleOnly || IsWindowVisible(h))) { var s = new StringBuilder(256); GetClassName(h, s, 256); if (s.ToString() == cls) { found = h; return false; } } return true; }, IntPtr.Zero);
    return found;
  }
  // Every top-level window of the process with this title: "hwnd ex-style visible".
  public static string[] Titled(uint pid, string title) {
    var list = new System.Collections.Generic.List<string>();
    EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid) { var s = new StringBuilder(256); GetWindowText(h, s, 256); if (s.ToString() == title) list.Add("0x" + h.ToInt64().ToString("x") + " 0x" + GetWindowLongPtr(h, -20).ToInt64().ToString("x") + " " + (IsWindowVisible(h) ? "visible" : "hidden")); } return true; }, IntPtr.Zero);
    return list.ToArray();
  }
  // Every top-level window of the process: "title|class|visible".
  public static string[] Windows(uint pid) {
    var list = new System.Collections.Generic.List<string>();
    EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid) { var s = new StringBuilder(256); GetWindowText(h, s, 256); var c = new StringBuilder(256); GetClassName(h, c, 256); list.Add(s.ToString() + "|" + c.ToString() + "|" + (IsWindowVisible(h) ? "1" : "0")); } return true; }, IntPtr.Zero);
    return list.ToArray();
  }
  // The process of every visible popup menu ("#32768") on screen.
  public static string[] VisibleMenus() {
    var list = new System.Collections.Generic.List<string>();
    EnumWindows((h, p) => { if (IsWindowVisible(h)) { var c = new StringBuilder(64); GetClassName(h, c, 64); if (c.ToString() == "#32768") { uint q; GetWindowThreadProcessId(h, out q); list.Add(q.ToString()); } } return true; }, IntPtr.Zero);
    return list.ToArray();
  }
  // The text of a window (an edit box): WM_GETTEXTLENGTH, then WM_GETTEXT.
  public static string Text(IntPtr h) {
    int n = (int)SendMessage(h, 0x000E, IntPtr.Zero, IntPtr.Zero);
    var s = new StringBuilder(n + 1); SendMessage(h, 0x000D, new IntPtr(n + 1), s); return s.ToString();
  }
  // Whether Windows knows a tray icon with this window and id (0 is S_OK).
  public static string TrayRect(IntPtr h, uint id) {
    var n = new NOTIFYICONIDENTIFIER(); n.cbSize = (uint)Marshal.SizeOf(typeof(NOTIFYICONIDENTIFIER)); n.hWnd = h; n.uID = id;
    RECT r; int hr = Shell_NotifyIconGetRect(ref n, out r);
    return hr == 0 ? (r.L + "," + r.T + "," + (r.R - r.L) + "," + (r.B - r.T)) : "";
  }
}
// Real input: what a keyboard and a mouse send (SendInput).
public static class K {
  [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] struct U { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public U u; }
  [DllImport("user32.dll", SetLastError=true)] static extern uint SendInput(uint n, INPUT[] inputs, int size);
  [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint mapType);
  static void Send(INPUT i) { if (SendInput(1, new[] { i }, Marshal.SizeOf(typeof(INPUT))) != 1) throw new Exception("SendInput failed: " + Marshal.GetLastWin32Error()); }
  public static void Key(ushort vk, bool up) {
    var i = new INPUT(); i.type = 1; i.u.ki.wVk = vk; i.u.ki.wScan = (ushort)MapVirtualKey(vk, 0);
    i.u.ki.dwFlags = (up ? 2u : 0u); Send(i);
  }
  public static void MouseTo(int x, int y) {
    int vx = W.GetSystemMetrics(76), vy = W.GetSystemMetrics(77), vw = W.GetSystemMetrics(78), vh = W.GetSystemMetrics(79);
    var i = new INPUT(); i.type = 0;
    i.u.mi.dx = (int)Math.Round((x - vx) * 65535.0 / (vw - 1)); i.u.mi.dy = (int)Math.Round((y - vy) * 65535.0 / (vh - 1));
    i.u.mi.dwFlags = 0x0001 | 0x8000 | 0x4000; Send(i);
  }
  public static void MouseButton(bool down) { var i = new INPUT(); i.type = 0; i.u.mi.dwFlags = down ? 0x0002u : 0x0004u; Send(i); }
  public static void RightButton(bool down) { var i = new INPUT(); i.type = 0; i.u.mi.dwFlags = down ? 0x0008u : 0x0010u; Send(i); }
}
// The foreground window, sampled every 50 ms on a thread of its own while a
// dictation runs: every other window seen in front is kept, so a moment the
// pill took the focus cannot be missed between the script's own looks.
public static class Fg {
  static System.Threading.Thread t; static volatile bool run; static IntPtr want;
  static System.Collections.Generic.List<long> seen = new System.Collections.Generic.List<long>();
  public static void Start(IntPtr expected) {
    want = expected; lock (seen) { seen.Clear(); } run = true;
    t = new System.Threading.Thread(() => { while (run) { var f = W.GetForegroundWindow(); if (f != want) { lock (seen) { if (!seen.Contains(f.ToInt64())) seen.Add(f.ToInt64()); } } System.Threading.Thread.Sleep(50); } });
    t.IsBackground = true; t.Start();
  }
  public static long[] Stop() { run = false; if (t != null) t.Join(1000); lock (seen) { return seen.ToArray(); } }
}
public static class Px {
  public static Bitmap Grab(int x, int y, int w, int h) {
    var b = new Bitmap(w, h, PixelFormat.Format32bppArgb);
    using (var g = Graphics.FromImage(b)) { g.CopyFromScreen(x, y, 0, 0, new Size(w, h)); }
    return b;
  }
  // How many pixels are within tol of (r, g, b) in every channel.
  public static int CountNear(Bitmap b, int r, int g, int bl, int tol) {
    int n = 0;
    for (int y = 0; y < b.Height; y++) for (int x = 0; x < b.Width; x++) { var c = b.GetPixel(x, y);
      if (Math.Abs(c.R - r) <= tol && Math.Abs(c.G - g) <= tol && Math.Abs(c.B - bl) <= tol) n++; }
    return n;
  }
}
"@

# ---- the report ----------------------------------------------------------
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  foreground = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
function Log($text) { $line = "{0:HH:mm:ss} {1}" -f (Get-Date), $text; Write-Host $line; Add-Content (Join-Path $out "dictation.log") $line -Encoding utf8 }
function Note($text) { [void]$report.notes.Add($text); Log "note: $text" }
function Check($part, $id, $title, $result, $evidence) {
  [void]$report.checks.Add([ordered]@{ part = $part; id = $id; title = $title; result = $result; evidence = "$evidence" })
  Log ("{0,-7} {1} {2}: {3}" -f $result.ToUpper(), $part, $title, $evidence)
}
function Verdict([bool]$ok) { if ($ok) { "pass" } else { "fail" } }
function Try-Check($part, $id, $title, [scriptblock]$body) {
  if (((Get-Date) - $started).TotalSeconds -gt $LimitSeconds) { Check $part $id $title "not-run" "the run was over its time limit"; return }
  try { & $body } catch { Check $part $id $title "fail" "the check stopped: $($_.Exception.Message)" }
}
function Save-Report {
  $report.finished = (Get-Date).ToString("s")
  [IO.File]::WriteAllText((Join-Path $out "report.json"), ($report | ConvertTo-Json -Depth 10), (New-Object Text.UTF8Encoding $false))
}
function Wait-Until($what, [scriptblock]$test, [int]$seconds = 30) {
  $end = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $end) { $v = & $test; if ($v) { return $v }; Start-Sleep -Milliseconds 150 }
  throw "timed out waiting for $what"
}

# ---- input -----------------------------------------------------------------
function Press-Key([int]$vk) { [K]::Key([uint16]$vk, $false); Start-Sleep -Milliseconds 30; [K]::Key([uint16]$vk, $true); Start-Sleep -Milliseconds 120 }
function Click-At([int]$x, [int]$y) {
  [K]::MouseTo($x, $y); Start-Sleep -Milliseconds 120
  [K]::MouseButton($true); Start-Sleep -Milliseconds 40; [K]::MouseButton($false); Start-Sleep -Milliseconds 250
}
function Clipboard-Text { for ($i = 0; $i -lt 10; $i++) { try { return [Windows.Forms.Clipboard]::GetText() } catch { Start-Sleep -Milliseconds 100 } }; "" }
# The files on the clipboard as another app gets them: the paths of the file
# list (CF_HDROP) and the bytes of "Preferred DropEffect". Nothing when the
# clipboard holds no files.
function Clipboard-Files {
  for ($i = 0; $i -lt 10; $i++) {
    try {
      if (-not [Windows.Forms.Clipboard]::ContainsData("FileDrop")) { return $null }
      $paths = @([Windows.Forms.Clipboard]::GetFileDropList() | ForEach-Object { "$_" })
      $stream = [Windows.Forms.Clipboard]::GetData("Preferred DropEffect")
      $effect = if ($stream -is [IO.MemoryStream]) { ($stream.ToArray() | ForEach-Object { $_.ToString("x2") }) -join " " } else { "none" }
      return [ordered]@{ paths = $paths; effect = $effect }
    } catch { Start-Sleep -Milliseconds 100 }
  }
  $null
}
function Clipboard-Set([string]$text) { for ($i = 0; $i -lt 10; $i++) { try { [Windows.Forms.Clipboard]::SetText($text); return } catch { Start-Sleep -Milliseconds 100 } } }

# ---- the shell ---------------------------------------------------------------
$script:proc = $null
function Quote([string[]]$items) { ($items | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join " " }
function Start-Shell([string[]]$more = @()) {
  if ($script:proc -and -not $script:proc.HasExited) { throw "the last shell (pid $($script:proc.Id)) is still running" }
  $logBefore = (Shell-Log).Length
  $psi = New-Object Diagnostics.ProcessStartInfo $exePath
  $psi.UseShellExecute = $false
  $psi.Arguments = Quote (@("--no-dialog", "--data-dir", $dataDir, "--exit-after-ms", "1500000") + $more)
  $psi.EnvironmentVariables["SCRIBE_E2E_AUDIO_WAV"] = $clipPath
  $psi.EnvironmentVariables["SCRIBE_MODEL_DIR"] = $modelPath
  $script:proc = [Diagnostics.Process]::Start($psi)
  Log "started the shell (pid $($script:proc.Id)): $($psi.Arguments)"
  Wait-Until "the engine and the tray" {
    if ($script:proc.HasExited) { throw "the shell exited with $($script:proc.ExitCode)" }
    # This start's own lines only: the log file is shared with earlier runs.
    $new = (Shell-Log).Substring($logBefore)
    $new.Contains("The tray icon is ") -and $new.Contains("Scribe setup complete (native shell)")
  } 120 | Out-Null
  $script:trayLine = ([regex]::Match((Shell-Log).Substring($logBefore), "The tray icon is [^\r\n]*")).Value
  Log "the shell says: $($script:trayLine)"
  $tray = Tray-Window
  $script:trayId = if ($tray -ne [IntPtr]::Zero) { Tray-Id $tray } else { 0 }
}
# A launch that hands its command line to the running copy, as a hotkey
# helper or a desktop shortcut does (`toggle` starts or stops a dictation).
function Second-Launch([string[]]$more) {
  $psi = New-Object Diagnostics.ProcessStartInfo $exePath
  $psi.UseShellExecute = $false
  $psi.Arguments = Quote (@("--no-dialog", "--data-dir", $dataDir) + $more)
  $p = [Diagnostics.Process]::Start($psi)
  if (-not $p.WaitForExit(20000)) { $p.Kill(); throw "the second launch did not hand over within 20 s" }
}
function Shell-Log {
  $dir = Join-Path $dataDir "logs"
  if (-not (Test-Path $dir)) { return "" }
  $text = ""
  foreach ($f in (Get-ChildItem $dir -Filter "*.log")) {
    try { $fs = [IO.File]::Open($f.FullName, "Open", "Read", "ReadWrite"); $sr = New-Object IO.StreamReader $fs; $text += $sr.ReadToEnd(); $sr.Close() } catch {}
  }
  $text
}
function Count-In([string]$text, [string]$what) { ([regex]::Matches($text, [regex]::Escape($what))).Count }
function Status {
  $f = Join-Path $dataDir "cache\status.json"
  try { (Get-Content -Raw $f | ConvertFrom-Json).status } catch { "" }
}
function Copy-Logs([string]$name) {
  $dir = Join-Path $dataDir "logs"
  $dest = Join-Path $out "logs\$name"; New-Item -ItemType Directory -Force $dest | Out-Null
  Copy-Item (Join-Path $dir "*.log") $dest -ErrorAction SilentlyContinue
}

# ---- the pill ------------------------------------------------------------------
function Pill { [W]::Find([uint32]$script:proc.Id, $PILL_TITLE) }
function Pill-Shown { $h = Pill; $h -ne [IntPtr]::Zero -and [W]::IsWindowVisible($h) }
function Pill-Rect { $r = New-Object W+RECT; [void][W]::GetWindowRect((Pill), [ref]$r); [ordered]@{ x = $r.L; y = $r.T; w = $r.R - $r.L; h = $r.B - $r.T } }
$UIA = [Windows.Automation.AutomationElement]
$Desc = [Windows.Automation.TreeScope]::Descendants
# Every element under a window handle or under an element.
function All-Els($h) {
  $root = if ($h -is [Windows.Automation.AutomationElement]) { $h } else { $UIA::FromHandle($h) }
  @($root.FindAll($Desc, [Windows.Automation.Condition]::TrueCondition))
}
function Pill-Names { $h = Pill; if ($h -eq [IntPtr]::Zero) { return @() }; @(foreach ($e in (All-Els $h)) { try { $e.Current.Name } catch {} }) }
function Pill-Says([string]$name) { (Pill-Names) -contains $name }
function Pill-El([string]$name) { foreach ($e in (All-Els (Pill))) { try { if ($e.Current.Name -eq $name) { return $e } } catch {} }; $null }
# The whole screen, and every popup menu on it with its process, as
# evidence for a step that did not go as expected.
function Shot-Screen([string]$name) {
  try {
    $s = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = [Px]::Grab($s.X, $s.Y, $s.Width, $s.Height)
    $bmp.Save((Join-Path $out "screen-$name.png"), [Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    $menus = @([W]::VisibleMenus() | ForEach-Object { $id = [int]$_; $n = (Get-Process -Id $id -ErrorAction SilentlyContinue).ProcessName; "$n ($id)" })
    $fg = [W]::GetForegroundWindow(); $fgPid = [uint32]0; [void][W]::GetWindowThreadProcessId($fg, [ref]$fgPid)
    Log "screen ${name}: menus open: $(if ($menus.Count) { $menus -join ', ' } else { 'none' }); foreground window 0x$('{0:x}' -f $fg.ToInt64()) of process $fgPid"
  } catch { Log "screen ${name}: could not be captured: $($_.Exception.Message)" }
}
function Shot-Pill([string]$name) {
  $r = Pill-Rect
  $bmp = [Px]::Grab($r.x, $r.y, $r.w, $r.h)
  $bmp.Save((Join-Path $out "$name.png"), [Drawing.Imaging.ImageFormat]::Png)
  $bmp
}
function Dump-Pill([string]$name) {
  $lines = foreach ($e in (All-Els (Pill))) { try { "{0} | '{1}' | {2}" -f $e.Current.ControlType.ProgrammaticName, $e.Current.Name, $e.Current.HelpText } catch {} }
  Set-Content (Join-Path $out "pill-tree-$name.txt") $lines -Encoding utf8
  $lines
}

function Watch-Foreground([IntPtr]$expected) { [Fg]::Start($expected) }
function Stop-Watch { @([Fg]::Stop()) }

# ---- the mark of all-day listening -----------------------------------------------
function Mark { [W]::Find([uint32]$script:proc.Id, $MARK_TITLE) }
function Mark-Shown { $h = Mark; $h -ne [IntPtr]::Zero -and [W]::IsWindowVisible($h) }
function Mark-Rect { $r = New-Object W+RECT; [void][W]::GetWindowRect((Mark), [ref]$r); [ordered]@{ x = $r.L; y = $r.T; w = $r.R - $r.L; h = $r.B - $r.T } }
function Mark-Names { @(foreach ($e in (All-Els (Mark))) { try { $e.Current.Name } catch {} }) }
# The mark and a little of what is around it.
function Shot-Mark([string]$name) {
  $r = Mark-Rect
  $bmp = [Px]::Grab($r.x - 12, $r.y - 12, $r.w + 24, $r.h + 24)
  $bmp.Save((Join-Path $out "$name.png"), [Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}
# Has the shell show a made-up state (`made_up_listening` in src/proof.rs).
function Show-Listening([string]$word) { Second-Launch @("--show-listening=$word") }
# An app over the whole screen, in front, as a game is. Kill it to end it.
function Start-FullScreenApp {
  $file = Join-Path $work "full-screen.ps1"
  Set-Content $file -Encoding utf8 @(
    'Add-Type -AssemblyName System.Windows.Forms',
    '$f = New-Object Windows.Forms.Form',
    '$f.Text = "Scribe-full-screen-app"; $f.FormBorderStyle = "None"; $f.StartPosition = "Manual"',
    '$f.Bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $f.BackColor = "DarkGreen"',
    '[void]$f.ShowDialog()')
  $game = Start-Process powershell -PassThru -ArgumentList @("-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-File", $file)
  try {
    $w = Wait-Until "the full-screen app" { $h = [W]::Find([uint32]$game.Id, "Scribe-full-screen-app"); if ($h -ne [IntPtr]::Zero -and [W]::IsWindowVisible($h)) { $h } } 60
    Start-Sleep -Milliseconds 500
    if ([W]::GetForegroundWindow() -ne $w) { Click-At 300 300 }
    Wait-Until "the full-screen app in front" { [W]::GetForegroundWindow() -eq $w } 10 | Out-Null
  } catch { End-FullScreenApp $game; throw }
  $game
}
function End-FullScreenApp($game) { if (-not $game.HasExited) { $game.Kill(); [void]$game.WaitForExit(5000) } }

# ---- the card with listening's questions --------------------------------------
function Card { [W]::Find([uint32]$script:proc.Id, $CARD_TITLE) }
function Card-Shown { $h = Card; $h -ne [IntPtr]::Zero -and [W]::IsWindowVisible($h) }
function Card-Rect { $r = New-Object W+RECT; [void][W]::GetWindowRect((Card), [ref]$r); [ordered]@{ x = $r.L; y = $r.T; w = $r.R - $r.L; h = $r.B - $r.T } }
function Card-Names { @(foreach ($e in (All-Els (Card))) { try { $e.Current.Name } catch {} }) }
function Card-El([string]$name) { foreach ($e in (All-Els (Card))) { try { if ($e.Current.Name -eq $name) { return $e } } catch {} }; $null }
# Whether the card ends just below the last thing on it: nothing is cut off,
# and nothing is left empty.
function Card-Fits {
  $c = Card-Rect; $low = 0
  foreach ($e in (All-Els (Card))) {
    try {
      $r = $e.Current.BoundingRectangle
      if ($e.Current.Name -and $e.Current.ControlType.ProgrammaticName -ne "ControlType.Window" -and -not $r.IsEmpty) { $low = [Math]::Max($low, $r.Bottom) }
    } catch {}
  }
  $left = ($c.y + $c.h) - $low
  $script:cardFit = "$([int]$left) px below the last thing on it"
  $left -ge 4 -and $left -le 30
}
# The card with the mark and what is around them.
function Shot-Card([string]$name) {
  $c = Card-Rect; $m = Mark-Rect
  $l = [Math]::Min($c.x, $m.x) - 16; $t = [Math]::Min($c.y, $m.y) - 16
  $r = [Math]::Max($c.x + $c.w, $m.x + $m.w) + 16; $b = [Math]::Max($c.y + $c.h, $m.y + $m.h) + 16
  $bmp = [Px]::Grab($l, $t, $r - $l, $b - $t)
  $bmp.Save((Join-Path $out "$name.png"), [Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}

# ---- the tray --------------------------------------------------------------------
$WM_USER_TRAYICON = 6002   # tray-icon's callback message (platform_impl/windows)
function Tray-Window { [W]::FindClass([uint32]$script:proc.Id, "tray_icon_app", $false) }
# The icon's number (uID) for Windows. tray-icon takes it from a counter it
# also numbers its icon ids from, so the first icon is not number 1: ask
# Windows which number it knows for this window.
function Tray-Id($tray) {
  for ($id = 1; $id -le 16; $id++) { if ([W]::TrayRect($tray, [uint32]$id) -ne "") { return $id } }
  0
}
function Tray-Rect {
  $tray = Tray-Window
  if ($tray -eq [IntPtr]::Zero -or -not $script:trayId) { return $null }
  $rect = [W]::TrayRect($tray, [uint32]$script:trayId)
  if (-not $rect) { return $null }
  $v = $rect.Split(",") | ForEach-Object { [int]$_ }
  [ordered]@{ x = $v[0]; y = $v[1]; w = $v[2]; h = $v[3] }
}
# The icon as the taskbar draws it: a button in Explorer's UI Automation
# tree named after the icon's tooltip ("Scribe Dev - Idle..."). Windows 11
# puts a new app's icon under "Show Hidden Icons", and for such an icon
# Shell_NotifyIconGetRect reports the place of that arrow (seen on Server
# 2025, build 26100), so the icon is looked for where a person looks: on
# the taskbar, then in the flyout the arrow opens with a real click.
# The taskbar's button for the shell's own window is named after the exe's
# FileDescription, which is the product name too ("Scribe Dev - 1 running
# window"): it is not the icon, and a right-click on it opens the window's
# jump list (seen once the exe carried version resources, #267).
function Is-TaskButton($e) {
  $e.Current.Name -match ' running windows?$' -or $e.Current.ClassName -like "*TaskListButton*"
}
function Named-Button($root) {
  foreach ($e in (All-Els $root)) {
    try {
      if ($e.Current.Name.StartsWith("$($script:appName) - ") -and -not (Is-TaskButton $e)) {
        $b = $e.Current.BoundingRectangle
        if ($b.Width -gt 0 -and -not $e.Current.IsOffscreen) { return [ordered]@{ x = [int]$b.X; y = [int]$b.Y; w = [int]$b.Width; h = [int]$b.Height; name = $e.Current.Name; type = $e.Current.ControlType.ProgrammaticName } }
      }
    } catch {}
  }
  $null
}
function Explorer-Pid { $q = [uint32]0; [void][W]::GetWindowThreadProcessId([W]::FindWindow("Shell_TrayWnd", $null), [ref]$q); $q }
# Explorer's other top-level windows on screen (the hidden icons flyout is one).
function Explorer-Popups {
  $pid0 = [int](Explorer-Pid); $bar = [W]::FindWindow("Shell_TrayWnd", $null).ToInt64()
  @($UIA::RootElement.FindAll([Windows.Automation.TreeScope]::Children, [Windows.Automation.Condition]::TrueCondition) | Where-Object {
    try { $_.Current.ProcessId -eq $pid0 -and $_.Current.NativeWindowHandle -ne $bar -and -not $_.Current.IsOffscreen -and $_.Current.ClassName -notin @("Progman", "WorkerW", "Shell_SecondaryTrayWnd") } catch { $false } })
}
function Tray-Button([bool]$open = $true) {
  $bar = [W]::FindWindow("Shell_TrayWnd", $null)
  if ($bar -eq [IntPtr]::Zero) { return $null }
  $b = Named-Button $bar
  if ($b) { $b.where = "on the taskbar"; return $b }
  foreach ($w in (Explorer-Popups)) { $b = Named-Button $w; if ($b) { $b.where = "under Show Hidden Icons ($($w.Current.ClassName))"; return $b } }
  if (-not $open) { return $null }
  $arrow = foreach ($e in (All-Els $bar)) { try { if ($e.Current.Name -eq "Show Hidden Icons") { $e; break } } catch {} }
  if (-not $arrow) { return $null }
  $a = $arrow.Current.BoundingRectangle
  Click-At ([int]($a.X + $a.Width / 2)) ([int]($a.Y + $a.Height / 2))
  try {
    Wait-Until "the hidden icons" {
      foreach ($w in (Explorer-Popups)) { $b = Named-Button $w; if ($b) { $b.where = "under Show Hidden Icons ($($w.Current.ClassName))"; return $b } }
    } 5
  } catch {
    Log "after a click on Show Hidden Icons, Explorer shows: $((Explorer-Popups | ForEach-Object { "$($_.Current.ClassName) '$($_.Current.Name)'" }) -join '; ') (overflow-tree.txt)"
    $tree = foreach ($w in (Explorer-Popups)) { foreach ($e in (All-Els $w)) { try { $b = $e.Current.BoundingRectangle; "{0} | '{1}' | {2},{3} {4}x{5}" -f $e.Current.ControlType.ProgrammaticName, ($e.Current.Name -replace "`r?`n", ' / '), $b.X, $b.Y, $b.Width, $b.Height } catch {} } }
    Add-Content (Join-Path $out "overflow-tree.txt") (@("---- $(Get-Date -Format HH:mm:ss)") + @($tree)) -Encoding utf8
    $null
  }
}
# Closes the hidden icons flyout if it is open.
function Close-Overflow { if (@(Explorer-Popups).Count) { Press-Key 0x1B; Start-Sleep -Milliseconds 300 } }
function Menu-Window { [W]::FindClass([uint32]$script:proc.Id, "#32768", $true) }
# Opens the icon's menu as a person does: a real right-click on the icon.
# When the icon cannot be clicked (the taskbar shows no button for it), the
# menu is opened with what Windows sends the icon's window for a right
# click, and the report says so.
function Open-TrayMenu([bool]$allowMessage = $true) {
  $tray = Tray-Window
  if ($tray -eq [IntPtr]::Zero) { throw "the shell has no tray window" }
  $r = Tray-Button
  if ($r) {
    $cx = $r.x + [int]($r.w / 2); $cy = $r.y + [int]($r.h / 2)
    # Come over the icon as a hand does, rest, then press and release.
    [K]::MouseTo($cx - 6, $cy - 4); Start-Sleep -Milliseconds 120
    [K]::MouseTo($cx, $cy); Start-Sleep -Milliseconds 400
    [K]::RightButton($true); Start-Sleep -Milliseconds 90; [K]::RightButton($false)
    try { $m = Wait-Until "the tray menu" { $w = Menu-Window; if ($w -ne [IntPtr]::Zero) { $w } } 5; $script:menuBy = "a right-click on the icon"; return $m } catch {}
    Shot-Screen "after-right-click"
    # Whatever the click opened instead (the taskbar's own menu) is closed.
    if ([W]::VisibleMenus().Count) { Press-Key 0x1B; Start-Sleep -Milliseconds 300 }
    if (-not $allowMessage) { throw "a right-click on the icon at $cx,$cy opened no menu of the shell's within 5 s (screen-after-right-click.png)" }
  }
  [void][W]::PostMessage($tray, $WM_USER_TRAYICON, [IntPtr]$script:trayId, [IntPtr]0x0204)
  [void][W]::PostMessage($tray, $WM_USER_TRAYICON, [IntPtr]$script:trayId, [IntPtr]0x0205)
  $script:menuBy = "the icon window's right-click message (no click on the icon)"
  Wait-Until "the tray menu" { $w = Menu-Window; if ($w -ne [IntPtr]::Zero) { $w } } 10
}
function Menu-Items($menu) {
  @(foreach ($line in [W]::MenuItems($menu)) {
    $p = $line.Split("|"); $v = $p[3].Split(",") | ForEach-Object { [int]$_ }
    if ($p[2] -eq "1") { continue }
    [ordered]@{ name = $p[0]; checked = ($p[1] -eq "1"); x = $v[0]; y = $v[1]; w = $v[2]; h = $v[3] }
  })
}
# Esc reaches the menu only when the shell was let into the foreground; a
# menu left open holds the shell's UI thread in its loop (the pill cannot
# show), so it is then ended with WM_CANCELMODE to the icon's window.
function Close-Menu {
  if ((Menu-Window) -eq [IntPtr]::Zero) { return }
  Press-Key 0x1B; Start-Sleep -Milliseconds 300
  if ((Menu-Window) -ne [IntPtr]::Zero) {
    [void][W]::PostMessage((Tray-Window), 0x001F, [IntPtr]::Zero, [IntPtr]::Zero)
    try { Wait-Until "the menu to close" { (Menu-Window) -eq [IntPtr]::Zero } 5 | Out-Null } catch { Note "the tray menu could not be closed" }
  }
}
# Chooses an item with a real click on it, and waits for the shell to log
# the choice, so a click that missed the item fails here, saying so, and not
# later as a wait for what the item should have done.
function Invoke-TrayItem([string]$name) {
  $chosen = "Tray menu: $name"
  $chosenBefore = Count-In (Shell-Log) $chosen
  $menu = Open-TrayMenu
  Start-Sleep -Milliseconds 300
  $item = Menu-Items $menu | Where-Object { $_.name -eq $name } | Select-Object -First 1
  if (-not $item) { Close-Menu; throw "the tray menu has no item '$name'" }
  Click-At ($item.x + [int]($item.w / 2)) ($item.y + [int]($item.h / 2))
  try { Wait-Until "the menu to close" { (Menu-Window) -eq [IntPtr]::Zero } 5 | Out-Null } catch { Close-Menu; throw "the menu stayed open after a click on '$name'" }
  Close-Overflow
  Log "tray menu: clicked '$name' (menu opened by $($script:menuBy))"
  try { Wait-Until "the shell to log '$chosen'" { (Count-In (Shell-Log) $chosen) -gt $chosenBefore } 10 | Out-Null }
  catch { Shot-Screen "after-menu-click"; throw "the click on '$name' (menu opened by $($script:menuBy)) did not reach the shell: its log has no new '$chosen' within 10 s (screen-after-menu-click.png)" }
}

# ---- memory ------------------------------------------------------------------
function Private-WorkingSet([int]$id) {
  $name = (Get-Process -Id $id).ProcessName
  try { return (Get-Counter -Counter "\Process V2($name`:$id)\Working Set - Private" -ErrorAction Stop).CounterSamples[0].CookedValue } catch {}
  try { return [double](Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess = $id" -ErrorAction Stop | Select-Object -First 1).WorkingSetPrivate } catch {}
  $null
}
function Sample([string]$point) {
  $id = $script:proc.Id; $p = Get-Process -Id $id
  $ws = @(); $pb = @()
  for ($i = 0; $i -lt 5; $i++) {
    if ($i -gt 0) { Start-Sleep -Milliseconds 600 }
    $v = Private-WorkingSet $id; if ($null -ne $v) { $ws += $v }
    $p.Refresh(); $pb += $p.PrivateMemorySize64
  }
  $median = { param($xs) $s = @($xs | Sort-Object); if ($s.Count -eq 0) { $null } else { $s[[int][math]::Floor(($s.Count - 1) / 2)] } }
  # The speech engine runs in processes of its own (whisper-server), apart
  # from the shell's: listed beside it, never added in.
  $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $id" | ForEach-Object {
    $c = Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue
    if ($c) { [ordered]@{ name = $c.ProcessName; privateWorkingSetMb = $(try { [math]::Round((Private-WorkingSet $c.Id) / 1MB, 1) } catch { $null }); privateBytesMb = [math]::Round($c.PrivateMemorySize64 / 1MB, 1) } }
  })
  $m = [ordered]@{
    point = $point
    privateWorkingSetMb = if ($ws.Count) { [math]::Round((& $median $ws) / 1MB, 2) } else { $null }
    privateBytesMb = [math]::Round((& $median $pb) / 1MB, 2)
    workingSetMb = [math]::Round($p.WorkingSet64 / 1MB, 2)
    threads = $p.Threads.Count
    handles = $p.HandleCount
    windows = @([W]::Windows([uint32]$id))
    pillMade = ((Pill) -ne [IntPtr]::Zero)
    speechProcesses = $children
  }
  [void]$report.memory.Add($m)
  Log "memory, ${point}: $($m.privateWorkingSetMb) MB private working set, $($m.privateBytesMb) MB private bytes (commit); pill made: $($m.pillMade); speech processes: $(($children | ForEach-Object { "$($_.name) $($_.privateWorkingSetMb) MB" }) -join ', ')"
  $m
}

# ---- the stand-in app ------------------------------------------------------
$script:target = $null
function Start-Target {
  $info = Join-Path $work "target.json"
  $script:targetProc = Start-Process powershell -PassThru -ArgumentList @("-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-File", (Resolve-Path "app\e2e\windows\target.ps1").Path, "-Title", "Scribe-stand-in-app", "-InfoPath", $info, "-Left", "40", "-Top", "40")
  $json = Wait-Until "the stand-in app" { if (Test-Path $info) { Get-Content -Raw $info } } 60
  $script:target = $json | ConvertFrom-Json
  Log "stand-in app: form $($script:target.form), text box $($script:target.box)"
}
function Target-Front {
  $form = [IntPtr][int64]$script:target.form
  for ($i = 0; $i -lt 5; $i++) {
    if ([W]::GetForegroundWindow() -eq $form) { return $true }
    $r = New-Object W+RECT; [void][W]::GetWindowRect($form, [ref]$r)
    Click-At ($r.L + 200) ($r.T + 120)
  }
  [W]::GetForegroundWindow() -eq $form
}
function Target-Text { [W]::Text([IntPtr][int64]$script:target.box) }

function Words-In([string]$text) {
  $low = $text.ToLowerInvariant()
  @($JFK_WORDS | Where-Object { $low -match "\b$_\b" })
}

# =============================================================================
try {
  $os = Get-CimInstance Win32_OperatingSystem
  $report.machine.os = "$($os.Caption) $($os.Version)"
  $report.machine.started = $started.ToString("s")
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null; Start-Sleep -Seconds 2 } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
  $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $report.machine.screen = "$($screen.Width)x$($screen.Height)"
  Log "machine: $($report.machine.os), screen $($report.machine.screen)"

  # ---- the taskbar the tray icon lives in ---------------------------------------
  # A runner's session may have no Explorer shell, and so no notification
  # area: Windows then refuses every tray icon. This throwaway runner gets
  # one, as a person's desktop has.
  $report.machine.explorerRunning = [bool](Get-Process explorer -ErrorAction SilentlyContinue)
  $report.machine.taskbarAtStart = [bool]([W]::FindWindow("Shell_TrayWnd", $null) -ne [IntPtr]::Zero)
  if (-not $report.machine.taskbarAtStart) {
    Start-Process explorer.exe
    try { Wait-Until "the taskbar" { [W]::FindWindow("Shell_TrayWnd", $null) -ne [IntPtr]::Zero } 60 | Out-Null; Start-Sleep -Seconds 5 } catch { Note "no taskbar after starting Explorer: the tray checks will fail" }
  }
  $report.machine.taskbar = [bool]([W]::FindWindow("Shell_TrayWnd", $null) -ne [IntPtr]::Zero)
  Log "Explorer running at start: $($report.machine.explorerRunning); taskbar at start: $($report.machine.taskbarAtStart); taskbar now: $($report.machine.taskbar)"

  # ---- start as at sign-in: the engine and the tray, no window ----------------
  Start-Shell @("--minimized")
  Try-Check "M" "idle" "Memory at idle: engine and tray, no window, pill never made" {
    Start-Sleep -Seconds 8
    $m = Sample "idle, started as at sign-in"
    # The shell's own windows a person could see (its hidden helper windows,
    # winit's event target and the single-copy guard's, are not).
    $windows = @($m.windows | Where-Object { $_.EndsWith("|1") -and ($_.StartsWith("Scribe Dev (native shell)|") -or $_.StartsWith("$PILL_TITLE|")) })
    Check "M" "idle" "Memory at idle: engine and tray, no window, pill never made" (Verdict ((-not $m.pillMade) -and $windows.Count -eq 0 -and $null -ne $m.privateWorkingSetMb)) "private working set $($m.privateWorkingSetMb) MB, private bytes $($m.privateBytesMb) MB; windows on screen: $($windows.Count); every top-level window: $($m.windows -join '; '); pill made: $($m.pillMade); the speech engine apart: $(($m.speechProcesses | ForEach-Object { "$($_.name) $($_.privateWorkingSetMb) MB" }) -join ', ')"
  }

  # ---- T: the tray -------------------------------------------------------------
  Try-Check "T" "icon" "The tray icon is registered with Windows and shown in the notification area" {
    $tray = Tray-Window
    $script:trayId = if ($tray -ne [IntPtr]::Zero) { Tray-Id $tray } else { 0 }
    $r = Tray-Rect
    $taskbarTree = foreach ($e in (All-Els ([W]::FindWindow("Shell_TrayWnd", $null)))) { try { $b = $e.Current.BoundingRectangle; "{0} | '{1}' | {2},{3} {4}x{5}" -f $e.Current.ControlType.ProgrammaticName, ($e.Current.Name -replace "`r?`n", ' / '), $b.X, $b.Y, $b.Width, $b.Height } catch {} }
    Set-Content (Join-Path $out "taskbar-tree.txt") $taskbarTree -Encoding utf8
    $button = Tray-Button
    $report.tray = [ordered]@{ window = $tray.ToInt64(); id = $script:trayId; windowsRect = $r; button = $button; shellSays = $script:trayLine }
    $evidence = "tray window 0x$('{0:x}' -f $tray.ToInt64()); Windows knows icon number $($script:trayId) of it"
    $evidence += if ($r) { " and reports $($r.x),$($r.y) ($($r.w)x$($r.h))" } else { ", but not where it is" }
    if ($button) {
      # The icon and what is around it, as a person sees it.
      $bmp = [Px]::Grab([math]::Max(0, $button.x - 120), [math]::Max(0, $button.y - 40), 240 + $button.w, $button.h + 80)
      $bmp.Save((Join-Path $out "tray-icon.png"), [Drawing.Imaging.ImageFormat]::Png)
      $bmp.Dispose()
      $evidence += "; shown $($button.where) as $($button.type) '$($button.name -replace "`r?`n", ' / ')' at $($button.x),$($button.y) ($($button.w)x$($button.h))"
    } else { $evidence += "; no button named '$($script:appName) - ...' on the taskbar or under Show Hidden Icons" }
    Close-Overflow
    Check "T" "icon" "The tray icon is registered with Windows and shown in the notification area" (Verdict ($r -and $button -and $script:trayLine.StartsWith("The tray icon is in the notification area"))) "$evidence; the shell's log: '$($script:trayLine)' (picture: tray-icon.png)"
  }
  Try-Check "T" "theme" "The tray icon is dark on a light taskbar and white on a dark one, while Scribe runs" {
    $key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
    if (-not (Test-Path $key)) { New-Item -Force $key | Out-Null }
    $was = (Get-ItemProperty $key).SystemUsesLightTheme
    $lightBefore = [bool]$was
    $ok = $true
    $evidence = @("SystemUsesLightTheme at the start: $(if ($null -eq $was) { 'not there' } else { $was })")
    # The other theme first, then this one, so each is a change.
    foreach ($light in @((-not $lightBefore), $lightBefore)) {
      $word = if ($light) { "light" } else { "dark" }
      $drawn = "Drew the tray icon for a $word taskbar"
      $had = Count-In (Shell-Log) $drawn
      Set-ItemProperty $key -Name SystemUsesLightTheme -Value ([int]$light) -Type DWord
      [W]::ThemeChanged()
      Wait-Until "the shell to log '$drawn'" { (Count-In (Shell-Log) $drawn) -gt $had } 10 | Out-Null
      Start-Sleep -Milliseconds 1500
      $b = Tray-Button
      if (-not $b) { $ok = $false; $evidence += "${word}: the icon was not found on the taskbar"; continue }
      $bmp = [Px]::Grab($b.x, $b.y, $b.w, $b.h)
      $bmp.Save((Join-Path $out "tray-icon-$word.png"), [Drawing.Imaging.ImageFormat]::Png)
      $ink = if ($light) { [Px]::CountNear($bmp, 0x1b, 0x24, 0x30, 6) } else { [Px]::CountNear($bmp, 255, 255, 255, 2) }
      $all = $bmp.Width * $bmp.Height
      $bmp.Dispose()
      Close-Overflow
      # At 100 percent the microphone fills some 70 pixels whole. Its color
      # over most of the button would be the background, not the icon.
      if ($ink -lt 40 -or $ink -gt $all / 2) { $ok = $false }
      $evidence += "${word}: $ink of the button's $all pixels have the microphone's color (tray-icon-$word.png)"
    }
    Check "T" "theme" "The tray icon is dark on a light taskbar and white on a dark one, while Scribe runs" (Verdict $ok) ($evidence -join "; ")
  }
  Try-Check "T" "menu" "A right-click on the icon opens the menu with the eight items, Launch at startup unticked" {
    $menu = Open-TrayMenu $false
    Start-Sleep -Milliseconds 400
    $items = Menu-Items $menu
    $names = @($items | ForEach-Object { $_.name })
    $launch = $items | Where-Object { $_.name -eq "Launch at startup" } | Select-Object -First 1
    Set-Content (Join-Path $out "tray-menu.txt") ($items | ForEach-Object { "$($_.name) | checked: $($_.checked) | $($_.x),$($_.y) $($_.w)x$($_.h)" }) -Encoding utf8
    $r = New-Object W+RECT; [void][W]::GetWindowRect($menu, [ref]$r)
    $bmp = [Px]::Grab($r.L, $r.T, $r.R - $r.L, $r.B - $r.T); $bmp.Save((Join-Path $out "tray-menu.png"), [Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    Close-Menu; Close-Overflow; Shot-Screen "after-menu"
    $byClick = $script:menuBy -eq "a right-click on the icon"
    $ok = $byClick -and (($names -join "|") -eq ($TRAY_ITEMS -join "|")) -and $launch -and -not $launch.checked
    Check "T" "menu" "A right-click on the icon opens the menu with the eight items, Launch at startup unticked" (Verdict $ok) "opened by $($script:menuBy); the menu says: $($names -join ', '); Launch at startup ticked: $($launch.checked)"
  }

  # ---- D and P: a dictation into the stand-in app --------------------------------
  Start-Target
  $front = Target-Front
  $report.foreground.targetInFront = $front
  if (-not $front) { Note "the stand-in app could not be made the foreground window; the paste and focus checks will fail" }
  $form = [IntPtr][int64]$script:target.form
  Clipboard-Set "clipboard before the dictation"
  Watch-Foreground $form
  $before = Count-In (Shell-Log) $CLIP_FINISHED
  Second-Launch @("toggle")

  Try-Check "P" "shown" "The pill shows for the dictation, a tool window that never takes the focus" {
    try { Wait-Until "the pill" { Pill-Shown } 60 | Out-Null } catch { Shot-Screen "no-pill"; throw }
    $h = Pill
    $ex = [W]::GetWindowLongPtr($h, -20).ToInt64()
    $flags = [ordered]@{ toolWindow = (($ex -band 0x80) -ne 0); noActivate = (($ex -band 0x08000000) -ne 0); topmost = (($ex -band 0x8) -ne 0); appWindow = (($ex -band 0x40000) -ne 0) }
    $fgNow = [W]::GetForegroundWindow()
    $status = Wait-Until "the status Recording" { $s = Status; if ($s -eq "Recording") { $s } } 30
    Check "P" "shown" "The pill shows for the dictation, a tool window that never takes the focus" (Verdict ($flags.toolWindow -and $flags.noActivate -and $flags.topmost -and -not $flags.appWindow -and $fgNow -eq $form)) ("status {0}; window 0x{7:x}, extended style 0x{1:x8} (tool window {2}, no-activate {3}, topmost {4}, app window {5}); foreground still the stand-in app: {6}; every window titled '{8}': {9}" -f $status, $ex, $flags.toolWindow, $flags.noActivate, $flags.topmost, $flags.appWindow, ($fgNow -eq $form), $h.ToInt64(), $PILL_TITLE, ([W]::Titled([uint32]$script:proc.Id, $PILL_TITLE) -join '; '))
  }
  Try-Check "P" "recording" "Recording: the text layout, the waveform moving, the live text" {
    Start-Sleep -Milliseconds 1500
    $r = Pill-Rect
    $a = Shot-Pill "pill-recording-1"; Start-Sleep -Milliseconds 400; $b = Shot-Pill "pill-recording-2"
    # The waveform's amber (#fbbf24) on the pill, and that it moves.
    $amberA = [Px]::CountNear($a, 0xfb, 0xbf, 0x24, 40); $amberB = [Px]::CountNear($b, 0xfb, 0xbf, 0x24, 40)
    $m = Sample "recording, the pill animating"
    $names = Pill-Names
    Dump-Pill "recording" | Out-Null
    $a.Dispose(); $b.Dispose()
    $ok = ($r.w -eq 320) -and ($r.h -ge 80) -and ($amberA -gt 20) -and ($amberA -ne $amberB) -and ($names -contains "Stop dictation")
    Check "P" "recording" "Recording: the text layout, the waveform moving, the live text" (Verdict $ok) "window $($r.w)x$($r.h) at $($r.x),$($r.y); amber waveform pixels $amberA then $amberB; the pill says: $(($names | Where-Object { $_ }) -join ' / '); memory $($m.privateWorkingSetMb) MB private working set"
  }
  Wait-Until "the clip to finish" { (Count-In (Shell-Log) $CLIP_FINISHED) -gt $before } 90 | Out-Null
  Try-Check "P" "live" "The live text shows the words heard so far" {
    $live = Wait-Until "live words on the pill" { $t = (Pill-Names | Where-Object { (Words-In $_).Count -ge 3 }) | Select-Object -First 1; if ($t) { $t } } 30
    Check "P" "live" "The live text shows the words heard so far" "pass" "the pill shows: '$live'"
  }
  Second-Launch @("toggle")
  Try-Check "D" "transcribed" "Whisper transcribes the clip; the pill confirms it with the words" {
    Wait-Until "Transcribed on the pill" { Pill-Says "Transcribed" } 120 | Out-Null
    Start-Sleep -Milliseconds 500
    $names = Pill-Names
    $words = $names | Where-Object { (Words-In $_).Count -ge 5 } | Select-Object -First 1
    $bmp = Shot-Pill "pill-confirm"; $bmp.Dispose()
    Dump-Pill "confirm" | Out-Null
    $r = Pill-Rect
    # The clip's sentence is three lines of the pill's text: the window fits
    # them (the head and three lines, about 110 px), short of the 150 px
    # a longer one is held to.
    $ok = $words -and ($names -contains "Copy") -and $r.w -eq 320 -and $r.h -lt 150
    Check "D" "transcribed" "Whisper transcribes the clip; the pill confirms it with the words" (Verdict $ok) "the pill says: $(($names | Where-Object { $_ }) -join ' / '); window $($r.w)x$($r.h)"
  }
  Try-Check "D" "pasted" "The words are pasted into the app that had the focus" {
    $text = Wait-Until "the paste" { $t = Target-Text; if ((Words-In $t).Count -ge 5) { $t } } 30
    Check "D" "pasted" "The words are pasted into the app that had the focus" "pass" "the stand-in app's text box: '$text'"
  }
  Try-Check "P" "copy" "Copy puts the transcript on the clipboard and says Copied, without taking the focus" {
    Clipboard-Set "something else"
    $copy = Pill-El "Copy"
    if (-not $copy) { throw "the pill has no Copy button" }
    $b = $copy.Current.BoundingRectangle
    Click-At ([int]($b.X + $b.Width / 2)) ([int]($b.Y + $b.Height / 2))
    $said = Wait-Until "Copied" { Pill-Says "Copied" } 10
    $clip = Wait-Until "the transcript on the clipboard" { $c = Clipboard-Text; if ((Words-In $c).Count -ge 5) { $c } } 10
    $bmp = Shot-Pill "pill-copied"; $bmp.Dispose()
    $fgNow = [W]::GetForegroundWindow()
    Check "P" "copy" "Copy puts the transcript on the clipboard and says Copied, without taking the focus" (Verdict ($fgNow -eq $form)) "clipboard: '$clip'; foreground still the stand-in app: $($fgNow -eq $form)"
  }
  Try-Check "P" "hides" "The confirmation goes after its 8 seconds and the pill hides" {
    $t0 = Get-Date
    Wait-Until "the pill to hide" { -not (Pill-Shown) } 20 | Out-Null
    Check "P" "hides" "The confirmation goes after its 8 seconds and the pill hides" "pass" ("hidden {0:n1} s after Copy; status {1}" -f ((Get-Date) - $t0).TotalSeconds, (Status))
  }

  # ---- a click on the pill stops the dictation -----------------------------------
  [void](Target-Front)
  $before = Count-In (Shell-Log) $CLIP_FINISHED
  Second-Launch @("toggle")
  Try-Check "P" "click" "A click on the pill stops the dictation, and the focus stays" {
    Wait-Until "the pill" { Pill-Shown } 30 | Out-Null
    Wait-Until "the clip to finish" { (Count-In (Shell-Log) $CLIP_FINISHED) -gt $before } 90 | Out-Null
    $r = Pill-Rect
    Click-At ($r.x + [int]($r.w / 2)) ($r.y + [int]($r.h / 2))
    $after = Wait-Until "the dictation to stop" { $s = Status; if ($s -and $s -ne "Recording") { $s } } 15
    Wait-Until "Transcribed on the pill" { Pill-Says "Transcribed" } 120 | Out-Null
    $fgNow = [W]::GetForegroundWindow()
    Check "P" "click" "A click on the pill stops the dictation, and the focus stays" (Verdict ($fgNow -eq $form)) "status after the click: $after; the log says '$(if ((Shell-Log).Contains('The pill was clicked: stopping the dictation')) { 'The pill was clicked: stopping the dictation' } else { 'nothing of the click' })'; foreground still the stand-in app: $($fgNow -eq $form)"
    Wait-Until "the pill to hide" { -not (Pill-Shown) } 20 | Out-Null
  }

  # ---- a drag moves the pill and saves the spot --------------------------------
  [void](Target-Front)
  $before = Count-In (Shell-Log) $CLIP_FINISHED
  Second-Launch @("toggle")
  Try-Check "P" "drag" "A drag moves the pill without stopping the dictation, and the spot is saved" {
    Wait-Until "the pill" { Pill-Shown } 30 | Out-Null
    Start-Sleep -Milliseconds 500
    $r0 = Pill-Rect
    $sx = $r0.x + [int]($r0.w / 2); $sy = $r0.y + 20
    [K]::MouseTo($sx, $sy); Start-Sleep -Milliseconds 150
    [K]::MouseButton($true); Start-Sleep -Milliseconds 80
    for ($i = 1; $i -le 12; $i++) { [K]::MouseTo($sx - 10 * $i, $sy - 5 * $i); Start-Sleep -Milliseconds 40 }
    Start-Sleep -Milliseconds 150
    [K]::MouseButton($false); Start-Sleep -Milliseconds 300
    $r1 = Pill-Rect
    $status = Status
    $saved = Wait-Until "the position saved" { if ((Shell-Log).Contains("Saved the pill's position $($r1.x),$($r1.y)")) { $true } } 10
    $fgNow = [W]::GetForegroundWindow()
    # The bottom edge: live text arriving during a drag grows the pill
    # upward (once its top moved 96 for a drag of 60, its bottom exactly 60).
    $moved = ($r1.x -eq $r0.x - 120) -and ($r1.y + $r1.h -eq $r0.y + $r0.h - 60)
    # How many moves the pill handled for the 12 sent: winit drops a move
    # whose spot inside the pill is the one it saw last (and Windows adds
    # one when the pill moves under the cursor), and the pill ends where the
    # button went up whatever the count.
    $dragLines = [regex]::Matches((Shell-Log), "The pill was dragged to [-\d]+,[-\d]+ \((\d+) moves seen")
    $moves = if ($dragLines.Count) { $dragLines[$dragLines.Count - 1].Groups[1].Value } else { "?" }
    Check "P" "drag" "A drag moves the pill without stopping the dictation, and the spot is saved" (Verdict ($moved -and $status -eq "Recording" -and $fgNow -eq $form)) "from $($r0.x),$($r0.y) ($($r0.w)x$($r0.h)) to $($r1.x),$($r1.y) ($($r1.w)x$($r1.h)) (moved by 120,60, bottom edge: $moved; the pill handled $moves moves for the 12 sent); status $status; saved: $saved; foreground still the stand-in app: $($fgNow -eq $form)"
    $script:draggedTo = $r1
  }
  Wait-Until "the clip to finish" { (Count-In (Shell-Log) $CLIP_FINISHED) -gt $before } 90 | Out-Null
  Second-Launch @("toggle")
  Wait-Until "the dictation to end" { $s = Status; $s -eq "Idle" -or $s -eq "Ready" } 120 | Out-Null
  Wait-Until "the pill to hide" { -not (Pill-Shown) } 30 | Out-Null

  $seen = Stop-Watch
  $report.foreground.otherWindowsSeen = @($seen)
  Try-Check "P" "focus" "The pill never took the foreground during the three dictations" {
    $pill = (Pill).ToInt64()
    $took = @($seen | Where-Object { $_ -eq $pill }).Count -gt 0
    Check "P" "focus" "The pill never took the foreground during the three dictations" (Verdict (-not $took)) "foreground sampled every 50 ms; windows other than the stand-in app seen in front: $(if ($seen.Count) { ($seen | ForEach-Object { '0x{0:x}' -f $_ }) -join ', ' } else { 'none' }); the pill (0x$('{0:x}' -f $pill)) among them: $took"
  }

  Try-Check "M" "after" "Memory at idle again after three dictations, the pill made and hidden" {
    Start-Sleep -Seconds 10
    $m = Sample "idle after three dictations (pill made and hidden, no window)"
    Check "M" "after" "Memory at idle again after three dictations, the pill made and hidden" (Verdict ($m.pillMade -and $null -ne $m.privateWorkingSetMb)) "private working set $($m.privateWorkingSetMb) MB, private bytes $($m.privateBytesMb) MB; pill made: $($m.pillMade); the speech engine apart: $(($m.speechProcesses | ForEach-Object { "$($_.name) $($_.privateWorkingSetMb) MB" }) -join ', ')"
  }

  # ---- L: all-day listening's marks ------------------------------------------------
  [void](Target-Front)
  Try-Check "L" "opens" "The on-screen mark shows once listening is set up, says Recording room for ten seconds, and never takes the focus" {
    $none = (Mark) -eq [IntPtr]::Zero
    Watch-Foreground $form
    Show-Listening "listening"
    Wait-Until "the mark" { Mark-Shown } 15 | Out-Null
    $t0 = Get-Date
    Start-Sleep -Milliseconds 500
    $wide = Mark-Rect
    $names = Mark-Names
    Shot-Mark "listening-mark-recording-room"
    $ex = [W]::GetWindowLongPtr((Mark), -20).ToInt64()
    $flags = [ordered]@{ toolWindow = (($ex -band 0x80) -ne 0); noActivate = (($ex -band 0x08000000) -ne 0); topmost = (($ex -band 0x8) -ne 0); appWindow = (($ex -band 0x40000) -ne 0) }
    Wait-Until "the words to go" { (Mark-Rect).w -eq 32 } 20 | Out-Null
    $after = ((Get-Date) - $t0).TotalSeconds
    $small = Mark-Rect
    $seen = Stop-Watch
    # The words grow to the left: the mark's right edge stays.
    $edge = ($wide.x + $wide.w) -eq ($small.x + $small.w)
    $says = @($names | Where-Object { $_ -like "Listening since*" }).Count -gt 0
    $ok = $none -and $wide.w -gt 90 -and $wide.h -eq 32 -and $small.h -eq 32 -and $edge -and $after -gt 8 -and $after -lt 12.5 -and $flags.toolWindow -and $flags.noActivate -and $flags.topmost -and -not $flags.appWindow -and $seen.Count -eq 0 -and $says
    Check "L" "opens" "The on-screen mark shows once listening is set up, says Recording room for ten seconds, and never takes the focus" (Verdict $ok) ("no window before: {0}; {1}x{2} at {3},{4}, then {5}x{6} at {7},{8} after {9:n1} s; right edge kept: {10}; extended style 0x{11:x8}; it says to a screen reader: {12}; other windows seen in front: {13}" -f $none, $wide.w, $wide.h, $wide.x, $wide.y, $small.w, $small.h, $small.x, $small.y, $after, $edge, $ex, (($names | Where-Object { $_ }) -join ' / '), $seen.Count)
  }
  Try-Check "L" "click" "A click on the mark does what the state offers, and the focus stays" {
    [void](Target-Front)
    Show-Listening "paused"
    Wait-Until "the paused mark" { (Mark-Names) -contains "Paused: Discord is using the microphone" } 10 | Out-Null
    $r = Mark-Rect
    $said = "The listening mark was clicked: Resume"
    $before = Count-In (Shell-Log) $said
    Click-At ($r.x + 16) ($r.y + 16)
    Wait-Until "the click in the log" { (Count-In (Shell-Log) $said) -gt $before } 10 | Out-Null
    $fgNow = [W]::GetForegroundWindow()
    Check "L" "click" "A click on the mark does what the state offers, and the focus stays" (Verdict ($fgNow -eq $form)) "the log says '$said'; foreground still the stand-in app: $($fgNow -eq $form)"
  }
  Try-Check "L" "drag" "A drag moves the mark without clicking it, and the spot is saved" {
    $r0 = Mark-Rect
    $clicks = Count-In (Shell-Log) "The listening mark was clicked"
    $sx = $r0.x + 16; $sy = $r0.y + 16
    [K]::MouseTo($sx, $sy); Start-Sleep -Milliseconds 150
    [K]::MouseButton($true); Start-Sleep -Milliseconds 80
    for ($i = 1; $i -le 12; $i++) { [K]::MouseTo($sx - 10 * $i, $sy - 5 * $i); Start-Sleep -Milliseconds 40 }
    Start-Sleep -Milliseconds 150
    [K]::MouseButton($false); Start-Sleep -Milliseconds 300
    $r1 = Mark-Rect
    $saved = Wait-Until "the position saved" { if ((Shell-Log).Contains("Saved the listening mark's position $($r1.x),$($r1.y)")) { $true } } 10
    $noClick = (Count-In (Shell-Log) "The listening mark was clicked") -eq $clicks
    $fgNow = [W]::GetForegroundWindow()
    $moved = ($r1.x -eq $r0.x - 120) -and ($r1.y -eq $r0.y - 60)
    Check "L" "drag" "A drag moves the mark without clicking it, and the spot is saved" (Verdict ($moved -and $noClick -and $fgNow -eq $form)) "from $($r0.x),$($r0.y) to $($r1.x),$($r1.y) (moved by 120,60: $moved); no click: $noClick; saved: $saved; foreground still the stand-in app: $($fgNow -eq $form)"
    $script:markAt = $r1
  }
  Try-Check "L" "full-screen" "The mark goes while a full-screen app is in front, and comes back" {
    $game = Start-FullScreenApp
    try {
      Wait-Until "the mark to go" { -not (Mark-Shown) } 10 | Out-Null
      # A new state brings nothing over the game.
      Show-Listening "listening"
      Start-Sleep -Seconds 2
      $stays = -not (Mark-Shown)
      Shot-Screen "full-screen-app"
    } finally { End-FullScreenApp $game }
    [void](Target-Front)
    Wait-Until "the mark to come back" { Mark-Shown } 10 | Out-Null
    Check "L" "full-screen" "The mark goes while a full-screen app is in front, and comes back" (Verdict $stays) "hidden with the app in front, also after a new state: $stays; shown again once the stand-in app was in front (picture: screen-full-screen-app.png)"
  }
  # Each question on its card, answered by a real click. Nothing listens here,
  # so the engine takes no answer: the made-up state after the click is what
  # it would have said.
  $questions = @(
    [ordered]@{ word = "guest"; title = "Is everyone all right with recording?"; words = '"This computer can record what we say and turn it into text. Is that all right with you?"'; no = "Stay paused"; yes = "Everyone said yes"; click = "Stay paused" },
    [ordered]@{ word = "call"; title = "Call in Discord. Has everyone agreed to be recorded?"; words = "Scribe doesn't listen until you answer."; no = "Pause for this call"; yes = "Yes, keep listening"; click = "Pause for this call" },
    [ordered]@{ word = "still-here"; title = "Are you still here?"; words = 'Say "keep listening", or touch the mouse or keyboard. Scribe pauses at 3:07 PM if nobody answers.'; no = "Pause now"; yes = "Keep listening"; click = "Keep listening" })
  foreach ($q in $questions) {
    $id = "question-$($q.word)"
    $what = "'$($q.title)' stands beside the mark on the screen, a click answers it, and the focus never moves"
    Try-Check "L" $id $what {
      [void](Target-Front)
      $noneBefore = -not (Card-Shown)
      Watch-Foreground $form
      try {
        Show-Listening "ask-$($q.word)"
        Wait-Until "the card" { Card-Shown } 15 | Out-Null
        # Past the half second in which a click does nothing.
        Start-Sleep -Milliseconds 1200
        $c = Card-Rect; $m = Mark-Rect
        $names = Card-Names
        Shot-Card $id
        $ex = [W]::GetWindowLongPtr((Card), -20).ToInt64()
        $style = (($ex -band 0x80) -ne 0) -and (($ex -band 0x08000000) -ne 0) -and (($ex -band 0x8) -ne 0) -and (($ex -band 0x40000) -eq 0)
        $says = ($names -contains "$($q.title) $($q.words)") -and ($names -contains $q.no) -and ($names -contains $q.yes)
        $s = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
        $inside = $c.x -ge $s.X -and $c.y -ge $s.Y -and ($c.x + $c.w) -le ($s.X + $s.Width) -and ($c.y + $c.h) -le ($s.Y + $s.Height)
        $gap = $m.y - ($c.y + $c.h)
        $said = "was answered on its card: $($q.click)"
        $before = Count-In (Shell-Log) $said
        $b = (Card-El $q.click).Current.BoundingRectangle
        Click-At ([int]($b.X + $b.Width / 2)) ([int]($b.Y + $b.Height / 2))
        Wait-Until "the card to go" { -not (Card-Shown) } 3 | Out-Null
        $answers = (Count-In (Shell-Log) $said) - $before
        Show-Listening "listening"
        Start-Sleep -Milliseconds 5500
        $stays = -not (Card-Shown)
      } finally { $seen = Stop-Watch }
      $ok = $noneBefore -and $says -and $style -and $inside -and $gap -eq 8 -and $answers -eq 1 -and $stays -and $seen.Count -eq 0
      Check "L" $id $what (Verdict $ok) ("no card before: {0}; {1}x{2} at {3},{4}, {5} px above the mark, on the screen: {6}; it says: {7}; never-activated tool window on top: {8} (extended style 0x{9:x8}); '{10}' clicked, answers in the log: {11}; the card is gone and stays gone: {12}; other windows seen in front, sampled every 50 ms: {13} (picture: {14}.png)" -f $noneBefore, $c.w, $c.h, $c.x, $c.y, $gap, $inside, (($names | Where-Object { $_ }) -join ' / '), $style, $ex, $q.click, $answers, $stays, $seen.Count, $id)
    }
  }
  Try-Check "L" "question-elsewhere" "A question answered elsewhere takes its card away, and the next one comes up by itself" {
    [void](Target-Front)
    Watch-Foreground $form
    try {
      Show-Listening "ask-call"
      Wait-Until "the first card" { Card-Shown } 15 | Out-Null
      Show-Listening "listening"
      Wait-Until "the card to go" { -not (Card-Shown) } 10 | Out-Null
      Show-Listening "ask-call"
      Wait-Until "the second card" { Card-Shown } 10 | Out-Null
      # The next question straight after this one, on the same card.
      Show-Listening "ask-guest"
      Wait-Until "the next question" { (Card-Names) -contains "Everyone said yes" } 10 | Out-Null
      $old = (Card-Names) -contains "Pause for this call"
      Show-Listening "listening"
      Wait-Until "the card to go again" { -not (Card-Shown) } 10 | Out-Null
    } finally { $seen = Stop-Watch }
    Check "L" "question-elsewhere" "A question answered elsewhere takes its card away, and the next one comes up by itself" (Verdict (-not $old -and $seen.Count -eq 0)) "gone when nothing was asked any more, up again for the next one, and the guest check took the call question's place (its answers gone: $(-not $old)); other windows seen in front: $($seen.Count)"
  }
  Try-Check "L" "question-touched" "The card of 'Are you still here?' stays a moment after a touch, takes the click that was on its way, and then goes by itself" {
    [void](Target-Front)
    $s = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
    $said = "was answered on its card: Pause now"
    Watch-Foreground $form
    try {
      # Asks, is touched with the pointer far from the card, and is still there.
      $ask = {
        [K]::MouseTo(($s.X + 5), ($s.Y + 5))
        Show-Listening "ask-still-here"
        Wait-Until "the card" { Card-Shown } 15 | Out-Null
        Start-Sleep -Milliseconds 1200
        Show-Listening "touched"
      }
      & $ask
      Start-Sleep -Seconds 1
      $stays = Card-Shown
      Shot-Card "question-touched"
      $before = Count-In (Shell-Log) $said
      $b = (Card-El "Pause now").Current.BoundingRectangle
      Click-At ([int]($b.X + $b.Width / 2)) ([int]($b.Y + $b.Height / 2))
      Wait-Until "the card to go after the click" { -not (Card-Shown) } 3 | Out-Null
      $answers = (Count-In (Shell-Log) $said) - $before
      Show-Listening "paused"
      # The pointer rests on it: it waits as long.
      & $ask
      $c = Card-Rect
      [K]::MouseTo(($c.x + 12), ($c.y + 12))
      Start-Sleep -Seconds 9
      $rests = Card-Shown
      [K]::MouseTo(($s.X + 5), ($s.Y + 5))
      Wait-Until "the card to go once the pointer left it" { -not (Card-Shown) } 5 | Out-Null
      # Nobody comes.
      & $ask
      Wait-Until "the card to go by itself" { -not (Card-Shown) } 9 | Out-Null
      # A pause meanwhile takes it away at once.
      & $ask
      $there = Card-Shown
      Show-Listening "paused"
      Wait-Until "the card to go with a pause" { -not (Card-Shown) } 3 | Out-Null
      Show-Listening "listening"
    } finally { $seen = Stop-Watch }
    Check "L" "question-touched" "The card of 'Are you still here?' stays a moment after a touch, takes the click that was on its way, and then goes by itself" (Verdict ($stays -and $answers -eq 1 -and $rests -and $there -and $seen.Count -eq 0)) "there two seconds after the touch: $stays; 'Pause now' clicked then, answers in the log: $answers; still there after nine seconds with the pointer on it: $rests, and gone once it left; gone by itself with nobody near; there again: $there, and gone with a pause; other windows seen in front: $($seen.Count) (picture: question-touched.png)"
  }
  Try-Check "L" "question-full-screen" "No question comes up over a full-screen app, and one that still waits is there afterwards" {
    [void](Target-Front)
    Show-Listening "ask-call"
    Wait-Until "the card" { Card-Shown } 15 | Out-Null
    $game = Start-FullScreenApp
    try {
      Wait-Until "the card to go" { -not (Card-Shown) } 10 | Out-Null
      Watch-Foreground ([W]::GetForegroundWindow())
      Show-Listening "ask-guest"
      Start-Sleep -Seconds 2
      $stays = -not (Card-Shown)
      $seen = Stop-Watch
      Shot-Screen "question-full-screen-app"
    } finally { [void](Stop-Watch); End-FullScreenApp $game }
    [void](Target-Front)
    Wait-Until "the card to come up" { Card-Shown } 10 | Out-Null
    Start-Sleep -Milliseconds 500
    $right = (Card-Names) -contains "Everyone said yes"
    Shot-Screen "question-after-full-screen"
    $fgNow = [W]::GetForegroundWindow()
    Show-Listening "listening"
    Wait-Until "the card to go at the end" { -not (Card-Shown) } 10 | Out-Null
    Check "L" "question-full-screen" "No question comes up over a full-screen app, and one that still waits is there afterwards" (Verdict ($stays -and $right -and $seen.Count -eq 0 -and $fgNow -eq $form)) "hidden with the app in front, also for a new question: $stays; windows seen in front of the app: $($seen.Count); afterwards the new question is there: $right; foreground the stand-in app: $($fgNow -eq $form) (pictures: screen-question-full-screen-app.png, screen-question-after-full-screen.png)"
  }
  Try-Check "L" "states" "Each state has its own mark on the screen and on the tray icon, and its words in the tooltip" {
    $ok = $true; $evidence = @()
    $states = [ordered]@{ Paused = "Paused: Discord is using the microphone"; Away = "Away: PC locked since 9:00 AM"; Answer = "Needs your answer: Discord is using the microphone"; Problem = "Not listening: no microphone works"; Listening = "Listening since 9:00 AM" }
    foreach ($word in $states.Keys) {
      $drawn = "with the mark $word"
      $had = Count-In (Shell-Log) $drawn
      Show-Listening $word.ToLowerInvariant()
      Wait-Until "the tray icon $drawn" { (Count-In (Shell-Log) $drawn) -gt $had } 10 | Out-Null
      Start-Sleep -Milliseconds 600
      $name = $word.ToLowerInvariant()
      Shot-Mark "listening-mark-$name"
      $named = (Mark-Names) -contains $states[$word]
      $b = Tray-Button
      $tip = $b -and $b.name.Contains($states[$word])
      if ($b) {
        $bmp = [Px]::Grab($b.x, $b.y, $b.w, $b.h)
        $bmp.Save((Join-Path $out "tray-icon-$name.png"), [Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
      }
      Close-Overflow
      if (-not ($named -and $tip)) { $ok = $false }
      $evidence += "${name}: the mark says it: $named, the tooltip: '$($b.name -replace "`r?`n", ' / ')'"
    }
    Check "L" "states" "Each state has its own mark on the screen and on the tray icon, and its words in the tooltip" (Verdict $ok) "$($evidence -join '; ') (pictures: listening-mark-*.png, tray-icon-*.png)"
  }
  Try-Check "L" "menu" "The tray menu starts with the state and listening's own lines, and dictation's eight items stay as they are" {
    Show-Listening "paused"
    Wait-Until "the paused mark" { (Mark-Names) -contains "Paused: Discord is using the microphone" } 10 | Out-Null
    $menu = Open-TrayMenu
    Start-Sleep -Milliseconds 400
    $items = Menu-Items $menu
    $names = @($items | ForEach-Object { $_.name })
    $want = @("Paused: Discord is using the microphone", "Resume Listening", "Listening Options", "Delete the last 10 minutes...", "Open Timeline") + $TRAY_ITEMS
    # The menu with its submenu open, as a hand resting on the line opens it.
    $more = $items | Where-Object { $_.name -eq "Listening Options" } | Select-Object -First 1
    if ($more) { [K]::MouseTo($more.x + 20, $more.y + [int]($more.h / 2)); Start-Sleep -Milliseconds 1200 }
    Shot-Screen "tray-menu-listening"
    # Esc closes the submenu first.
    Close-Menu; Close-Menu; Close-Overflow
    Check "L" "menu" "The tray menu starts with the state and listening's own lines, and dictation's eight items stay as they are" (Verdict (($names -join "|") -eq ($want -join "|"))) "the menu says: $($names -join ', ') (picture: screen-tray-menu-listening.png)"
  }

  # ---- C: a call that is recorded ---------------------------------------------------
  # Nothing is: no engine runs, and the made-up states say what it would have.
  $RECORD = "Yes, record this call"
  $callCards = @(
    [ordered]@{ word = "call-records"; app = "Discord"; others = @("Yes, keep listening", "Pause for this call") },
    [ordered]@{ word = "call-browser"; app = "Chrome"; others = @("Yes, keep listening", "Pause for this call") },
    [ordered]@{ word = "call-alone"; app = "Discord"; others = @("Not this call") })
  foreach ($q in $callCards) {
    $what = "The card about a call that can be recorded ($($q.word)) has its answers, and a click on Record is taken once"
    Try-Check "C" $q.word $what {
      Show-Listening "none"
      [void](Target-Front)
      Watch-Foreground $form
      try {
        Show-Listening "ask-$($q.word)"
        Wait-Until "the card" { Card-Shown } 15 | Out-Null
        Start-Sleep -Milliseconds 1200
        $c = Card-Rect; $m = Mark-Rect
        $names = Card-Names
        Shot-Card $q.word
        $fits = Card-Fits
        $title = "Call in $($q.app). Has everyone agreed to be recorded?"
        $missing = @(@($title, $RECORD) + $q.others | Where-Object { $names -notcontains $_ })
        $s = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
        $inside = $c.x -ge $s.X -and $c.y -ge $s.Y -and ($c.x + $c.w) -le ($s.X + $s.Width) -and ($c.y + $c.h) -le ($s.Y + $s.Height)
        $said = "was answered on its card: $RECORD"
        $before = Count-In (Shell-Log) $said
        $b = (Card-El $RECORD).Current.BoundingRectangle
        $script:recordAt = @([int]($b.X + $b.Width / 2), [int]($b.Y + $b.Height / 2))
        Click-At $script:recordAt[0] $script:recordAt[1]
        Wait-Until "the card to go" { -not (Card-Shown) } 3 | Out-Null
        $answers = (Count-In (Shell-Log) $said) - $before
      } finally { $seen = Stop-Watch }
      Check "C" $q.word $what (Verdict ($missing.Count -eq 0 -and $inside -and $fits -and $answers -eq 1 -and $seen.Count -eq 0)) "$($c.w)x$($c.h) at $($c.x),$($c.y), the mark at $($m.x),$($m.y), on the screen: $inside, it ends $($script:cardFit); it says: $(($names | Where-Object { $_ }) -join ' / '); missing: $($missing -join ', '); answers in the log: $answers; other windows seen in front: $($seen.Count) (picture: $($q.word).png)"
    }
  }
  Try-Check "C" "clicking-hand" "A hand that clicks where Record comes up answers nothing" {
    Show-Listening "none"
    Show-Listening "ask-call-records"
    Wait-Until "the card" { Card-Shown } 15 | Out-Null
    Start-Sleep -Milliseconds 1200
    $b = (Card-El $RECORD).Current.BoundingRectangle
    $x = [int]($b.X + $b.Width / 2); $y = [int]($b.Y + $b.Height / 2)
    Show-Listening "none"
    Wait-Until "the card to go" { -not (Card-Shown) } 10 | Out-Null
    $soon = Count-In (Shell-Log) "came too soon and does nothing"
    $answered = Count-In (Shell-Log) "was answered on its card"
    # It clicks on and on while the card comes up, as in a game.
    [K]::MouseTo($x, $y)
    $psi = New-Object Diagnostics.ProcessStartInfo $exePath
    $psi.UseShellExecute = $false
    $psi.Arguments = Quote @("--no-dialog", "--data-dir", $dataDir, "--show-listening=ask-call-records")
    $p = [Diagnostics.Process]::Start($psi)
    $end = (Get-Date).AddSeconds(20); $shownAt = $null; $clicks = 0
    while ((Get-Date) -lt $end) {
      [K]::MouseButton($true); Start-Sleep -Milliseconds 30; [K]::MouseButton($false); Start-Sleep -Milliseconds 90; $clicks++
      if (-not $shownAt -and (Card-Shown)) { $shownAt = Get-Date }
      if ($shownAt -and ((Get-Date) - $shownAt).TotalSeconds -gt 2) { break }
    }
    [void]$p.WaitForExit(10000)
    $there = Card-Shown
    $soon = (Count-In (Shell-Log) "came too soon and does nothing") - $soon
    $answered = (Count-In (Shell-Log) "was answered on its card") - $answered
    Check "C" "clicking-hand" "A hand that clicks where Record comes up answers nothing" (Verdict ($there -and $soon -ge 3 -and $answered -eq 0)) "$clicks clicks at $x,$y from before the card came until two seconds after; clicks on the card that did nothing: $soon; answers: $answered; the card is still there: $there"
  }
  Try-Check "C" "not-answered" "An answer that fails brings the card back, which says that nothing is recorded" {
    [void](Target-Front)
    Show-Listening "none"
    Show-Listening "ask-call-records"
    Wait-Until "the card" { Card-Shown } 15 | Out-Null
    Start-Sleep -Milliseconds 1200
    $b = (Card-El $RECORD).Current.BoundingRectangle
    Click-At ([int]($b.X + $b.Width / 2)) ([int]($b.Y + $b.Height / 2))
    Wait-Until "the card to go" { -not (Card-Shown) } 3 | Out-Null
    Show-Listening "not-answered"
    Wait-Until "the card to come back" { Card-Shown } 10 | Out-Null
    Start-Sleep -Milliseconds 1200
    $names = Card-Names
    Shot-Card "call-not-answered"
    $fits = Card-Fits
    $says = @($names | Where-Object { $_ -like "That didn't work, so nothing is recorded. Try again. Call in Discord.*" }).Count -gt 0
    $again = $names -contains $RECORD
    Check "C" "not-answered" "An answer that fails brings the card back, which says that nothing is recorded" (Verdict ($says -and $again -and $fits)) "it ends $($script:cardFit) and says: $(($names | Where-Object { $_ }) -join ' / ') (picture: call-not-answered.png)"
  }
  # Each state beside the red mark: what its card says, and the button that
  # puts it away. No title: no card.
  $recordings = @(
    [ordered]@{ word = "recording-starts"; title = ""; button = "" },
    [ordered]@{ word = "recording"; title = ""; button = "" },
    [ordered]@{ word = "recording-browser"; title = ""; button = "" },
    [ordered]@{ word = "recording-alone"; title = ""; button = "" },
    [ordered]@{ word = "recording-silent"; title = "No sound from Discord"; button = "OK" },
    [ordered]@{ word = "recording-still-on"; title = "Still on the call?"; button = "Still on the call" },
    [ordered]@{ word = "recording-my-side"; title = "Your side is not being recorded"; button = "OK" },
    [ordered]@{ word = "recording-my-side-broken"; title = "Your side is not being recorded"; button = "OK" },
    [ordered]@{ word = "recording-their-side"; title = "Their side is not being recorded"; button = "OK" },
    [ordered]@{ word = "recording-their-side-broken"; title = "Their side is not being recorded"; button = "OK" },
    [ordered]@{ word = "recording-everything"; title = "Everything your PC plays is being recorded"; button = "OK" },
    [ordered]@{ word = "recording-not-saved"; title = "The text can't be saved right now"; button = "OK" },
    [ordered]@{ word = "recording-waits"; title = "The recording waits"; button = "OK" },
    [ordered]@{ word = "recording-second"; title = "Call in Zoom. Has everyone agreed to be recorded?"; button = "Yes, keep recording" })
  foreach ($q in $recordings) {
    $what = "The red mark for $($q.word)$(if ($q.title) { ", and its card '$($q.title)'" })"
    Try-Check "C" $q.word $what {
      Show-Listening "none"
      Wait-Until "no card" { -not (Card-Shown) } 10 | Out-Null
      [void](Target-Front)
      Watch-Foreground $form
      try {
        Show-Listening $q.word
        $app = if ($q.word -eq "recording-browser") { "Chrome" } else { "Discord" }
        $waits = $q.word -in @("recording-waits", "recording-second")
        $state = if ($waits) { "The recording of $app waits*" } else { "Recording $app since *" }
        Wait-Until "the red mark" { (Mark-Shown) -and @(Mark-Names | Where-Object { $_ -like $state }).Count } 15 | Out-Null
        # A warning that may pass in a moment waits two seconds for that.
        if ($q.title) { Wait-Until "its card" { Card-Shown } 15 | Out-Null; Start-Sleep -Milliseconds 1200 } else { Start-Sleep -Seconds 3 }
        $m = Mark-Rect
        $marks = Mark-Names
        $stop = $marks -contains "Stop recording the call"
        $right = -not $q.title -and -not (Card-Shown); $names = @(); $away = $true; $records = $false
        $script:cardFit = "nowhere: no card"
        if ($q.title) {
          $names = Card-Names
          Shot-Card $q.word
          $right = @($names | Where-Object { $_ -and $_.StartsWith($q.title) }).Count -gt 0 -and (Card-Fits)
          # While a call is recorded no other app's call can be.
          $records = $names -contains $RECORD
          $b = (Card-El $q.button).Current.BoundingRectangle
          Click-At ([int]($b.X + $b.Width / 2)) ([int]($b.Y + $b.Height / 2))
          $away = try { [bool](Wait-Until "the card to go" { -not (Card-Shown) } 3) } catch { $false }
        } else { Shot-Mark $q.word }
      } finally { $seen = Stop-Watch }
      $ok = $m.h -eq 32 -and $m.w -gt 120 -and $stop -and $right -and $away -and -not $records -and $seen.Count -eq 0
      Check "C" $q.word $what (Verdict $ok) "the mark is $($m.w)x$($m.h) at $($m.x),$($m.y) and says: $(($marks | Where-Object { $_ }) -join ' / '); the card as it should be: $right, it ends $($script:cardFit) and says: $(($names | Where-Object { $_ }) -join ' / '); '$($q.button)' puts it away: $away; it offers to record: $records; other windows seen in front: $($seen.Count) (picture: $($q.word).png)"
    }
  }
  Try-Check "C" "recording-full-screen" "The red mark stays over a full-screen app, and no card comes up there" {
    Show-Listening "none"
    Show-Listening "recording"
    Wait-Until "the red mark" { Mark-Shown } 15 | Out-Null
    $game = Start-FullScreenApp
    try {
      Show-Listening "recording-silent"
      Start-Sleep -Seconds 3
      $stays = Mark-Shown
      $card = Card-Shown
      Shot-Screen "recording-full-screen-app"
    } finally { End-FullScreenApp $game }
    [void](Target-Front)
    Wait-Until "the card to come up" { Card-Shown } 10 | Out-Null
    Check "C" "recording-full-screen" "The red mark stays over a full-screen app, and no card comes up there" (Verdict ($stays -and -not $card)) "the mark with the app in front: $stays; a card there: $card; the card came up afterwards (picture: screen-recording-full-screen-app.png)"
  }
  Try-Check "C" "recording-tray" "The tray says what is recorded, and its first item stops it" {
    Show-Listening "none"
    $drawn = "with the mark Recording"
    $had = Count-In (Shell-Log) $drawn
    Show-Listening "recording"
    Wait-Until "the tray icon $drawn" { (Count-In (Shell-Log) $drawn) -gt $had } 10 | Out-Null
    Start-Sleep -Milliseconds 600
    $b = Tray-Button
    $tip = $b -and $b.name.Contains("Recording Discord since ")
    if ($b) {
      $bmp = [Px]::Grab($b.x, $b.y, $b.w, $b.h)
      $bmp.Save((Join-Path $out "tray-icon-recording.png"), [Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    }
    Close-Overflow
    $menu = Open-TrayMenu
    Start-Sleep -Milliseconds 400
    $items = Menu-Items $menu
    $names = @($items | ForEach-Object { $_.name })
    $more = $items | Where-Object { $_.name -eq "Listening Options" } | Select-Object -First 1
    if ($more) { [K]::MouseTo($more.x + 20, $more.y + [int]($more.h / 2)); Start-Sleep -Milliseconds 1200 }
    Shot-Screen "tray-menu-recording"
    Close-Menu; Close-Menu; Close-Overflow
    $want = @("Stop Recording the Call", "Listening Options", "Delete the last 10 minutes...", "Open Timeline") + $TRAY_ITEMS
    $right = $names.Count -gt 0 -and $names[0] -like "Recording Discord since *" -and ((@($names | Select-Object -Skip 1) -join "|") -eq ($want -join "|"))
    Check "C" "recording-tray" "The tray says what is recorded, and its first item stops it" (Verdict ($tip -and $right)) "the tooltip: '$($b.name -replace "`r?`n", ' / ')'; the menu says: $($names -join ', ') (pictures: tray-icon-recording.png, screen-tray-menu-recording.png)"
  }
  Try-Check "C" "recording-tray-alone" "Without all-day listening the tray has no listening options" {
    Show-Listening "recording-alone"
    Start-Sleep -Milliseconds 600
    $menu = Open-TrayMenu
    Start-Sleep -Milliseconds 400
    $names = @(Menu-Items $menu | ForEach-Object { $_.name })
    Shot-Screen "tray-menu-recording-alone"
    Close-Menu; Close-Overflow
    $right = $names -contains "Stop Recording the Call" -and $names -notcontains "Listening Options"
    Check "C" "recording-tray-alone" "Without all-day listening the tray has no listening options" (Verdict $right) "the menu says: $($names -join ', ') (picture: screen-tray-menu-recording-alone.png)"
  }
  Try-Check "C" "not-stopped" "Stop is one click on the red mark, and one that fails says that the microphone may still be open" {
    Show-Listening "none"
    [void](Target-Front)
    Watch-Foreground $form
    try {
      Show-Listening "recording"
      Wait-Until "the red mark" { (Mark-Names) -contains "Stop recording the call" } 15 | Out-Null
      Start-Sleep -Milliseconds 600
      $said = "Stop was clicked on the red mark"
      $before = Count-In (Shell-Log) $said
      $stop = $null
      foreach ($e in (All-Els (Mark))) { try { if ($e.Current.Name -eq "Stop recording the call") { $stop = $e } } catch {} }
      $b = $stop.Current.BoundingRectangle
      Click-At ([int]($b.X + $b.Width / 2)) ([int]($b.Y + $b.Height / 2))
      Wait-Until "the click in the log" { (Count-In (Shell-Log) $said) -gt $before } 10 | Out-Null
      $stopping = [bool](Wait-Until "that it is stopping" { (Mark-Names) -contains "Stopping the recording" } 5)
      Shot-Mark "recording-stopping"
      Show-Listening "not-stopped"
      Wait-Until "the card" { Card-Shown } 10 | Out-Null
      Start-Sleep -Milliseconds 1200
      $names = Card-Names
      Shot-Card "recording-not-stopped"
      $right = @($names | Where-Object { $_ -like "The microphone may still be open*" }).Count -gt 0
      $again = (Mark-Names) -contains "Stop recording the call"
      $b = (Card-El "OK").Current.BoundingRectangle
      Click-At ([int]($b.X + $b.Width / 2)) ([int]($b.Y + $b.Height / 2))
      Wait-Until "the card to go" { -not (Card-Shown) } 3 | Out-Null
    } finally { $seen = Stop-Watch }
    Check "C" "not-stopped" "Stop is one click on the red mark, and one that fails says that the microphone may still be open" (Verdict ($stopping -and $right -and $again -and $seen.Count -eq 0)) "after the click it is stopping: $stopping; the card says: $(($names | Where-Object { $_ }) -join ' / '); Stop can be clicked again: $again; other windows seen in front: $($seen.Count) (pictures: recording-stopping.png, recording-not-stopped.png)"
  }

  Try-Check "L" "gone" "Without listening set up the mark, the tray icon's mark and the menu's lines are gone" {
    Show-Listening "none"
    Wait-Until "the mark to go" { -not (Mark-Shown) } 10 | Out-Null
    $menu = Open-TrayMenu
    Start-Sleep -Milliseconds 400
    $names = @(Menu-Items $menu | ForEach-Object { $_.name })
    Close-Menu; Close-Overflow
    $b = Tray-Button; Close-Overflow
    $plain = $b -and -not $b.name.Contains("Paused") -and -not $b.name.Contains("Recording")
    $drawn = [regex]::Matches((Shell-Log), "Drew the tray icon for [^\r\n]*")
    $last = $drawn[$drawn.Count - 1].Value
    Check "L" "gone" "Without listening set up the mark, the tray icon's mark and the menu's lines are gone" (Verdict ((($names -join "|") -eq ($TRAY_ITEMS -join "|")) -and $plain -and -not $last.Contains("with the mark"))) "the mark is hidden; the menu says: $($names -join ', '); the tooltip: '$($b.name -replace "`r?`n", ' / ')'; the last icon drawn: '$last'"
  }

  # ---- T: the menu's dictation and window items ----------------------------------
  $before = Count-In (Shell-Log) $CLIP_FINISHED
  Try-Check "T" "start-stop" "Start Dictation and Stop Dictation from the tray menu" {
    Invoke-TrayItem "Start Dictation"
    $rec = Wait-Until "Recording" { $s = Status; if ($s -eq "Recording") { $s } } 30
    $shown = Wait-Until "the pill" { Pill-Shown } 30
    Wait-Until "the clip to finish" { (Count-In (Shell-Log) $CLIP_FINISHED) -gt $before } 90 | Out-Null
    Invoke-TrayItem "Stop Dictation"
    Wait-Until "Transcribed on the pill" { Pill-Says "Transcribed" } 120 | Out-Null
    Check "T" "start-stop" "Start Dictation and Stop Dictation from the tray menu" "pass" "status $rec after Start Dictation, the pill shown: $shown; Transcribed after Stop Dictation"
    Wait-Until "the pill to hide" { -not (Pill-Shown) } 30 | Out-Null
  }
  Try-Check "T" "open" "Open Scribe from the tray menu shows the window in front" {
    Invoke-TrayItem "Open Scribe"
    $w = Wait-Until "the window" { $h = [W]::Find([uint32]$script:proc.Id, "Scribe Dev"); if ($h -ne [IntPtr]::Zero -and [W]::IsWindowVisible($h)) { $h } } 15
    $front = ([W]::GetForegroundWindow() -eq $w)
    Check "T" "open" "Open Scribe from the tray menu shows the window in front" (Verdict $front) "window 0x$('{0:x}' -f $w.ToInt64()) visible; in front: $front"
  }
  # ---- A: Copy audio ---------------------------------------------------------------
  # The real engine and the real clipboard, with the dictations above in
  # History. Names go into the report only here, where the words are the
  # clip's; the shell's own log must hold none of them.
  $COPIED_AUDIO = "Copied the audio as a file. Paste it into a folder or a chat."
  Try-Check "A" "copied" "Copy audio puts the recording on the clipboard as a file, to be copied and not moved" {
    Invoke-TrayItem "Open History"
    $w = Wait-Until "the window" { $h = [W]::Find([uint32]$script:proc.Id, "Scribe Dev"); if ($h -ne [IntPtr]::Zero -and [W]::IsWindowVisible($h)) { $h } } 15
    $button = Wait-Until "a Copy audio button" { foreach ($e in (All-Els $w)) { try { if ($e.Current.Name -eq "Copy audio") { return $e } } catch {} } } 20
    Clipboard-Set "clipboard before Copy audio"
    $b = $button.Current.BoundingRectangle
    Click-At ([int]($b.X + $b.Width / 2)) ([int]($b.Y + $b.Height / 2))
    $files = Wait-Until "a file on the clipboard" { Clipboard-Files } 15
    $said = $false; try { $said = [bool](Wait-Until "the notice" { foreach ($e in (All-Els $w)) { try { if ($e.Current.Name -like "*$COPIED_AUDIO*") { return $true } } catch {} } } 5) } catch {}
    Shot-Screen "copy-audio"
    $path = $files.paths[0]; $name = [IO.Path]::GetFileName($path)
    $bytes = [IO.File]::ReadAllBytes($path)
    $hash = (Get-FileHash $path).Hash
    # The recording it is a copy of: a WAV of the same bytes in another place.
    $original = @(Get-ChildItem $dataDir -Recurse -File -Filter *.wav | Where-Object { $_.FullName -ne $path -and $_.FullName -notlike "*voice-files*" -and (Get-FileHash $_.FullName).Hash -eq $hash })
    $riff = [Text.Encoding]::ASCII.GetString($bytes, 0, 4); $rate = [BitConverter]::ToInt32($bytes, 24)
    $script:copied = [ordered]@{ path = $path; hash = $hash; effect = $files.effect; name = $name }
    $ok = $files.paths.Count -eq 1 -and $files.effect -eq "01 00 00 00" -and $name.EndsWith(".wav") -and (Words-In $name).Count -ge 2 -and $original.Count -ge 1 -and $riff -eq "RIFF" -and $rate -eq 16000 -and $said
    Check "A" "copied" "Copy audio puts the recording on the clipboard as a file, to be copied and not moved" (Verdict $ok) "files on the clipboard: $($files.paths.Count), '$name' ($($bytes.Length) bytes, $riff at $rate Hz); Preferred DropEffect: $($files.effect); recordings with the same bytes: $($original.Count); the window said it was copied: $said (picture: screen-copy-audio.png)"
  }
  Try-Check "A" "pasted" "Explorer pastes it into a folder as a copy" {
    if (-not $script:copied) { Check "A" "pasted" "Explorer pastes it into a folder as a copy" "not-run" "nothing was copied"; return }
    $folder = Join-Path $work "pasted"; New-Item -ItemType Directory -Force $folder | Out-Null
    (New-Object -ComObject Shell.Application).NameSpace($folder).Self.InvokeVerb("Paste")
    $there = Join-Path $folder $script:copied.name
    $same = Wait-Until "the pasted file" { try { (Test-Path -LiteralPath $there) -and (Get-FileHash -LiteralPath $there).Hash -eq $script:copied.hash } catch { $false } } 20
    $kept = Test-Path -LiteralPath $script:copied.path
    Check "A" "pasted" "Explorer pastes it into a folder as a copy" (Verdict ($same -and $kept)) "'$($script:copied.name)' in the folder with the same bytes: $same; Scribe's file still there: $kept"
  }
  Try-Check "A" "borrowed" "A dictation right after Copy audio pastes its words and puts the file back" {
    if (-not $script:copied) { Check "A" "borrowed" "A dictation right after Copy audio pastes its words and puts the file back" "not-run" "nothing was copied"; return }
    $front = Target-Front
    $textBefore = Target-Text
    $before = Count-In (Shell-Log) $CLIP_FINISHED
    Second-Launch @("toggle")
    Wait-Until "Recording" { (Status) -eq "Recording" } 30 | Out-Null
    Wait-Until "the clip to finish" { (Count-In (Shell-Log) $CLIP_FINISHED) -gt $before } 90 | Out-Null
    Second-Launch @("toggle")
    Wait-Until "the paste" { (Target-Text).Length -gt $textBefore.Length + 20 } 120 | Out-Null
    $files = Wait-Until "the file back on the clipboard" { Clipboard-Files } 15
    $same = $files.paths.Count -eq 1 -and $files.paths[0] -eq $script:copied.path
    $bytes = (Test-Path -LiteralPath $files.paths[0]) -and (Get-FileHash -LiteralPath $files.paths[0]).Hash -eq $script:copied.hash
    Wait-Until "the pill to hide" { -not (Pill-Shown) } 30 | Out-Null
    Check "A" "borrowed" "A dictation right after Copy audio pastes its words and puts the file back" (Verdict ($front -and $same -and $bytes -and $files.effect -eq $script:copied.effect)) "the words were pasted into the stand-in app; on the clipboard afterwards: the same file: $same, its bytes: $bytes, Preferred DropEffect: $($files.effect)"
  }
  Try-Check "A" "quiet" "The logs name neither the file nor its folder" {
    if (-not $script:copied) { Check "A" "quiet" "The logs name neither the file nor its folder" "not-run" "nothing was copied"; return }
    $logs = @(Get-ChildItem (Join-Path $dataDir "logs") -Recurse -File -Filter *.log | ForEach-Object { [IO.File]::Open($_.FullName, "Open", "Read", "ReadWrite") } | ForEach-Object { $r = New-Object IO.StreamReader $_; $r.ReadToEnd(); $r.Close() }) -join "`n"
    $stem = [IO.Path]::GetFileNameWithoutExtension($script:copied.name)
    $named = $logs.Contains("$stem.wav"); $folder = $logs.Contains("voice-files")
    Check "A" "quiet" "The logs name neither the file nor its folder" (Verdict ($logs.Length -gt 0 -and -not $named -and -not $folder)) "$($logs.Length) characters of log; the file's name in them: $named; the voice folder: $folder"
  }

  Try-Check "T" "launch" "Ticking Launch at startup is refused before the switch, and the tick goes back" {
    Invoke-TrayItem "Launch at startup"
    Wait-Until "the refusal in the log" { (Shell-Log).Contains("Could not change launch at startup") } 15 | Out-Null
    Start-Sleep -Milliseconds 500
    $menu = Open-TrayMenu; Start-Sleep -Milliseconds 300
    $launch = Menu-Items $menu | Where-Object { $_.name -eq "Launch at startup" } | Select-Object -First 1
    Close-Menu
    Check "T" "launch" "Ticking Launch at startup is refused before the switch, and the tick goes back" (Verdict ($launch -and -not $launch.checked)) "the log says the change was refused; ticked afterwards: $($launch.checked)"
  }

  Try-Check "T" "quit" "Quit from the tray menu ends the shell cleanly and takes the icon away" {
    $tray = Tray-Window
    $at = Tray-Button
    Invoke-TrayItem "Quit"
    if (-not $script:proc.WaitForExit(30000)) { throw "the shell did not exit within 30 s" }
    $code = $script:proc.ExitCode
    $text = Shell-Log
    $gone = [W]::TrayRect($tray, [uint32]$script:trayId) -eq ""
    if ($at) {
      Start-Sleep -Milliseconds 500
      $bmp = [Px]::Grab([math]::Max(0, $at.x - 120), [math]::Max(0, $at.y - 8), 240 + $at.w, $at.h + 16)
      $bmp.Save((Join-Path $out "tray-after-quit.png"), [Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    }
    # Looked for as before, the hidden icons opened again with a click.
    Start-Sleep -Seconds 1
    Close-Overflow
    $still = Tray-Button
    Close-Overflow
    $buttonGone = -not $still
    $ok = ($code -eq 0) -and $text.Contains("The tray icon is removed") -and $text.Contains("The native shell exited (0)") -and $gone -and $buttonGone -and -not $text.Contains("PANIC")
    Check "T" "quit" "Quit from the tray menu ends the shell cleanly and takes the icon away" (Verdict $ok) "exit code $code; Windows still knows icon number $($script:trayId): $(-not $gone); the taskbar still draws it: $(-not $buttonGone); the log says the icon was removed and the shell exited (0): $($text.Contains('The tray icon is removed') -and $text.Contains('The native shell exited (0)')) (pictures: tray-icon.png before, tray-after-quit.png after)"
  }
  if ($script:proc -and -not $script:proc.HasExited) {
    Note "the shell was still running after the Quit check; it was ended so the next start is a fresh one"
    $script:proc.Kill(); [void]$script:proc.WaitForExit(10000)
  }
  Copy-Logs "first-run"

  # ---- the saved spot is used on the next start ----------------------------------
  Try-Check "P" "saved" "The next start puts the pill where it was dragged" {
    if (-not $script:draggedTo) { Check "P" "saved" "The next start puts the pill where it was dragged" "not-run" "the drag check did not finish"; return }
    $logBefore = (Shell-Log).Length
    Start-Shell @("--minimized")
    [void](Target-Front)
    Second-Launch @("toggle")
    Wait-Until "the pill" { Pill-Shown } 30 | Out-Null
    $r = Pill-Rect
    $said = (Shell-Log).Substring($logBefore)
    Second-Launch @("toggle")
    Wait-Until "the dictation to end" { $s = Status; $s -eq "Idle" -or $s -eq "Ready" } 120 | Out-Null
    # Made off every screen, or it flashes where Windows puts a new window.
    $made = [regex]::Match($said, "The pill's window \S+ was made at (\S+)").Groups[1].Value
    $ok = ($r.x -eq $script:draggedTo.x) -and $said.Contains("its saved position") -and ($made -eq "-32000,-32000")
    Check "P" "saved" "The next start puts the pill where it was dragged" (Verdict $ok) "dragged to $($script:draggedTo.x),$($script:draggedTo.y); made unseen at $made; shown at $($r.x),$($r.y) (the text layout's height differs, so the top edge may too); the log says it used the saved position: $($said.Contains('its saved position'))"
  }
  Try-Check "L" "saved" "The next start puts the mark where it was dragged" {
    if (-not $script:markAt) { Check "L" "saved" "The next start puts the mark where it was dragged" "not-run" "the drag check did not finish"; return }
    if ($script:proc.HasExited) { Start-Shell @("--minimized") }
    $logBefore = (Shell-Log).Length
    Show-Listening "paused"
    # "Is placed" is the last word of the making of the window.
    Wait-Until "the mark" { (Shell-Log).Substring($logBefore).Contains("The listening mark is placed at") -and (Mark-Shown) } 15 | Out-Null
    $r = Mark-Rect
    # Made off every screen, or it flashes where Windows puts a new window.
    $made = [regex]::Match((Shell-Log).Substring($logBefore), "The listening mark's window \S+ was made at (\S+)").Groups[1].Value
    Check "L" "saved" "The next start puts the mark where it was dragged" (Verdict ($r.x -eq $script:markAt.x -and $r.y -eq $script:markAt.y -and $r.w -eq 32 -and $made -eq "-32000,-32000")) "dragged to $($script:markAt.x),$($script:markAt.y); made unseen at $made; shown at $($r.x),$($r.y) ($($r.w)x$($r.h))"
  }
  if (-not $script:proc.HasExited) {
    try { Invoke-TrayItem "Quit"; [void]$script:proc.WaitForExit(30000) } catch { Note "the second run was not quit from its menu: $($_.Exception.Message)" }
  }
  Copy-Logs "second-run"
}
catch {
  Note "the run stopped: $($_.Exception.Message) at $($_.InvocationInfo.PositionMessage)"
  Check "-" "run" "The run reached its end" "fail" $_.Exception.Message
}
finally {
  try { Stop-Watch | Out-Null } catch {}
  if ($script:proc -and -not $script:proc.HasExited) { $script:proc.Kill() }
  if ($script:targetProc -and -not $script:targetProc.HasExited) { $script:targetProc.Kill() }
  Copy-Logs "final"
  Save-Report
}

$failed = @($report.checks | Where-Object { $_.result -ne "pass" })
Log "$($report.checks.Count) checks, $($failed.Count) not passed"
if ($failed.Count) { exit 1 }
