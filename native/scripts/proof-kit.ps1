# What the Windows proofs of the native main window share (frame.ps1 for the
# frame, history.ps1 for the History page, and one script per page after
# it): the Windows calls, the report, real keys and mouse (SendInput), the
# shell started in a data folder of its own with `--frame-proof`, UI
# Automation, pictures of the screen and their comparison, and memory.
#
# Dot-source it after setting these script variables, which its functions
# read: $exePath (the shell), $out (where the report and pictures go), $work
# (the runner's scratch folder), $started and $LimitSeconds (the run's time
# limit), $WINDOW_TITLE, $PAGES (the sidebar's pages), $report (an ordered
# dictionary with `checks` and `notes` lists) and $LOG_NAME (the log file in
# $out); with -Look, Today-Pictures also reads the script's $Today.
#
# For a throwaway CI runner only, as the scripts that use it.

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -ReferencedAssemblies System.Drawing @"
using System; using System.Drawing; using System.Drawing.Imaging; using System.Runtime.InteropServices; using System.Text;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  // The scheme's name as a raw pointer: as a string field the marshaler
  // frees what SPI_GETHIGHCONTRAST hands back, which Windows owns, and the
  // process died a moment later with no message (two runs of this proof).
  [StructLayout(LayoutKind.Sequential)] public struct HIGHCONTRAST { public uint cbSize; public uint dwFlags; public IntPtr lpszDefaultScheme; }
  public delegate bool EnumProc(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr p);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll")] public static extern uint GetDoubleClickTime();
  [DllImport("user32.dll", SetLastError=true)] public static extern bool SystemParametersInfo(uint action, uint param, ref HIGHCONTRAST hc, uint winIni);
  [DllImport("user32.dll", SetLastError=true)] public static extern bool SystemParametersInfo(uint action, uint param, ref RECT r, uint winIni);
  [DllImport("user32.dll", SetLastError=true)] static extern IntPtr SendMessageTimeout(IntPtr h, uint msg, IntPtr w, IntPtr l, uint flags, uint timeout, out IntPtr result);
  public static IntPtr Find(uint pid, string title) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid) { var s = new StringBuilder(256); GetWindowText(h, s, 256); if (s.ToString() == title) { found = h; return false; } } return true; }, IntPtr.Zero);
    return found;
  }
  public static IntPtr FindAny(uint pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid && IsWindowVisible(h)) { found = h; return false; } return true; }, IntPtr.Zero);
    return found;
  }
  // Every visible top-level window of the process (a pop-up, such as a
  // calendar, may be a window of its own).
  public static IntPtr[] Handles(uint pid) {
    var list = new System.Collections.Generic.List<IntPtr>();
    EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid && IsWindowVisible(h)) list.Add(h); return true; }, IntPtr.Zero);
    return list.ToArray();
  }
  public static string[] Windows(uint pid) {
    var list = new System.Collections.Generic.List<string>();
    EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid) { var s = new StringBuilder(256); GetWindowText(h, s, 256); list.Add(s.ToString() + "|" + (IsWindowVisible(h) ? "1" : "0")); } return true; }, IntPtr.Zero);
    return list.ToArray();
  }
  // High Contrast on (the "High Contrast Black" scheme) or off.
  public static bool HighContrast(bool on) {
    var hc = new HIGHCONTRAST(); hc.cbSize = (uint)Marshal.SizeOf(typeof(HIGHCONTRAST));
    hc.dwFlags = on ? 1u : 0u;
    IntPtr scheme = on ? Marshal.StringToHGlobalUni("High Contrast Black") : IntPtr.Zero;
    hc.lpszDefaultScheme = scheme;
    try { return SystemParametersInfo(0x0043, hc.cbSize, ref hc, 3); }
    finally { if (scheme != IntPtr.Zero) Marshal.FreeHGlobal(scheme); }
  }
  public static bool HighContrastOn() {
    var hc = new HIGHCONTRAST(); hc.cbSize = (uint)Marshal.SizeOf(typeof(HIGHCONTRAST));
    SystemParametersInfo(0x0042, hc.cbSize, ref hc, 0); return (hc.dwFlags & 1u) != 0;
  }
  public static RECT WorkArea() { var r = new RECT(); SystemParametersInfo(0x0030, 0, ref r, 0); return r; }
  // How long the window's thread takes to answer a message (WM_NULL), in
  // milliseconds, or -1 when it did not answer within `timeout` (a window
  // Windows would call "not responding").
  public static long Answers(IntPtr h, uint timeout) {
    var watch = System.Diagnostics.Stopwatch.StartNew(); IntPtr r;
    var ok = SendMessageTimeout(h, 0, IntPtr.Zero, IntPtr.Zero, 0x0002, timeout, out r);
    return ok == IntPtr.Zero ? -1 : watch.ElapsedMilliseconds;
  }
}
public static class K {
  [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] struct U { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public U u; }
  [DllImport("user32.dll", SetLastError=true)] static extern uint SendInput(uint n, INPUT[] inputs, int size);
  [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint mapType);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern short VkKeyScan(char ch);
  static void Send(INPUT i) { if (SendInput(1, new[] { i }, Marshal.SizeOf(typeof(INPUT))) != 1) throw new Exception("SendInput failed: " + Marshal.GetLastWin32Error()); }
  static bool Ext(ushort vk) { return (vk >= 0x21 && vk <= 0x28) || vk == 0x2D || vk == 0x2E; }
  public static void Key(ushort vk, bool up) {
    var i = new INPUT(); i.type = 1; i.u.ki.wVk = vk; i.u.ki.wScan = (ushort)MapVirtualKey(vk, 0);
    i.u.ki.dwFlags = (up ? 2u : 0u) | (Ext(vk) ? 1u : 0u); Send(i);
  }
  public static void MouseTo(int x, int y) {
    int vx = W.GetSystemMetrics(76), vy = W.GetSystemMetrics(77), vw = W.GetSystemMetrics(78), vh = W.GetSystemMetrics(79);
    var i = new INPUT(); i.type = 0;
    i.u.mi.dx = (int)Math.Round((x - vx) * 65535.0 / (vw - 1)); i.u.mi.dy = (int)Math.Round((y - vy) * 65535.0 / (vh - 1));
    i.u.mi.dwFlags = 0x0001 | 0x8000 | 0x4000; Send(i);
  }
  public static void MouseButton(bool down) { var i = new INPUT(); i.type = 0; i.u.mi.dwFlags = down ? 0x0002u : 0x0004u; Send(i); }
  // One notch of the wheel per 120: negative scrolls down, as a hand does.
  public static void Wheel(int delta) { var i = new INPUT(); i.type = 0; i.u.mi.mouseData = (uint)delta; i.u.mi.dwFlags = 0x0800; Send(i); }
}
public static class Px {
  static byte[] Bytes(Bitmap b, out int stride) {
    var d = b.LockBits(new Rectangle(0, 0, b.Width, b.Height), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
    stride = d.Stride; var a = new byte[d.Stride * b.Height]; Marshal.Copy(d.Scan0, a, 0, a.Length); b.UnlockBits(d); return a;
  }
  public static Bitmap Grab(int x, int y, int w, int h) {
    var b = new Bitmap(w, h, PixelFormat.Format32bppArgb);
    using (var g = Graphics.FromImage(b)) { g.CopyFromScreen(x, y, 0, 0, new Size(w, h)); }
    return b;
  }
  public static int CountNear(Bitmap b, int r, int g, int bl, int tol) {
    int stride; var a = Bytes(b, out stride); int n = 0;
    for (int y = 0; y < b.Height; y++) for (int x = 0; x < b.Width; x++) { int i = y * stride + x * 4;
      if (Math.Abs(a[i] - bl) <= tol && Math.Abs(a[i + 1] - g) <= tol && Math.Abs(a[i + 2] - r) <= tol) n++; }
    return n;
  }
  public static int Colors(Bitmap b) {
    int stride; var a = Bytes(b, out stride); var seen = new System.Collections.Generic.Dictionary<int, bool>();
    for (int y = 0; y < b.Height; y += 3) for (int x = 0; x < b.Width; x += 3) { int i = y * stride + x * 4; seen[a[i] | (a[i + 1] << 8) | (a[i + 2] << 16)] = true; if (seen.Count > 64) return seen.Count; }
    return seen.Count;
  }
  public static string Pixel(Bitmap b, int x, int y) { var c = b.GetPixel(x, y); return c.R + "," + c.G + "," + c.B; }
  // How many pixels of the box (x, y, w, h) differ by more than tol in some
  // channel between two pictures of the same size, and the largest
  // difference: "differing,total,maxDelta".
  public static string Diff(Bitmap p, Bitmap q, int x0, int y0, int w, int h, int tol) {
    int s1, s2; var a = Bytes(p, out s1); var c = Bytes(q, out s2); int n = 0, total = 0, max = 0;
    for (int y = y0; y < Math.Min(y0 + h, Math.Min(p.Height, q.Height)); y++) for (int x = x0; x < Math.Min(x0 + w, Math.Min(p.Width, q.Width)); x++) {
      int i = y * s1 + x * 4, j = y * s2 + x * 4; total++;
      int d = Math.Max(Math.Abs(a[i] - c[j]), Math.Max(Math.Abs(a[i + 1] - c[j + 1]), Math.Abs(a[i + 2] - c[j + 2])));
      if (d > max) max = d; if (d > tol) n++; }
    return n + "," + total + "," + max;
  }
  // Whether every pixel on the picture's four edges is the frame's own:
  // each against the pixel two in from it, which is the same part of the
  // frame (a title bar, a sidebar, a page). The corners Windows 11 rounds
  // off (`corner` pixels each way) are left out. Gives
  // "mismatches,checked,first mismatches".
  public static string Edges(Bitmap b, int tol, int corner) {
    int n = 0, total = 0; var first = new System.Text.StringBuilder();
    Func<int, int, int, int, bool> same = (x1, y1, x2, y2) => {
      var p = b.GetPixel(x1, y1); var q = b.GetPixel(x2, y2);
      return Math.Abs(p.R - q.R) <= tol && Math.Abs(p.G - q.G) <= tol && Math.Abs(p.B - q.B) <= tol; };
    Action<int, int, int, int, string> one = (x1, y1, x2, y2, edge) => {
      total++;
      if (!same(x1, y1, x2, y2)) { n++; if (n <= 6) { var p = b.GetPixel(x1, y1); var q = b.GetPixel(x2, y2); first.Append(edge + " " + x1 + "," + y1 + " #" + p.R.ToString("x2") + p.G.ToString("x2") + p.B.ToString("x2") + " beside #" + q.R.ToString("x2") + q.G.ToString("x2") + q.B.ToString("x2") + "; "); } } };
    for (int x = corner; x < b.Width - corner; x++) { one(x, 0, x, 2, "top"); one(x, b.Height - 1, x, b.Height - 3, "bottom"); }
    for (int y = corner; y < b.Height - corner; y++) { one(0, y, 2, y, "left"); one(b.Width - 1, y, b.Width - 3, y, "right"); }
    return n + "," + total + "," + first.ToString();
  }
  // The ink of one line of text in the box (x, y, w, h), from column x0
  // on: the pixels more than 40 from the box's background (its colour 3
  // px in from the right, the middle row) in some channel. Gives
  // "left,right,count,meanBrightness", or "" when there is none.
  public static string Ink(Bitmap b, int x, int y, int w, int h, int x0) {
    var bg = b.GetPixel(Math.Min(b.Width - 1, x + w - 3), Math.Min(b.Height - 1, y + h / 2));
    int l = int.MaxValue, r = -1, n = 0; double sum = 0;
    for (int cx = Math.Max(x0, x + 1); cx < Math.Min(b.Width, x + w - 2); cx++) for (int cy = y + 2; cy < Math.Min(b.Height, y + h - 2); cy++) {
      var p = b.GetPixel(cx, cy);
      int d = Math.Max(Math.Abs(p.R - bg.R), Math.Max(Math.Abs(p.G - bg.G), Math.Abs(p.B - bg.B)));
      if (d > 40) { n++; sum += (p.R + p.G + p.B) / 3.0; if (cx < l) l = cx; if (cx > r) r = cx; } }
    return n == 0 ? "" : l + "," + r + "," + n + "," + Math.Round(sum / n, 1);
  }
  // Today's picture, the native one and where they differ (red), side by side.
  public static void SideBySide(Bitmap p, Bitmap q, int tol, string file) {
    int w = Math.Max(p.Width, q.Width), h = Math.Max(p.Height, q.Height);
    using (var o = new Bitmap(w * 3 + 16, h, PixelFormat.Format32bppArgb)) {
      using (var g = Graphics.FromImage(o)) { g.Clear(Color.FromArgb(40, 40, 40)); g.DrawImage(p, 0, 0, p.Width, p.Height); g.DrawImage(q, w + 8, 0, q.Width, q.Height); }
      for (int y = 0; y < Math.Min(p.Height, q.Height); y++) for (int x = 0; x < Math.Min(p.Width, q.Width); x++) {
        var a = p.GetPixel(x, y); var c = q.GetPixel(x, y);
        int d = Math.Max(Math.Abs(a.R - c.R), Math.Max(Math.Abs(a.G - c.G), Math.Abs(a.B - c.B)));
        int gray = (a.R + a.G + a.B) / 6;
        o.SetPixel(2 * w + 16 + x, y, d > tol ? Color.FromArgb(255, 40, 40) : Color.FromArgb(gray, gray, gray));
      }
      o.Save(file, ImageFormat.Png);
    }
  }
}
"@

# ---- the report ----------------------------------------------------------
function Log($text) { $line = "{0:HH:mm:ss} {1}" -f (Get-Date), $text; Write-Host $line; Add-Content (Join-Path $out $LOG_NAME) $line -Encoding utf8 }
function Note($text) { [void]$report.notes.Add($text); Log "note: $text" }
# A look run that compares nothing at this scale, and says why (today's app
# is not pictured at it): the gate (look-gate.ps1) accepts its report with
# no check; any other report with no check fails (lesson 27).
function Not-Compared([string]$pkWhy) { $report["notCompared"] = $pkWhy; Note $pkWhy }
function Check($proof, $id, $title, $result, $evidence) {
  [void]$report.checks.Add([ordered]@{ proof = $proof; id = $id; title = $title; result = $result; evidence = "$evidence" })
  Log ("{0,-7} {1} {2}: {3}" -f $result.ToUpper(), $proof, $title, $evidence)
}
function Verdict([bool]$ok) { if ($ok) { "pass" } else { "fail" } }
function Try-Check($proof, $id, $title, [scriptblock]$body) {
  if (((Get-Date) - $started).TotalSeconds -gt $LimitSeconds) { Check $proof $id $title "not-run" "the run was over its time limit"; return }
  try { & $body } catch { Check $proof $id $title "fail" "the check stopped: $($_.Exception.Message)" }
}
function Save-Report {
  $report.finished = (Get-Date).ToString("s")
  [IO.File]::WriteAllText((Join-Path $out "report.json"), ($report | ConvertTo-Json -Depth 12), (New-Object Text.UTF8Encoding $false))
}
function Wait-Until($what, [scriptblock]$test, [int]$seconds = 20) {
  $end = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $end) { $v = & $test; if ($v) { return $v }; Start-Sleep -Milliseconds 150 }
  throw "timed out waiting for $what"
}

# ---- keys and mouse ----------------------------------------------------------
# PowerShell's variable names have no case and a function sees its callers'
# variables: no function may use a parameter or a local named like one of
# the script's own ($KEYS, $WINDOW_TITLE, $PAGES, $report, $out, $work).
$KEYS = @{ Tab = 0x09; Enter = 0x0D; Shift = 0x10; Ctrl = 0x11; Alt = 0x12; Escape = 0x1B; Space = 0x20
  Left = 0x25; Up = 0x26; Right = 0x27; Down = 0x28; Back = 0x08; K = 0x4B; F4 = 0x73
  Home = 0x24; End = 0x23; PageUp = 0x21; PageDown = 0x22; Delete = 0x2E; A = 0x41 }
function Key-Down($vk) { [K]::Key([uint16]$vk, $false); Start-Sleep -Milliseconds 25 }
function Key-Up($vk) { [K]::Key([uint16]$vk, $true); Start-Sleep -Milliseconds 25 }
function Press($name, [string[]]$mods = @(), [int]$times = 1) {
  for ($t = 0; $t -lt $times; $t++) {
    foreach ($m in $mods) { Key-Down $KEYS[$m] }
    Key-Down $KEYS[$name]; Key-Up $KEYS[$name]
    $rev = @($mods); [array]::Reverse($rev)
    foreach ($m in $rev) { Key-Up $KEYS[$m] }
    Start-Sleep -Milliseconds 120
  }
}
function Type-Keys([string]$text) {
  foreach ($ch in $text.ToCharArray()) {
    $scan = [K]::VkKeyScan($ch)
    if ($scan -eq -1) { throw "no key types '$ch' on this layout" }
    $code = $scan -band 0xFF; $shift = (($scan -shr 8) -band 1) -eq 1
    if ($shift) { Key-Down $KEYS.Shift }
    Key-Down $code; Key-Up $code
    if ($shift) { Key-Up $KEYS.Shift }
    Start-Sleep -Milliseconds 20
  }
  Start-Sleep -Milliseconds 250
}
function Click-At([int]$x, [int]$y, [int]$times = 1) {
  [K]::MouseTo($x, $y); Start-Sleep -Milliseconds 90
  for ($t = 0; $t -lt $times; $t++) { [K]::MouseButton($true); Start-Sleep -Milliseconds 30; [K]::MouseButton($false); Start-Sleep -Milliseconds 70 }
  Start-Sleep -Milliseconds 250
}
# A drag with the left button, in steps, as a hand moves.
function Drag-From([int]$x, [int]$y, [int]$dx, [int]$dy) {
  [K]::MouseTo($x, $y); Start-Sleep -Milliseconds 150
  [K]::MouseButton($true); Start-Sleep -Milliseconds 150
  for ($i = 1; $i -le 12; $i++) { [K]::MouseTo($x + [int]($dx * $i / 12), $y + [int]($dy * $i / 12)); Start-Sleep -Milliseconds 40 }
  Start-Sleep -Milliseconds 200
  [K]::MouseButton($false); Start-Sleep -Milliseconds 500
}
# The pointer parked where it hovers nothing: the empty left part of the
# runner's taskbar (1920 x 1080, the taskbar 48 px at the bottom with its
# buttons centered from x 738 and its tray from x 1693, as the Dictation
# proof's taskbar-tree.txt reads it), below every window's client area
# (a maximized one ends at y 1032), so it is outside every edge the proofs
# compare and raises no tooltip. The old spot, the screen's bottom-right
# corner, is "Show Desktop", whose tooltip covered a maximized window's
# corner in a frame-edges picture.
function Mouse-Away { [K]::MouseTo(360, 1056); Start-Sleep -Milliseconds 200 }

# ---- the shell ---------------------------------------------------------------
$script:proc = $null
$script:runIndex = 0
function Start-Shell([string]$name, [string]$factor = "", [string[]]$more = @()) {
  $script:runIndex++
  $script:dataDir = Join-Path $work ("data-{0}-{1}" -f $script:runIndex, $name)
  $psi = New-Object Diagnostics.ProcessStartInfo $exePath
  $psi.UseShellExecute = $false
  $all = @("--no-dialog", "--frame-proof", "--data-dir", $script:dataDir, "--exit-after-ms", "1500000") + $more
  $psi.Arguments = ($all | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join " "
  if ($factor -and $factor -ne "1") { $psi.EnvironmentVariables["SLINT_SCALE_FACTOR"] = $factor } else { $psi.EnvironmentVariables.Remove("SLINT_SCALE_FACTOR") }
  $script:proc = [Diagnostics.Process]::Start($psi)
  Log "started the shell ($name, scale '$factor', pid $($script:proc.Id)): $($psi.Arguments)"
}
# A later launch of the same data folder: hands over to the running copy,
# which brings its window forward (as a second double click on Scribe does).
function Second-Launch([string[]]$more = @()) {
  $psi = New-Object Diagnostics.ProcessStartInfo $exePath
  $psi.UseShellExecute = $false
  $psi.Arguments = (@("--no-dialog", "--data-dir", $script:dataDir) + $more | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join " "
  $p = [Diagnostics.Process]::Start($psi)
  if (-not $p.WaitForExit(20000)) { $p.Kill(); throw "the second launch did not hand over within 20 s" }
}
function Stop-Shell {
  if ($script:proc -and -not $script:proc.HasExited) { $script:proc.Kill(); [void]$script:proc.WaitForExit(10000) }
  $logs = Join-Path $script:dataDir "logs"
  if (Test-Path $logs) {
    $dest = Join-Path $out ("logs\" + (Split-Path -Leaf $script:dataDir)); New-Item -ItemType Directory -Force $dest | Out-Null
    Copy-Item (Join-Path $logs "*.log") $dest -ErrorAction SilentlyContinue
  }
  $script:proc = $null
}
# The shell reads frame-request.txt and deletes it (window.rs,
# read_requests). While Windows still has that deletion pending, a look at
# the name or a write to it is refused with "Access is denied" (runs
# 48217455090 and 48253344167 stopped on it); both wait it out (lesson 26).
#
# Request-Write: the line is written beside the file and moved in, so the
# shell never reads half of it. $true once it is in; $false while the old
# request's deletion is still pending (the refusal is kept in
# $script:requestRefused), never an exception.
function Request-Write([string]$pkFile, [string]$pkLine) {
  $pkTmp = "$pkFile.tmp"
  try {
    [IO.File]::WriteAllText($pkTmp, $pkLine)
    [IO.File]::Move($pkTmp, $pkFile)
    $true
  } catch { $script:requestRefused = $_.Exception.Message; $false }
}
# Whether the shell has taken the request. Not Test-Path, which throws on a
# file being deleted; File.Exists never throws.
function Request-Taken([string]$pkFile) { -not [IO.File]::Exists($pkFile) }
function Request([string]$line) {
  $pkFile = Join-Path $script:dataDir "frame-request.txt"
  $script:requestRefused = ""
  try {
    Wait-Until "the request file to take '$line'" { Request-Write $pkFile $line } 10 | Out-Null
  } catch { throw "$($_.Exception.Message) (last refusal: $script:requestRefused)" }
  Wait-Until "the shell to take the request '$line'" { Request-Taken $pkFile } 10 | Out-Null
  Start-Sleep -Milliseconds 500
}
function Answer {
  $f = Join-Path $script:dataDir "frame-answer.txt"
  if (Test-Path $f) { $t = (Get-Content -Raw $f).Trim(); Remove-Item $f; $t } else { "" }
}
function Hwnd { if (-not $script:proc) { return [IntPtr]::Zero }; [W]::Find([uint32]$script:proc.Id, $WINDOW_TITLE) }
function Window-Shown { $h = Hwnd; $h -ne [IntPtr]::Zero -and [W]::IsWindowVisible($h) }
function Wait-Window {
  Wait-Until "the main window" { if ($script:proc.HasExited) { throw "the shell exited with $($script:proc.ExitCode)" }; if (Window-Shown) { Hwnd } } 90
}
function Client($h) {
  $r = New-Object W+RECT; [void][W]::GetClientRect($h, [ref]$r)
  $p = New-Object W+POINT; [void][W]::ClientToScreen($h, [ref]$p)
  [ordered]@{ x = $p.X; y = $p.Y; w = $r.R - $r.L; h = $r.B - $r.T }
}
function Outer($h) { $r = New-Object W+RECT; [void][W]::GetWindowRect($h, [ref]$r); [ordered]@{ x = $r.L; y = $r.T; w = $r.R - $r.L; h = $r.B - $r.T } }
function Rect-Text($r) { "$($r.x),$($r.y) $($r.w)x$($r.h)" }
function Bring-Front($h) {
  for ($i = 0; $i -lt 5; $i++) {
    if ([W]::GetForegroundWindow() -eq $h) { return $true }
    Key-Down $KEYS.Alt; Key-Up $KEYS.Alt
    [void][W]::SetForegroundWindow($h); Start-Sleep -Milliseconds 300
  }
  [W]::GetForegroundWindow() -eq $h
}
function Shot-Client($h, $name) {
  $c = Client $h
  for ($try = 0; $try -lt 12; $try++) {
    $bmp = [Px]::Grab($c.x, $c.y, $c.w, $c.h)
    if ([Px]::Colors($bmp) -gt 12 -or $try -eq 11) { break }
    $bmp.Dispose(); Start-Sleep -Milliseconds 300
  }
  $bmp.Save((Join-Path $out "$name.png"), [Drawing.Imaging.ImageFormat]::Png)
  $bmp
}
# Every edge row and column of what is seen of the window is the frame's
# own (no desktop or other window showing through a cut-off row): an
# ordered dictionary with ok and the evidence.
function Edge-Check($h, [string]$name, [double]$factor) {
  Mouse-Away; Start-Sleep -Milliseconds 500
  $bmp = Shot-Client $h "edges-$name"
  $corner = [int][math]::Ceiling(8 * $factor) + 1
  $r = [Px]::Edges($bmp, 10, $corner).Split(",", 3)
  $bmp.Dispose()
  [ordered]@{ ok = ([int]$r[0] -eq 0); said = "$($r[0]) of the $($r[1]) edge pixels differ from the frame beside them$(if ([int]$r[0]) { ' (' + $r[2] + ')' })" }
}
function Scale-Of($h) { (Client $h).w / [double]$script:logicalW }

# ---- UI Automation -----------------------------------------------------------
$UIA = [Windows.Automation.AutomationElement]
$Desc = [Windows.Automation.TreeScope]::Descendants
function Root($h) { $UIA::FromHandle($h) }
function Type-Name($e) { $e.Current.ControlType.ProgrammaticName.Replace("ControlType.", "") }
function Describe($e) {
  if (-not $e) { return [ordered]@{ name = ""; type = "(none)" } }
  try {
    $c = $e.Current; $r = $c.BoundingRectangle
    $d = [ordered]@{ name = $c.Name; type = (Type-Name $e); said = $c.LocalizedControlType; help = $c.HelpText
      focusable = $c.IsKeyboardFocusable; focused = $c.HasKeyboardFocus; control = $c.IsControlElement
      rect = @([int][math]::Round($r.X), [int][math]::Round($r.Y), [int][math]::Round($r.Width), [int][math]::Round($r.Height)) }
    $p = $null
    if ($e.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$p)) { $d.value = $p.Current.Value }
    if ($e.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref]$p)) { $d.selected = $p.Current.IsSelected }
    $d
  } catch { [ordered]@{ name = ""; type = "(went away)" } }
}
function All-Els($h) { @((Root $h).FindAll($Desc, [Windows.Automation.Condition]::TrueCondition)) }
function Find-El($h, [string]$name, [string]$type) {
  foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -eq $name -and (Type-Name $e) -eq $type) { return $e } } catch {} }
  $null
}
# The same in every window of the shell: the main window first, then its
# pop-ups.
function Find-Anywhere($h, [string]$name, [string]$type) {
  $e = Find-El $h $name $type; if ($e) { return $e }
  foreach ($w in [W]::Handles([uint32]$script:proc.Id)) { if ($w -ne $h) { $e = Find-El $w $name $type; if ($e) { return $e } } }
  $null
}
function Find-All($h, [string]$type) { @(foreach ($e in (All-Els $h)) { try { if ((Type-Name $e) -eq $type) { $e } } catch {} }) }
function Focused { Start-Sleep -Milliseconds 200; try { Describe ($UIA::FocusedElement) } catch { Describe $null } }
function Short($d) { "$($d.type) '$($d.name)'" }
function Dump-Tree($h, $name) {
  $lines = foreach ($e in (All-Els $h)) { $d = Describe $e; "{0} | '{1}' | said as: {2} | help: '{3}' | focusable: {4} | control view: {5} | {6}" -f $d.type, $d.name, $d.said, $d.help, $d.focusable, $d.control, ($d.rect -join ",") }
  Set-Content (Join-Path $out "tree-$name.txt") $lines -Encoding utf8
}
function Rect-Of($e) { $r = $e.Current.BoundingRectangle; [ordered]@{ x = [int][math]::Round($r.X); y = [int][math]::Round($r.Y); w = [int][math]::Round($r.Width); h = [int][math]::Round($r.Height) } }
function Center($e) { $r = Rect-Of $e; @(($r.x + [int]($r.w / 2)), ($r.y + [int]($r.h / 2))) }
# The page's name, as the window says it: its page area is a group named
# after the page (ui/frame/frame.slint).
function Page-Title($h) {
  Start-Sleep -Milliseconds 250
  foreach ($e in (Find-All $h "Group")) { try { $n = $e.Current.Name; if ($PAGES -contains $n -or $n -eq "Developer") { return $n } } catch {} }
  ""
}
# Where the search went, as the page says it until Stage 4 shows the setting.
function Page-Help($h) { foreach ($e in (Find-All $h "Text")) { try { if ($e.Current.Name -like "Search went to: *") { return $e.Current.Name } } catch {} }; "" }
function Entry($h, $label) { Find-El $h $label "TabItem" }
function Search-Value($h) { $d = Describe (Find-El $h "Search settings" "Edit"); "$($d.value)" }

# ---- UI Automation through its COM client ------------------------------------
# What a screen reader reads that the managed client (System.Windows.Automation,
# above) answers "Unsupported Property" for, or cannot hear: an element's
# LiveSetting (30135: 0 off, 1 polite, 2 assertive), its HeadingLevel (30173:
# 80050 none, 80051 for level 1 and on), its FullDescription (30159, where
# Slint's accessible-description lands, lesson 3), and the LiveRegionChanged
# event (20024) a screen reader announces a live region's change on. Read
# through UIAutomationCore's CUIAutomation, as a screen reader reads them.
# Only the methods used are declared; the others hold their places in the
# tables. (Moved here from home.ps1, which read LiveSetting first.)
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Threading;

[ComImport, Guid("30cbe57d-d9d0-452a-ab13-7ac5ac4825ee"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IPkAutomation {
  void CompareElements(); void CompareRuntimeIds(); void GetRootElement();
  IPkElement ElementFromHandle(IntPtr hwnd);
  void ElementFromPoint(); void GetFocusedElement(); void GetRootElementBuildCache();
  void ElementFromHandleBuildCache(); void ElementFromPointBuildCache(); void GetFocusedElementBuildCache();
  void CreateTreeWalker(); void ControlViewWalker(); void ContentViewWalker(); void RawViewWalker();
  void RawViewCondition(); void ControlViewCondition(); void ContentViewCondition(); void CreateCacheRequest();
  [return: MarshalAs(UnmanagedType.IUnknown)] object CreateTrueCondition();
  void CreateFalseCondition(); void CreatePropertyCondition(); void CreatePropertyConditionEx();
  void CreateAndCondition(); void CreateAndConditionFromArray(); void CreateAndConditionFromNativeArray();
  void CreateOrCondition(); void CreateOrConditionFromArray(); void CreateOrConditionFromNativeArray();
  void CreateNotCondition();
  void AddAutomationEventHandler(int eventId, IPkElement element, int scope, IntPtr cacheRequest, IPkEventHandler handler);
  void RemoveAutomationEventHandler(); void AddPropertyChangedEventHandlerNativeArray(); void AddPropertyChangedEventHandler();
  void RemovePropertyChangedEventHandler(); void AddStructureChangedEventHandler(); void RemoveStructureChangedEventHandler();
  void AddFocusChangedEventHandler(); void RemoveFocusChangedEventHandler();
  void RemoveAllEventHandlers();
}

[ComImport, Guid("d22108aa-8ac5-49a5-837b-37bbb3d7591e"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IPkElement {
  void SetFocus(); void GetRuntimeId(); void FindFirst();
  IPkElementArray FindAll(int scope, [MarshalAs(UnmanagedType.IUnknown)] object condition);
  void FindFirstBuildCache(); void FindAllBuildCache(); void BuildUpdatedCache();
  [return: MarshalAs(UnmanagedType.Struct)] object GetCurrentPropertyValue(int property);
}

[ComImport, Guid("14314595-b4bc-4055-95f2-58f2e42c9855"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IPkElementArray {
  int Length { get; }
  IPkElement GetElement(int index);
}

[ComImport, Guid("146c3c17-f12e-4e22-8c27-f894b9b79c69"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IPkEventHandler {
  void HandleAutomationEvent([MarshalAs(UnmanagedType.Interface)] IPkElement sender, int eventId);
}

// Each LiveRegionChanged event heard, as "<ms since Start>|<live setting>|<name>".
[ComVisible(true), ClassInterface(ClassInterfaceType.None)]
public class PkLiveHeard : IPkEventHandler {
  readonly object gate = new object();
  readonly List<string> heard = new List<string>();
  readonly System.Diagnostics.Stopwatch clock = System.Diagnostics.Stopwatch.StartNew();
  public void HandleAutomationEvent(IPkElement sender, int eventId) {
    string name = "", live = "";
    try { name = Convert.ToString(sender.GetCurrentPropertyValue(PkUia.Name)); } catch (Exception e) { name = "(unreadable: " + e.Message + ")"; }
    try { live = Convert.ToString(sender.GetCurrentPropertyValue(PkUia.Live)); } catch { live = "?"; }
    lock (gate) { heard.Add(clock.ElapsedMilliseconds + "|" + live + "|" + name); }
  }
  public string[] Heard() { lock (gate) { return heard.ToArray(); } }
}

public static class PkUia {
  public const int Name = 30005, ControlType = 30003, Live = 30135, Heading = 30173, FullDescription = 30159,
    IsControl = 30017, Focusable = 30009, Offscreen = 30022, Descendants = 4, Subtree = 7, LiveRegionChanged = 20024;
  static IPkAutomation Make() {
    return (IPkAutomation)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("ff48dba4-60ef-4201-aa87-54103eef594e")));
  }
  static string Prop(IPkElement e, int id) { try { return Convert.ToString(e.GetCurrentPropertyValue(id)); } catch { return ""; } }
  // The LiveSetting of every element under the window named `name`.
  public static int[] LiveNamed(IntPtr hwnd, string name) {
    var uia = Make();
    var all = uia.ElementFromHandle(hwnd).FindAll(Descendants, uia.CreateTrueCondition());
    var found = new List<int>();
    for (int i = 0; i < all.Length; i++) {
      var e = all.GetElement(i);
      if (Prop(e, Name) == name) found.Add(Convert.ToInt32(e.GetCurrentPropertyValue(Live)));
    }
    return found.ToArray();
  }
  // Every element under the window as "name|controlType|live|heading|focusable|control|offscreen|fullDescription".
  public static string[] Elements(IntPtr hwnd) {
    var uia = Make();
    var all = uia.ElementFromHandle(hwnd).FindAll(Descendants, uia.CreateTrueCondition());
    var lines = new List<string>();
    for (int i = 0; i < all.Length; i++) {
      var e = all.GetElement(i);
      lines.Add(string.Join("|", new[] { Prop(e, Name).Replace("|", "/"), Prop(e, ControlType), Prop(e, Live), Prop(e, Heading),
        Prop(e, Focusable), Prop(e, IsControl), Prop(e, Offscreen), Prop(e, FullDescription).Replace("|", "/") }));
    }
    return lines.ToArray();
  }
  // Listening for LiveRegionChanged under a window, on a thread of the
  // multithreaded apartment (UI Automation's events are not delivered to a
  // single-threaded one that does not pump, as PowerShell's does not).
  static IPkAutomation listening;
  static PkLiveHeard heardBy;
  public static void Listen(IntPtr hwnd) {
    Exception failed = null;
    var t = new Thread(() => {
      try {
        listening = Make(); heardBy = new PkLiveHeard();
        listening.AddAutomationEventHandler(LiveRegionChanged, listening.ElementFromHandle(hwnd), Subtree, IntPtr.Zero, heardBy);
      } catch (Exception e) { failed = e; }
    });
    t.SetApartmentState(ApartmentState.MTA); t.Start(); t.Join();
    if (failed != null) throw failed;
  }
  public static string[] StopListening() {
    var was = heardBy; var uia = listening;
    if (uia != null) {
      var t = new Thread(() => { try { uia.RemoveAllEventHandlers(); } catch { } });
      t.SetApartmentState(ApartmentState.MTA); t.Start(); t.Join();
    }
    listening = null; heardBy = null;
    return was == null ? new string[0] : was.Heard();
  }
}
'@
# The live setting, as a word, of the element named the name given in the
# window (handle) that has one, else of the first so named (a label and its
# region can share a name); "missing" when none is so named.
function Live-Named($pkWindow, [string]$pkName) {
  try { $pkValues = @([PkUia]::LiveNamed([IntPtr]$pkWindow, $pkName)) } catch { return "unreadable ($($_.Exception.Message))" }
  if ($pkValues.Count -eq 0) { return "missing" }
  $pkSaid = @($pkValues | ForEach-Object { Live-Word $_ })
  $pkSet = @($pkSaid | Where-Object { $_ -in @("polite", "assertive") })
  if ($pkSet.Count) { $pkSet[0] } else { $pkSaid[0] }
}
function Live-Word($pkValue) { switch ([string]$pkValue) { "0" { "off" } "1" { "polite" } "2" { "assertive" } default { "unknown ($pkValue)" } } }
# Every element under the window as the COM client reads it: ordered
# dictionaries with name, type (UI Automation's control type id), live (a
# word), heading (0 for none, else the level), focusable, control (in the
# control view), offscreen and description (FullDescription).
function Uia-Elements($pkWindow) {
  @(foreach ($pkLine in [PkUia]::Elements([IntPtr]$pkWindow)) {
    $pkF = $pkLine.Split("|")
    $pkHeading = 0; $pkLevel = 0
    if ([int]::TryParse($pkF[3], [ref]$pkLevel) -and $pkLevel -gt 80050) { $pkHeading = $pkLevel - 80050 }
    [ordered]@{ name = $pkF[0]; type = $pkF[1]; live = (Live-Word $(if ($pkF[2]) { $pkF[2] } else { "0" })); heading = $pkHeading
      focusable = ($pkF[4] -eq "True"); control = ($pkF[5] -eq "True"); offscreen = ($pkF[6] -eq "True"); description = $pkF[7] }
  })
}
# The LiveRegionChanged events heard under the window while the block ran
# (given the window): each "<ms>|<live setting>|<name>", as a screen reader
# hears them. Listening starts before the block and stops after it, also
# when it throws.
function Live-Heard($pkWindow, [scriptblock]$pkAction, [int]$pkSettleMs = 1500) {
  [PkUia]::Listen([IntPtr]$pkWindow)
  try { & $pkAction $pkWindow | Out-Null; Start-Sleep -Milliseconds $pkSettleMs }
  finally { $pkHeard = @([PkUia]::StopListening()) }
  ,([string[]]$pkHeard)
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
  $m = [ordered]@{
    point = $point
    privateWorkingSetMb = if ($ws.Count) { [math]::Round((& $median $ws) / 1MB, 2) } else { $null }
    privateBytesMb = [math]::Round((& $median $pb) / 1MB, 2)
    threads = $p.Threads.Count; handles = $p.HandleCount
    windowExists = ([W]::Find([uint32]$id, $WINDOW_TITLE) -ne [IntPtr]::Zero)
    topLevelWindows = @([W]::Windows([uint32]$id)).Count
  }
  Log "memory, ${point}: $($m.privateWorkingSetMb) MB private working set, $($m.privateBytesMb) MB private bytes (commit), main window exists: $($m.windowExists)"
  $m
}

# ---- helpers every page proof uses -------------------------------------------
# native/README.md, "What Windows does differently", is why each one exists:
# every page lane before them wrote its own and got it wrong in a new way.
# proof-kit.selftest.ps1 proves the parts that need no window.
#
# Every parameter, local and loop variable below starts with `pk` (lesson
# 2): PowerShell's variables have no case and a script block runs in the
# scope of the helper that calls it, so a block a page hands in ($test,
# $excuse, an edge rule) that reads `$Today` or `$h` must find the page's,
# not a helper's. Call the helpers by position. A block is also given what
# it needs as arguments: names (name, native box, today's box) for both of
# Compare-Boxes' blocks, the window for Wait-Shown's.
#
# A page script must not define a function with one of these names: a page
# that does (general.ps1 has its own Tab-To on its branch) replaces the
# helper for itself.

# Text with `\uXXXX` escapes (a backslash, u and four hex digits) turned
# into the characters, so a script stays ASCII (lesson 1): "Export" with
# the escape of 2026 after it gives "Export" and an ellipsis.
function Named-Text([string]$pkText) {
  [regex]::Replace($pkText, '\\u([0-9A-Fa-f]{4})',{ param($pkMatch) [string][char][Convert]::ToInt32($pkMatch.Groups[1].Value, 16) })
}

# Tab (or Shift+Tab) one key at a time, the focus read after each, until the
# focused element is named the name given (lesson 13). Gives every stop on
# the way, as `Short` says it, the last being the named one's; throws with
# the whole path when that many keys never reach it.
function ProofKit-Walk($pkWindow, [string]$pkName, [int]$pkMost, [string[]]$pkMods, [string]$pkHow) {
  $pkPath = New-Object System.Collections.ArrayList
  for ($pkStep = 0; $pkStep -lt $pkMost; $pkStep++) {
    Press "Tab" $pkMods
    $pkFocus = Focused
    [void]$pkPath.Add((Short $pkFocus))
    if ($pkFocus.name -eq $pkName) { return ,([string[]]$pkPath.ToArray()) }
  }
  $pkFront = $pkWindow -and ([W]::GetForegroundWindow() -eq $pkWindow)
  throw "$pkHow never reached '$pkName' in $pkMost keys (the window has the foreground: $pkFront); it went $($pkPath -join ' > ')"
}
function Tab-To($pkWindow, [string]$pkName, [int]$pkMost = 50) { ProofKit-Walk $pkWindow $pkName $pkMost @() "Tab" }
function ShiftTab-To($pkWindow, [string]$pkName, [int]$pkMost = 50) { ProofKit-Walk $pkWindow $pkName $pkMost @("Shift") "Shift+Tab" }
# That many Tabs, one at a time, and every stop, for a check of the order.
function Tab-Path($pkWindow, [int]$pkCount) {
  $pkPath = New-Object System.Collections.ArrayList
  for ($pkStep = 0; $pkStep -lt $pkCount; $pkStep++) { Press "Tab"; [void]$pkPath.Add((Short (Focused))) }
  ,([string[]]$pkPath.ToArray())
}

# Whether the test (a script block given the window) comes true within the
# seconds given, asked again every 150 ms: read what a change shows only
# after waiting for it (lesson 19). The test must give exactly one [bool]
# (write [bool](...)); anything else stops the wait, as a value leaked into
# the pipeline would otherwise pass for "shown". An exception counts as not
# yet (an element can go away while it is read), and the last one is
# logged; when every attempt threw, the last exception is thrown.
function Wait-Shown($pkWindow, [scriptblock]$pkTest, [string]$pkWhat, [int]$pkSeconds = 10) {
  $pkEnd = (Get-Date).AddSeconds($pkSeconds)
  $pkTries = 0; $pkThrew = 0; $pkLast = $null
  while ($true) {
    $pkTries++
    $pkGot = $null; $pkFailed = $false
    try { $pkGot = @(& $pkTest $pkWindow) } catch { $pkFailed = $true; $pkThrew++; $pkLast = $_.Exception }
    if (-not $pkFailed) {
      if ($pkGot.Count -ne 1 -or -not ($pkGot[0] -is [bool])) {
        $pkSaid = if ($pkGot.Count -eq 0) { "nothing" } else { ($pkGot | ForEach-Object { if ($null -eq $_) { "null" } else { $_.GetType().Name } }) -join ", " }
        throw "Wait-Shown '$pkWhat': the test gave $pkSaid, not one bool; write [bool](...)"
      }
      if ($pkGot[0]) { return $true }
    }
    if ((Get-Date) -ge $pkEnd) { break }
    Start-Sleep -Milliseconds 150
  }
  if ($pkThrew -eq $pkTries) { throw "Wait-Shown '$pkWhat': every one of $pkTries attempts threw; the last: $($pkLast.Message)" }
  Log "not shown within $pkSeconds s: $pkWhat$(if ($pkLast) { " ($pkThrew of $pkTries attempts threw; the last: $($pkLast.Message))" })"
  $false
}

# A box as four numbers (x, y, width, height); $null when there is none,
# and the string "non-finite" when a number is missing, not a number, NaN
# or infinite (such a box is unmeasured, never compared as 0).
function ProofKit-Box($pkValue) {
  if ($null -eq $pkValue) { return $null }
  $pkList = @($pkValue)
  if ($pkList.Count -lt 4) { return "non-finite" }
  $pkNums = New-Object System.Collections.ArrayList
  foreach ($pkOne in $pkList[0..3]) {
    if ($null -eq $pkOne -or $pkOne -is [bool]) { return "non-finite" }
    $pkNum = 0.0
    if (-not [double]::TryParse([string]$pkOne, [Globalization.NumberStyles]::Float, [Globalization.CultureInfo]::InvariantCulture, [ref]$pkNum)) { return "non-finite" }
    if ([double]::IsNaN($pkNum) -or [double]::IsInfinity($pkNum)) { return "non-finite" }
    [void]$pkNums.Add($pkNum)
  }
  ,([double[]]$pkNums.ToArray())
}

# What a page's excuse says for one box: a reason, or "" for none. Anything
# but a string or nothing stops the comparison, so a stray value cannot
# excuse a box without a reason written down.
function ProofKit-Excuse([scriptblock]$pkBlock, [string]$pkKey, $pkN, $pkT) {
  $pkGot = @(& $pkBlock $pkKey $pkN $pkT | Where-Object { $null -ne $_ -and "$_" -ne "" })
  if ($pkGot.Count -eq 0) { return "" }
  if ($pkGot.Count -ne 1 -or -not ($pkGot[0] -is [string])) { throw "the excuse for '$pkKey' gave $(($pkGot | ForEach-Object { $_.GetType().Name }) -join ', '), not one reason string" }
  $pkGot[0]
}

# The native page's boxes against today's, box by box, in device pixels.
#
#   native, today   dictionaries (ordered or not) from a box's name to its
#                   box, @(x, y, width, height) in logical (CSS) pixels from
#                   the window's corner; a missing or $null box is one that
#                   side does not have. UI Automation's device pixels are
#                   divided by the scale first.
#   scale           1.5 at 150%.
#   height          the window's height in logical pixels.
#   edges           for a box whose edges are not all comparable (lessons 9
#                   and 10), its name to the edges to compare, of 0 left,
#                   1 top, 2 right, 3 bottom: an array, or a script block
#                   given (name, native box, today's box) that returns one.
#   excuse          optional script block given (name, native box, today's
#                   box; the native box $null when it is missing): a reason
#                   string excuses the box (listed in `excused` with the
#                   reason, not counted in `compared`), $null or "" does not.
#
# A box today's page has and the native page does not is excused when
# today's has no width or height (a closed `details`, lesson 24), when it
# ends below the window's bottom (Slint leaves what is scrolled out of view
# out of the tree, lesson 6), or when the excuse gives a reason (lesson 24's
# boxes under a closed summary); otherwise it is unmeasured, as is a box
# only the native page has, and a box with a number that is not finite.
# Gives an ordered dictionary: worstDevicePx and worstBox (the largest
# compared edge apart and its box), compared (how many boxes were
# compared), unmeasured (their names), excused (name and reason each) and
# parts (per box: native, today and apart in device pixels, and the edges
# compared; or why it was not compared).
function Compare-Boxes($pkNative, $pkToday, [double]$pkScale, [double]$pkHeight, [hashtable]$pkEdgesFor = @{}, [scriptblock]$pkExcuse = $null) {
  $pkNames = New-Object System.Collections.ArrayList
  foreach ($pkSide in @($pkToday, $pkNative)) {
    if ($null -eq $pkSide) { continue }
    if (-not ($pkSide -is [System.Collections.IDictionary])) { throw "Compare-Boxes takes dictionaries of boxes, not $($pkSide.GetType().Name)" }
    foreach ($pkKey in @($pkSide.Keys)) { if (-not $pkNames.Contains([string]$pkKey)) { [void]$pkNames.Add([string]$pkKey) } }
  }
  $pkResult = [ordered]@{
    worstDevicePx = 0.0; worstBox = ""; compared = 0
    unmeasured = New-Object System.Collections.ArrayList
    excused = New-Object System.Collections.ArrayList
    parts = [ordered]@{}
  }
  foreach ($pkKey in $pkNames) {
    $pkN = if ($null -ne $pkNative) { ProofKit-Box $pkNative[$pkKey] } else { $null }
    $pkT = if ($null -ne $pkToday) { ProofKit-Box $pkToday[$pkKey] } else { $null }
    if ($pkN -is [string] -or $pkT -is [string]) {
      $pkSaid = if ($pkN -is [string]) { "the native box" } else { "today's box" }
      [void]$pkResult.unmeasured.Add($pkKey)
      $pkResult.parts[$pkKey] = [ordered]@{ unmeasured = "$pkSaid has a number that is missing or not finite" }
      continue
    }
    if (-not $pkN) {
      $pkWhy = $null
      if ($pkT -and ($pkT[2] -le 0 -or $pkT[3] -le 0)) { $pkWhy = "today's box has no size ($($pkT[2]) x $($pkT[3]))" }
      elseif ($pkT -and ($pkT[1] + $pkT[3]) -gt $pkHeight) { $pkWhy = "today's box ends at $($pkT[1] + $pkT[3]), below the window's bottom at $pkHeight, and Slint leaves what is scrolled out of view out of the tree" }
      elseif ($pkT -and $pkExcuse) { $pkWhy = ProofKit-Excuse $pkExcuse $pkKey $null $pkT }
      if ($pkWhy) {
        [void]$pkResult.excused.Add([ordered]@{ box = $pkKey; reason = $pkWhy })
        $pkResult.parts[$pkKey] = [ordered]@{ excused = $pkWhy }
      } else {
        $pkSaid = if ($pkT) { "the native page has no such box" } else { "neither page has it" }
        [void]$pkResult.unmeasured.Add($pkKey)
        $pkResult.parts[$pkKey] = [ordered]@{ unmeasured = $pkSaid }
      }
      continue
    }
    if (-not $pkT) {
      [void]$pkResult.unmeasured.Add($pkKey)
      $pkResult.parts[$pkKey] = [ordered]@{ unmeasured = "today's page has no such box" }
      continue
    }
    if ($pkExcuse) {
      $pkWhy = ProofKit-Excuse $pkExcuse $pkKey $pkN $pkT
      if ($pkWhy) {
        [void]$pkResult.excused.Add([ordered]@{ box = $pkKey; reason = $pkWhy })
        $pkResult.parts[$pkKey] = [ordered]@{ excused = $pkWhy }
        continue
      }
    }
    $pkEdges = @(0, 1, 2, 3)
    if ($pkEdgesFor.ContainsKey($pkKey)) {
      $pkRule = $pkEdgesFor[$pkKey]
      $pkEdges = if ($pkRule -is [scriptblock]) { @(& $pkRule $pkKey $pkN $pkT) } else { @($pkRule) }
      if ($pkEdges.Count -eq 0 -or @($pkEdges | Where-Object { $_ -notin @(0, 1, 2, 3) }).Count) { throw "the edges to compare for '$pkKey' are '$($pkEdges -join ',')': give some of 0 (left), 1 (top), 2 (right) and 3 (bottom)" }
      $pkEdges = @($pkEdges | ForEach-Object { [int]$_ } | Sort-Object -Unique)
    }
    $pkNd = @(($pkN[0] * $pkScale), ($pkN[1] * $pkScale), (($pkN[0] + $pkN[2]) * $pkScale), (($pkN[1] + $pkN[3]) * $pkScale))
    $pkTd = @(($pkT[0] * $pkScale), ($pkT[1] * $pkScale), (($pkT[0] + $pkT[2]) * $pkScale), (($pkT[1] + $pkT[3]) * $pkScale))
    $pkApart = @(0..3 | ForEach-Object { [math]::Round($pkNd[$_] - $pkTd[$_], 2) })
    foreach ($pkEdge in $pkEdges) {
      if ([math]::Abs($pkApart[$pkEdge]) -gt $pkResult.worstDevicePx) { $pkResult.worstDevicePx = [math]::Abs($pkApart[$pkEdge]); $pkResult.worstBox = $pkKey }
    }
    $pkResult.compared++
    $pkResult.parts[$pkKey] = [ordered]@{
      native = @($pkNd | ForEach-Object { [math]::Round($_, 2) }); today = @($pkTd | ForEach-Object { [math]::Round($_, 2) })
      apart = $pkApart; compared = $pkEdges
    }
  }
  $pkResult
}

# One check whose verdict and evidence are built from the same named facts
# (lesson 5): the facts map what was checked to a [bool], or to @([bool],
# "what was seen"), the second a [string]. The check passes only when every
# fact is true, and every fact is written in the evidence, the unmet ones
# first. A fact that is anything else stops the check, so nothing can be
# shown and not counted; the context is written after the facts as not
# counted. Arguments: id, title, facts, context, proof letter (default H).
function Check-All($pkId, $pkTitle, [System.Collections.Specialized.OrderedDictionary]$pkFacts, [string]$pkContext = "", [string]$pkProof = "H") {
  if (-not $pkFacts -or $pkFacts.Count -eq 0) { throw "Check-All '$pkId' has no facts to decide on" }
  $pkSaid = New-Object System.Collections.ArrayList
  $pkUnmet = New-Object System.Collections.ArrayList
  foreach ($pkKey in @($pkFacts.Keys)) {
    $pkValue = $pkFacts[$pkKey]; $pkDetail = ""
    if ($pkValue -is [array] -and $pkValue.Count -eq 2 -and $pkValue[0] -is [bool] -and $pkValue[1] -is [string]) { $pkDetail = " ($($pkValue[1]))"; $pkValue = $pkValue[0] }
    if (-not ($pkValue -is [bool])) {
      $pkType = if ($null -eq $pkValue) { "null" } elseif ($pkValue -is [array]) { "an array of " + (($pkValue | ForEach-Object { if ($null -eq $_) { "null" } else { $_.GetType().Name } }) -join ", ") } else { $pkValue.GetType().Name }
      throw "Check-All '$pkId': the fact '$pkKey' is $pkType, not a bool or @(bool, string); write [bool](...), or put it in the context"
    }
    if (-not $pkValue) { [void]$pkUnmet.Add([string]$pkKey) }
    [void]$pkSaid.Add("${pkKey}: $pkValue$pkDetail")
  }
  $pkEvidence = ($pkSaid -join "; ")
  if ($pkUnmet.Count) { $pkEvidence = "not met: $($pkUnmet -join ', '); " + $pkEvidence }
  if ($pkContext) { $pkEvidence += "; not counted: $pkContext" }
  Check $pkProof $pkId $pkTitle (Verdict ($pkUnmet.Count -eq 0)) $pkEvidence
}

# The look's box check on a Compare-Boxes result: it fails when the number
# of boxes compared is not the expected count, at least 1 (lesson 2: a
# check that compared nothing passes), when any box is unmeasured, or when
# the worst compared edge is more than the limit in device pixels from
# today's; the boxes are named. A $null result (no boxes were read) fails.
# Arguments: id, title, the result, the expected count, the limit (1.05).
function Box-Check($pkId, $pkTitle, $pkResult, [int]$pkExpected, [double]$pkLimit = 1.05) {
  if ($pkExpected -lt 1) { throw "Box-Check '$pkId' expects $pkExpected boxes: a box check compares at least one" }
  if (-not $pkResult) {
    Check-All $pkId $pkTitle ([ordered]@{ "boxes were read" = $false }) "" "L"
    return
  }
  $pkParts =foreach ($pkKey in @($pkResult.parts.Keys)) {
    $pkPart = $pkResult.parts[$pkKey]
    if ($pkPart.Contains("apart")) {
      $pkOnly = if (@($pkPart.compared).Count -lt 4) { " (edges " + (@($pkPart.compared) -join ",") + ")" } else { "" }
      "$pkKey $($pkPart.apart -join '/')$pkOnly"
    }
  }
  $pkUnmeasured = @($pkResult.unmeasured | ForEach-Object { "$_ ($($pkResult.parts[$_].unmeasured))" })
  $pkExcused = @($pkResult.excused | ForEach-Object { "$($_.box) ($($_.reason))" })
  $pkFacts = [ordered]@{}
  $pkFacts["compared $($pkResult.compared) boxes of the $pkExpected expected"] = ($pkResult.compared -eq $pkExpected)
  $pkFacts["unmeasured: $(if ($pkUnmeasured.Count) { $pkUnmeasured -join ', ' } else { 'none' })"] = ($pkUnmeasured.Count -eq 0)
  $pkFacts["worst edge $($pkResult.worstDevicePx) device px$(if ($pkResult.worstBox) { ' (' + $pkResult.worstBox + ')' }), at most $pkLimit"] = ([double]$pkResult.worstDevicePx -le $pkLimit)
  $pkContext = "per box, left/top/right/bottom apart in device px: $(@($pkParts) -join '; ')$(if ($pkExcused.Count) { '; excused: ' + ($pkExcused -join ', ') })"
  Check-All $pkId $pkTitle $pkFacts $pkContext "L"
}

# Where today's pictures of a page are at a scale (`$Today\<folder>`, from
# gallery/web/frame-capture.mjs), or $null when there are none to compare
# with: the folder, its geometry.json there and no capture-failed.txt
# (lessons 22 and 23). A page not captured at 125 percent whose folder is
# not there at all gets a note and $null; anything else missing, at any
# scale, records the page's look and boxes checks as failed with the
# capture's own reason, and gives $null.
#
# Arguments: the folder's name, the percent, then the look check and the
# boxes check the page records, each @(id, title), so the failure lands on
# the same check a good run records; a page with one boxes check per scene
# gives them all, @(@(id, title), @(id, title)). -pkAllScales:
# today-baseline.ps1 passes the page's flag at 125 percent too, so a
# missing folder fails there as well.
function Today-Pictures([string]$pkFolder, [int]$pkPct, [string[]]$pkLook, [object[]]$pkBoxes, [switch]$pkAllScales) {
  if (-not $script:Today) { throw "Today-Pictures reads the page script's -Today, which is empty" }
  # A list of pairs, kept a list of pairs (an `if` as an expression would
  # unroll a list of one pair into the pair).
  $pkBoxChecks = New-Object System.Collections.ArrayList
  if (@($pkBoxes).Count -gt 0 -and @($pkBoxes)[0] -is [array]) { foreach ($pkOne in $pkBoxes) { [void]$pkBoxChecks.Add(@($pkOne)) } }
  else { [void]$pkBoxChecks.Add(@($pkBoxes)) }
  $pkBadBoxes = 0
  foreach ($pkOne in $pkBoxChecks) { if ($pkOne.Count -ne 2 -or -not ($pkOne[0] -is [string]) -or -not ($pkOne[1] -is [string])) { $pkBadBoxes++ } }
  if (@($pkLook).Count -ne 2 -or @($pkBoxes).Count -eq 0 -or $pkBadBoxes) { throw "Today-Pictures '$pkFolder': give the look check and the boxes check, each @(id, title), or the boxes checks as @(@(id, title), ...)" }
  $pkDir = Join-Path $script:Today $pkFolder
  $pkFailed = Join-Path $pkDir "capture-failed.txt"
  $pkGeometry = Join-Path $pkDir "geometry.json"
  if ((Test-Path $pkDir) -and -not (Test-Path $pkFailed) -and (Test-Path $pkGeometry)) { return $pkDir }
  if ($pkPct -eq 125 -and -not $pkAllScales -and -not (Test-Path $pkDir)) {
    Not-Compared "no pictures of today's $pkFolder page at $pkPct% ($pkDir): today-baseline.ps1 does not capture it at 125%, so it is not compared at this scale"
    return $null
  }
  $pkWhy = "the folder has no geometry.json"
  if (-not (Test-Path $pkDir)) { $pkWhy = "frame-capture.mjs wrote no folder (does today-baseline.ps1 pass the page's flag at this scale?)" }
  if (Test-Path $pkFailed) { $pkWhy = "the capture failed twice: " + (Get-Content -Raw $pkFailed).Trim() }
  if ($pkWhy.Length -gt 4000) { $pkWhy = $pkWhy.Substring(0, 4000) + " ..." }
  Check "L" $pkLook[0] $pkLook[1] "fail" "no pictures of today's page in ${pkDir}: $pkWhy"
  foreach ($pkBox in $pkBoxChecks) { Check "L" $pkBox[0] $pkBox[1] "fail" "no boxes of today's page in ${pkDir}: $pkWhy" }
  $null
}
