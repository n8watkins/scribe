# The Stage 1c proofs of the native shell (docs/NATIVE-PHASE3.md), on a
# hosted Windows runner: the proof screen (`--proof-screen`) of the release
# exe, driven with real synthesized keys and mouse (SendInput) and read back
# through UI Automation, which is what Narrator reads.
#
#   B  keyboard: Tab reaches the list, the arrow keys move between rows,
#      Enter opens a row, the focus is drawn, Tab leaves the list; and the
#      roles and names UI Automation gives for every part.
#   C  text entry in the editor: typing, selecting, the clipboard, undo,
#      moving by word, the caret and the selection drawn, dead keys.
#   D  scaling: the window at 100, 125, 150 and 200 percent, and a change of
#      scale while it is open (what a move between monitors sends).
#   M  memory: private working set and private bytes with the window never
#      opened, open, and closed again.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse, the
# clipboard and the foreground, and changes the display resolution. It
# refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\proofs.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out proofs-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and
# its evidence), pictures, the accessibility tree as text, and the shell's
# logs. Exits 1 when a check failed, after the report is written, unless
# -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "proofs-out",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1200
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "proofs.ps1 takes the keyboard, the mouse and the clipboard: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP "scribe-native-proofs"
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe native proofs"
# The proof window's size in logical pixels (ui/proofs.slint).
$BASE_W = 720; $BASE_H = 460

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -ReferencedAssemblies System.Drawing @"
using System; using System.Drawing; using System.Drawing.Imaging; using System.Runtime.InteropServices; using System.Text;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  public delegate bool EnumProc(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr p);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetWindowDpiAwarenessContext(IntPtr h);
  [DllImport("user32.dll")] public static extern int GetAwarenessFromDpiAwarenessContext(IntPtr c);
  [DllImport("user32.dll")] public static extern bool AreDpiAwarenessContextsEqual(IntPtr a, IntPtr b);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr LoadKeyboardLayout(string id, uint flags);
  [DllImport("user32.dll")] public static extern IntPtr GetKeyboardLayout(uint thread);
  [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr h, uint msg, IntPtr w, IntPtr l, uint flags, uint ms, out IntPtr result);
  public static IntPtr Find(uint pid, string title) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid) { var s = new StringBuilder(256); GetWindowText(h, s, 256); if (s.ToString() == title) { found = h; return false; } } return true; }, IntPtr.Zero);
    return found;
  }
  // Every top-level window of the process: "title|visible".
  public static string[] Windows(uint pid) {
    var list = new System.Collections.Generic.List<string>();
    EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid) { var s = new StringBuilder(256); GetWindowText(h, s, 256); list.Add(s.ToString() + "|" + (IsWindowVisible(h) ? "1" : "0")); } return true; }, IntPtr.Zero);
    return list.ToArray();
  }
  public static bool PerMonitorV2(IntPtr h) { return AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(h), new IntPtr(-4)); }
}
// Real input: what a keyboard and a mouse send (SendInput).
public static class K {
  [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] struct U { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public U u; }
  [DllImport("user32.dll", SetLastError=true)] static extern uint SendInput(uint n, INPUT[] inputs, int size);
  [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint mapType);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern short VkKeyScan(char ch);
  static void Send(INPUT i) { if (SendInput(1, new[] { i }, Marshal.SizeOf(typeof(INPUT))) != 1) throw new Exception("SendInput failed: " + Marshal.GetLastWin32Error()); }
  // The arrow keys, Home, End, Page Up and Down, Insert and Delete are
  // extended keys; without the flag Windows reads them as the number pad's
  // and drops Shift.
  static bool Ext(ushort vk) { return (vk >= 0x21 && vk <= 0x28) || vk == 0x2D || vk == 0x2E; }
  public static void Key(ushort vk, bool up) {
    var i = new INPUT(); i.type = 1; i.u.ki.wVk = vk; i.u.ki.wScan = (ushort)MapVirtualKey(vk, 0);
    i.u.ki.dwFlags = (up ? 2u : 0u) | (Ext(vk) ? 1u : 0u); Send(i);
  }
  // A key by its position on the keyboard, so the active layout decides
  // what it types (dead keys).
  public static void Scan(ushort scan, bool up) {
    var i = new INPUT(); i.type = 1; i.u.ki.wScan = scan; i.u.ki.dwFlags = 8u | (up ? 2u : 0u); Send(i);
  }
  public static void Unicode(char c) {
    var d = new INPUT(); d.type = 1; d.u.ki.wScan = c; d.u.ki.dwFlags = 4u; Send(d);
    var u = new INPUT(); u.type = 1; u.u.ki.wScan = c; u.u.ki.dwFlags = 4u | 2u; Send(u);
  }
  public static void MouseTo(int x, int y) {
    int vx = W.GetSystemMetrics(76), vy = W.GetSystemMetrics(77), vw = W.GetSystemMetrics(78), vh = W.GetSystemMetrics(79);
    var i = new INPUT(); i.type = 0;
    i.u.mi.dx = (int)Math.Round((x - vx) * 65535.0 / (vw - 1)); i.u.mi.dy = (int)Math.Round((y - vy) * 65535.0 / (vh - 1));
    i.u.mi.dwFlags = 0x0001 | 0x8000 | 0x4000; Send(i);
  }
  public static void MouseButton(bool down) { var i = new INPUT(); i.type = 0; i.u.mi.dwFlags = down ? 0x0002u : 0x0004u; Send(i); }
}
// Pixels of a screen capture.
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
  // How many pixels are within tol of (r, g, b) in every channel.
  public static int CountNear(Bitmap b, int r, int g, int bl, int tol) {
    int stride; var a = Bytes(b, out stride); int n = 0;
    for (int y = 0; y < b.Height; y++) for (int x = 0; x < b.Width; x++) { int i = y * stride + x * 4;
      if (Math.Abs(a[i] - bl) <= tol && Math.Abs(a[i + 1] - g) <= tol && Math.Abs(a[i + 2] - r) <= tol) n++; }
    return n;
  }
  // The box of the pixels that differ by more than tol between two same-size
  // pictures: "left,top,width,height,count", or "" when none do.
  public static string DiffBox(Bitmap p, Bitmap q, int tol) {
    int s1, s2; var a = Bytes(p, out s1); var c = Bytes(q, out s2);
    int l = int.MaxValue, t = int.MaxValue, r = -1, bt = -1, n = 0;
    for (int y = 0; y < p.Height; y++) for (int x = 0; x < p.Width; x++) { int i = y * s1 + x * 4;
      if (Math.Abs(a[i] - c[i]) > tol || Math.Abs(a[i + 1] - c[i + 1]) > tol || Math.Abs(a[i + 2] - c[i + 2]) > tol) {
        n++; if (x < l) l = x; if (x > r) r = x; if (y < t) t = y; if (y > bt) bt = y; } }
    return n == 0 ? "" : l + "," + t + "," + (r - l + 1) + "," + (bt - t + 1) + "," + n;
  }
  // The colors along a line of the picture, as "r,g,b" each.
  public static string[] Line(Bitmap b, int x, int y, int dx, int dy, int count) {
    var o = new string[count];
    for (int k = 0; k < count; k++) { var c = b.GetPixel(x + k * dx, y + k * dy); o[k] = c.R + "," + c.G + "," + c.B; }
    return o;
  }
  // How many different colors the picture has (a window not drawn yet has one or two).
  public static int Colors(Bitmap b) {
    int stride; var a = Bytes(b, out stride); var seen = new System.Collections.Generic.Dictionary<int, bool>();
    for (int y = 0; y < b.Height; y += 3) for (int x = 0; x < b.Width; x += 3) { int i = y * stride + x * 4; seen[a[i] | (a[i + 1] << 8) | (a[i + 2] << 16)] = true; if (seen.Count > 64) return seen.Count; }
    return seen.Count;
  }
}
"@

# ---- the report ----------------------------------------------------------
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  keyboard = [ordered]@{}
  text = [ordered]@{}
  scaling = [ordered]@{}
  memory = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
function Log($text) { $line = "{0:HH:mm:ss} {1}" -f (Get-Date), $text; Write-Host $line; Add-Content (Join-Path $out "proofs.log") $line -Encoding utf8 }
function Note($text) { [void]$report.notes.Add($text); Log "note: $text" }
# One check: a proof letter, an id, what it shows, pass or fail or not-run, and the evidence in words.
function Check($proof, $id, $title, $result, $evidence) {
  [void]$report.checks.Add([ordered]@{ proof = $proof; id = $id; title = $title; result = $result; evidence = "$evidence" })
  Log ("{0,-7} {1} {2}: {3}" -f $result.ToUpper(), $proof, $title, $evidence)
}
function Verdict([bool]$ok) { if ($ok) { "pass" } else { "fail" } }
# Runs one check's body; a body that throws is a failed check, not a stopped run.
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

# ---- keys ------------------------------------------------------------------
# PowerShell's variable names have no case and a function sees its callers'
# variables: no function below may use a parameter or a local named like one
# of the script's own ($KEYS, $WINDOW_TITLE, $report, $out, $work).
$KEYS = @{ Tab = 0x09; Enter = 0x0D; Shift = 0x10; Ctrl = 0x11; Alt = 0x12; Space = 0x20; End = 0x23; Home = 0x24
  Left = 0x25; Up = 0x26; Right = 0x27; Down = 0x28; Delete = 0x2E; Back = 0x08; A = 0x41; C = 0x43; V = 0x56; Y = 0x59; Z = 0x5A }
function Key-Down($vk) { [K]::Key([uint16]$vk, $false); Start-Sleep -Milliseconds 25 }
function Key-Up($vk) { [K]::Key([uint16]$vk, $true); Start-Sleep -Milliseconds 25 }
# A key, with the modifiers held: Press Tab, Press Right Shift, Press C Ctrl.
function Press($name, [string[]]$mods = @(), [int]$times = 1) {
  for ($t = 0; $t -lt $times; $t++) {
    foreach ($m in $mods) { Key-Down $KEYS[$m] }
    Key-Down $KEYS[$name]; Key-Up $KEYS[$name]
    $rev = @($mods); [array]::Reverse($rev)
    foreach ($m in $rev) { Key-Up $KEYS[$m] }
    Start-Sleep -Milliseconds 110
  }
}
# Types text as key presses of the active layout (Shift held for capitals).
function Type-Keys([string]$text) {
  foreach ($ch in $text.ToCharArray()) {
    $scan = [K]::VkKeyScan($ch)
    if ($scan -eq -1) { throw "no key types '$ch' on this layout" }
    $code = $scan -band 0xFF; $shift = (($scan -shr 8) -band 1) -eq 1
    if ($shift) { Key-Down $KEYS.Shift }
    Key-Down $code; Key-Up $code
    if ($shift) { Key-Up $KEYS.Shift }
    Start-Sleep -Milliseconds 15
  }
  Start-Sleep -Milliseconds 200
}
function Click-At([int]$x, [int]$y, [int]$times = 1) {
  [K]::MouseTo($x, $y); Start-Sleep -Milliseconds 80
  for ($t = 0; $t -lt $times; $t++) { [K]::MouseButton($true); Start-Sleep -Milliseconds 30; [K]::MouseButton($false); Start-Sleep -Milliseconds 60 }
  Start-Sleep -Milliseconds 200
}
function Clipboard-Text { for ($i = 0; $i -lt 10; $i++) { try { return [Windows.Forms.Clipboard]::GetText() } catch { Start-Sleep -Milliseconds 100 } }; "" }
function Clipboard-Set([string]$text) { for ($i = 0; $i -lt 10; $i++) { try { [Windows.Forms.Clipboard]::SetText($text); return } catch { Start-Sleep -Milliseconds 100 } } }
function Clipboard-Clear { for ($i = 0; $i -lt 10; $i++) { try { [Windows.Forms.Clipboard]::Clear(); return } catch { Start-Sleep -Milliseconds 100 } } }

# ---- the shell ---------------------------------------------------------------
$script:proc = $null
$script:runIndex = 0
function Start-Shell([string]$name, [string]$scale = "", [string[]]$more = @()) {
  $script:runIndex++
  $script:dataDir = Join-Path $work ("data-{0}-{1}" -f $script:runIndex, $name)
  $psi = New-Object Diagnostics.ProcessStartInfo $exePath
  $psi.UseShellExecute = $false
  $all = @("--no-dialog", "--proof-screen", "--data-dir", $script:dataDir, "--exit-after-ms", "900000") + $more
  $psi.Arguments = ($all | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join " "
  if ($scale) { $psi.EnvironmentVariables["SLINT_SCALE_FACTOR"] = $scale } else { $psi.EnvironmentVariables.Remove("SLINT_SCALE_FACTOR") }
  $script:proc = [Diagnostics.Process]::Start($psi)
  Log "started the shell ($name, scale '$scale', pid $($script:proc.Id)): $($psi.Arguments)"
}
function Second-Launch([string[]]$more) {
  $psi = New-Object Diagnostics.ProcessStartInfo $exePath
  $psi.UseShellExecute = $false
  $psi.Arguments = (@("--no-dialog", "--proof-screen", "--data-dir", $script:dataDir) + $more | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join " "
  $p = [Diagnostics.Process]::Start($psi)
  if (-not $p.WaitForExit(20000)) { $p.Kill(); throw "the second launch did not hand over within 20 s" }
}
function Stop-Shell {
  if ($script:proc -and -not $script:proc.HasExited) {
    $script:proc.Kill(); [void]$script:proc.WaitForExit(10000)
  }
  $logs = Join-Path $script:dataDir "logs"
  if (Test-Path $logs) {
    $dest = Join-Path $out ("logs\" + (Split-Path -Leaf $script:dataDir)); New-Item -ItemType Directory -Force $dest | Out-Null
    Copy-Item (Join-Path $logs "*.log") $dest -ErrorAction SilentlyContinue
  }
  $script:proc = $null
}
function Hwnd { [W]::Find([uint32]$script:proc.Id, $WINDOW_TITLE) }
function Window-Shown { $h = Hwnd; $h -ne [IntPtr]::Zero -and [W]::IsWindowVisible($h) }
function Wait-Window {
  Wait-Until "the proof window" { if ($script:proc.HasExited) { throw "the shell exited with $($script:proc.ExitCode)" }; if (Window-Shown) { Hwnd } } 60
}
# The window's client area on the screen: left, top, width, height.
function Client($h) {
  $r = New-Object W+RECT; [void][W]::GetClientRect($h, [ref]$r)
  $p = New-Object W+POINT; [void][W]::ClientToScreen($h, [ref]$p)
  [ordered]@{ x = $p.X; y = $p.Y; w = $r.R - $r.L; h = $r.B - $r.T }
}
# Puts the window at the screen's top left, in front, with the keyboard focus.
function Bring-Front($h) {
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 200
  for ($i = 0; $i -lt 5; $i++) {
    if ([W]::GetForegroundWindow() -eq $h) { return $true }
    # A tap of Alt lets this process hand the foreground on.
    Key-Down $KEYS.Alt; Key-Up $KEYS.Alt
    [void][W]::SetForegroundWindow($h); Start-Sleep -Milliseconds 300
    if ([W]::GetForegroundWindow() -eq $h) { return $true }
    # As a person would: a click on the title bar.
    $r = New-Object W+RECT; [void][W]::GetWindowRect($h, [ref]$r)
    Click-At ($r.L + 160) ($r.T + 14)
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

# ---- UI Automation -----------------------------------------------------------
$UIA = [Windows.Automation.AutomationElement]
$Desc = [Windows.Automation.TreeScope]::Descendants
function Root($h) { $UIA::FromHandle($h) }
function Type-Name($e) { $e.Current.ControlType.ProgrammaticName.Replace("ControlType.", "") }
function Patterns($e) { @($e.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName.Replace("PatternIdentifiers.Pattern", "") }) }
# What UI Automation says about one element.
function Describe($e) {
  if (-not $e) { return [ordered]@{ name = ""; type = "(none)" } }
  try {
    $c = $e.Current; $r = $c.BoundingRectangle
    $d = [ordered]@{
      name = $c.Name; type = (Type-Name $e); said = $c.LocalizedControlType
      focusable = $c.IsKeyboardFocusable; focused = $c.HasKeyboardFocus; enabled = $c.IsEnabled
      # In the control view: what a screen reader moves through.
      control = $c.IsControlElement; content = $c.IsContentElement
      patterns = @(Patterns $e)
      rect = @([int][math]::Round($r.X), [int][math]::Round($r.Y), [int][math]::Round($r.Width), [int][math]::Round($r.Height))
    }
    $p = $null
    if ($e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { $d.toggle = "$($p.Current.ToggleState)" }
    if ($e.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref]$p)) { $d.selected = $p.Current.IsSelected }
    if ($e.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$p)) { $v = $p.Current.Value; if ($v.Length -gt 80) { $v = $v.Substring(0, 80) + "..." }; $d.value = $v }
    $d
  } catch { [ordered]@{ name = ""; type = "(went away)" } }
}
function All-Els($h) { @((Root $h).FindAll($Desc, [Windows.Automation.Condition]::TrueCondition)) }
function Find-El($h, [string]$name, [string]$type) {
  foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -eq $name -and (Type-Name $e) -eq $type) { return $e } } catch {} }
  $null
}
function Find-Like($h, [string]$pattern, [string]$type) {
  @(foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -match $pattern -and (Type-Name $e) -eq $type) { $e } } catch {} })
}
function Focused-El { try { $UIA::FocusedElement } catch { $null } }
function Focused { Start-Sleep -Milliseconds 180; Describe (Focused-El) }
function Short($d) { "$($d.type) '$($d.name -replace '^(.{0,44}).*$', '$1')'" }
function Dump-Tree($h, $name) {
  $lines = foreach ($e in (All-Els $h)) {
    $d = Describe $e
    "{0} | '{1}' | said as: {2} | patterns: {3} | focusable: {4} | control view: {5} | {6}" -f $d.type, $d.name, $d.said, ($d.patterns -join ","), $d.focusable, $d.control, ($d.rect -join ",")
  }
  Set-Content (Join-Path $out "tree-$name.txt") $lines -Encoding utf8
}
# Waits until the window's thread takes a message again (WM_NULL, sent):
# while it is busy, UI Automation gets no answer to the window's WM_GETOBJECT
# and falls back to Windows' own provider for the bare window, which has
# none of Slint's elements. Gives the milliseconds it waited: the thread
# was busy for at least that long (each try waits up to 250 ms). A window
# that is gone fails at once (SendMessageTimeout then returns at once too).
function Wait-Responsive($h, [int]$seconds = 60) {
  $sw = [Diagnostics.Stopwatch]::StartNew(); $r = [IntPtr]::Zero
  while ([W]::SendMessageTimeout($h, 0x0000, [IntPtr]::Zero, [IntPtr]::Zero, 0, 250, [ref]$r) -eq [IntPtr]::Zero) {
    if (-not [W]::IsWindow($h)) { throw "the window is gone (it closed or the shell exited)" }
    if ($sw.Elapsed.TotalSeconds -gt $seconds) { throw "the window's thread took no message for $seconds s" }
  }
  [int]$sw.ElapsedMilliseconds
}
# The editor's text, as UI Automation gives it.
function Editor-El($h) { Find-El $h "Transcript" "Edit" }
function Editor-Text($h) {
  Start-Sleep -Milliseconds 220
  [void](Wait-Responsive $h)
  $e = Editor-El $h; if (-not $e) { throw "UI Automation has no edit named Transcript" }
  $p = $null
  if ($e.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$p)) { return $p.Current.Value }
  if ($e.TryGetCurrentPattern([Windows.Automation.TextPattern]::Pattern, [ref]$p)) { return $p.DocumentRange.GetText(-1) }
  throw "the editor gives UI Automation neither a value nor text"
}
# The text UI Automation says is selected in the editor, or $null when it does not say.
function Editor-Selection($h) {
  $e = Editor-El $h; $p = $null
  if ($e -and $e.TryGetCurrentPattern([Windows.Automation.TextPattern]::Pattern, [ref]$p)) {
    try { $s = $p.GetSelection(); if ($s.Length -gt 0) { return $s[0].GetText(-1) } } catch {}
  }
  $null
}
function Rect-Of($e) { $r = $e.Current.BoundingRectangle; [ordered]@{ x = [int][math]::Round($r.X); y = [int][math]::Round($r.Y); w = [int][math]::Round($r.Width); h = [int][math]::Round($r.Height) } }
function Status-Text($h) { $t = Find-Like $h "^(Opened |Nothing opened)" "Text" | Select-Object -First 1; if ($t) { $t.Current.Name } else { "" } }
function Rows($h) { Find-Like $h "^Dictation \d+," "ListItem" }

# ---- memory ------------------------------------------------------------------
function Private-WorkingSet([int]$id) {
  # Task Manager's "Memory" column. The counter's instance name differs by Windows version.
  $name = (Get-Process -Id $id).ProcessName
  foreach ($path in @("\Process V2($name`:$id)\Working Set - Private")) {
    try { return (Get-Counter -Counter $path -ErrorAction Stop).CounterSamples[0].CookedValue } catch {}
  }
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
  $wins = [W]::Windows([uint32]$id)
  $m = [ordered]@{
    point = $point
    privateWorkingSetMb = if ($ws.Count) { [math]::Round((& $median $ws) / 1MB, 2) } else { $null }
    privateBytesMb = [math]::Round((& $median $pb) / 1MB, 2)
    workingSetMb = [math]::Round($p.WorkingSet64 / 1MB, 2)
    threads = $p.Threads.Count
    handles = $p.HandleCount
    topLevelWindows = $wins.Count
    visibleWindows = @($wins | Where-Object { $_.EndsWith("|1") }).Count
    proofWindowExists = ([W]::Find([uint32]$id, $WINDOW_TITLE) -ne [IntPtr]::Zero)
  }
  Log "memory, ${point}: $($m.privateWorkingSetMb) MB private working set, $($m.privateBytesMb) MB private bytes (commit), $($m.workingSetMb) MB working set, proof window exists: $($m.proofWindowExists)"
  $m
}

# =============================================================================
try {
  # ---- the machine -----------------------------------------------------------
  $os = Get-CimInstance Win32_OperatingSystem
  $report.machine.os = "$($os.Caption) $($os.Version)"
  $report.machine.started = $started.ToString("s")
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null; Start-Sleep -Seconds 2 } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
  $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $report.machine.screen = "$($screen.Width)x$($screen.Height)"
  $report.machine.monitors = [Windows.Forms.Screen]::AllScreens.Count
  $report.machine.fonts = [ordered]@{
    segoeUiVariable = (Test-Path "$env:WINDIR\Fonts\SegUIVar.ttf")
    segoeUi = (Test-Path "$env:WINDIR\Fonts\segoeui.ttf")
    consolas = (Test-Path "$env:WINDIR\Fonts\consola.ttf")
  }
  $report.machine.keyboardLayout = "{0:x8}" -f ([W]::GetKeyboardLayout(0).ToInt64() -band 0xffffffff)
  Log "machine: $($report.machine.os), screen $($report.machine.screen), $($report.machine.monitors) monitor(s), fonts $($report.machine.fonts | ConvertTo-Json -Compress)"

  # =========================== B: keyboard ====================================
  Start-Shell "keyboard"
  $h = Wait-Window
  Start-Sleep -Seconds 2
  $front = Bring-Front $h
  $report.keyboard.windowInFront = $front
  if (-not $front) { Note "the proof window could not be made the foreground window; key checks will fail" }
  Dump-Tree $h "start"
  [void](Shot-Client $h "keyboard-start")

  Try-Check "B" "roles" "Roles and names in the UI Automation tree" {
    $want = @(
      @("Transcripts", "List", "the list"),
      @("Search transcripts", "Edit", "the search field"),
      @("Notes only", "Button", "the switch"),
      @("Clear search", "Button", "the button"),
      @("Transcript", "Edit", "the editor"),
      @("History", "Text", "the heading")
    )
    $found = New-Object System.Collections.ArrayList; $missing = @()
    foreach ($w in $want) {
      $e = Find-El $h $w[0] $w[1]
      if ($e) { $d = Describe $e; $d.part = $w[2]; [void]$found.Add($d) } else { $missing += "$($w[2]) ($($w[1]) '$($w[0])')" }
    }
    $rows = Rows $h
    $rowSample = if ($rows.Count) { Describe $rows[0] } else { $null }
    $report.keyboard.parts = $found
    $report.keyboard.rowsInTree = $rows.Count
    $report.keyboard.firstRow = $rowSample
    $switch = $found | Where-Object { $_.part -eq "the switch" }
    $switchOk = $switch -and ($switch.patterns -contains "Toggle")
    # Everything in the tree, and how much of it has no name.
    $every = @(All-Els $h | ForEach-Object { Describe $_ })
    $unnamed = @($every | Where-Object { -not $_.name })
    $unnamedControl = @($unnamed | Where-Object { $_.control })
    $report.keyboard.tree = [ordered]@{ elements = $every.Count; unnamed = $unnamed.Count; unnamedInControlView = $unnamedControl.Count; unnamedSaidAs = @($unnamed | ForEach-Object { $_.said } | Select-Object -Unique) }
    # A nameless element in the control view is one a screen reader stops on and cannot say.
    $ok = ($missing.Count -eq 0) -and ($rows.Count -ge 4) -and $switchOk -and ($unnamedControl.Count -eq 0)
    $nameless = if ($unnamed.Count) { "$($unnamed.Count) of the tree's $($every.Count) elements have no name (said as '$(@($unnamed | ForEach-Object { $_.said } | Select-Object -Unique) -join "', '")'), $($unnamedControl.Count) of them in the control view a screen reader walks" } else { "every one of the tree's $($every.Count) elements has a name" }
    $said = ($found | ForEach-Object { "$($_.part): $($_.said) '$($_.name)'" }) -join "; "
    Check "B" "roles" "Roles and names in the UI Automation tree" (Verdict $ok) "$said; $($rows.Count) rows in the tree as list items (only the rows in view are in the tree), the first '$($rowSample.name)' (said as '$($rowSample.said)', patterns $($rowSample.patterns -join ','))$(if ($missing.Count) { '; MISSING: ' + ($missing -join ', ') })$(if (-not $switchOk) { '; the switch has no Toggle pattern' }). Also: $nameless; and before it has the focus the switch reports that it cannot take it (focusable: $($switch.focusable)), though Tab reaches it"
  }

  # The Tab order from nothing focused: every stop UI Automation reports.
  $stops = New-Object System.Collections.ArrayList
  Try-Check "B" "tab-order" "Tab order of the window" {
    for ($i = 0; $i -lt 6; $i++) { Press Tab; $f = Focused; [void]$stops.Add($f) }
    $report.keyboard.tabStops = $stops
    $names = @($stops | ForEach-Object { Short $_ })
    $expected = @("Edit 'Search transcripts'", "Button 'Notes only'", "Button 'Clear search'", "ListItem", "Edit 'Transcript'", "Edit 'Search transcripts'")
    $ok = $true
    for ($i = 0; $i -lt $expected.Count; $i++) { if (-not $names[$i].StartsWith($expected[$i])) { $ok = $false } }
    Check "B" "tab-order" "Tab order of the window" (Verdict $ok) ("six Tab presses stopped on: " + ($names -join " -> "))
  }

  Try-Check "B" "tab-reaches-list" "Tab reaches the list" {
    # From the search field (where the walk above ended): three more Tabs.
    Press Tab -times 3
    $f = Focused
    $report.keyboard.listStop = $f
    $ok = $f.type -eq "ListItem" -and $f.name -match "^Dictation 1,"
    Check "B" "tab-reaches-list" "Tab reaches the list" (Verdict $ok) "after Tab from the button, UI Automation's focused element is $(Short $f), said as '$($f.said)', has keyboard focus: $($f.focused), focusable: $($f.focusable)"
  }

  Try-Check "B" "focus-visible" "The focused row shows a focus ring" {
    $row = (Rows $h | Where-Object { $_.Current.Name -match "^Dictation 1," } | Select-Object -First 1)
    $r = Rect-Of $row
    $with = [Px]::Grab($r.x - 3, $r.y - 3, $r.w + 6, $r.h + 6)
    $with.Save((Join-Path $out "focus-row-focused.png"), [Drawing.Imaging.ImageFormat]::Png)
    Press Down
    $without = [Px]::Grab($r.x - 3, $r.y - 3, $r.w + 6, $r.h + 6)
    $without.Save((Join-Path $out "focus-row-unfocused.png"), [Drawing.Imaging.ImageFormat]::Png)
    $box = [Px]::DiffBox($with, $without, 40)
    $whiteWith = [Px]::CountNear($with, 255, 255, 255, 10); $whiteWithout = [Px]::CountNear($without, 255, 255, 255, 10)
    $ok = $false; $said = "no pixel differs between the row focused and not focused"
    if ($box) {
      $b = $box.Split(","); $bw = [int]$b[2]; $bh = [int]$b[3]
      $ringPixels = $whiteWith - $whiteWithout
      # A 2 px ring around the row: about twice its outline, in the ring's white.
      $ok = ($bw -ge 0.95 * $r.w) -and ($bh -ge 0.95 * $r.h) -and ($ringPixels -ge 1.5 * ($r.w + $r.h))
      $said = "the row is $($r.w)x$($r.h); focused against not focused, the pixels that differ span $($bw)x$($bh) (the row's whole outline) and $ringPixels more pixels are the ring's white (a 2 px ring is about $([int](4 * ($r.w + $r.h))))"
    }
    $report.keyboard.focusRing = [ordered]@{ row = $r; diffBox = $box; whiteFocused = $whiteWith; whiteUnfocused = $whiteWithout }
    $with.Dispose(); $without.Dispose()
    Check "B" "focus-visible" "The focused row shows a focus ring" (Verdict $ok) $said
    Press Up
  }

  Try-Check "B" "arrows" "Arrow keys, Home and End move between rows" {
    $seen = New-Object System.Collections.ArrayList
    $steps = @(@("Down", 2), @("Down", 3), @("Down", 4), @("Up", 3), @("End", 24), @("Home", 1), @("Down", 2))
    $ok = $true
    foreach ($s in $steps) {
      Press $s[0]; $f = Focused
      $got = if ($f.name -match "^Dictation (\d+),") { [int]$Matches[1] } else { 0 }
      [void]$seen.Add("$($s[0]): row $got")
      if ($f.type -ne "ListItem" -or $got -ne $s[1]) { $ok = $false; [void]$seen.Add("(expected row $($s[1]), got $(Short $f))") }
    }
    $report.keyboard.arrowWalk = $seen
    Check "B" "arrows" "Arrow keys, Home and End move between rows" (Verdict $ok) ("focused element after each key, from row 1: " + ($seen -join ", "))
  }

  Try-Check "B" "scrolls-into-view" "A row reached by keyboard scrolls into view" {
    Press End; Start-Sleep -Milliseconds 900
    $f = Focused; $list = Rect-Of (Find-El $h "Transcripts" "List")
    $r = $f.rect
    $inside = ($r[1] -ge $list.y - 1) -and (($r[1] + $r[3]) -le ($list.y + $list.h + 1)) -and $r[3] -gt 10
    [void](Shot-Client $h "keyboard-end-row")
    Check "B" "scrolls-into-view" "A row reached by keyboard scrolls into view" (Verdict ($inside -and $f.name -match "^Dictation 24,")) "after End the focused element is $(Short $f) at y $($r[1]) to $($r[1] + $r[3]); the list spans y $($list.y) to $($list.y + $list.h)"
    Press Home; Start-Sleep -Milliseconds 900; Press Down
  }

  Try-Check "B" "enter-activates" "Enter opens the focused row" {
    $before = Status-Text $h
    Press Enter; Start-Sleep -Milliseconds 300
    $after = Status-Text $h; $text = Editor-Text $h; $f = Focused
    $ok = ($before -eq "Nothing opened") -and ($after -eq "Opened 2 of 24: Dictation 2") -and $text.StartsWith("Remember to book the dentist") -and ($f.type -eq "ListItem")
    $report.keyboard.afterEnter = [ordered]@{ statusBefore = $before; statusAfter = $after; editor = $text; focus = $f }
    Check "B" "enter-activates" "Enter opens the focused row" (Verdict $ok) "the status line went from '$before' to '$after', the editor holds '$($text.Substring(0, [math]::Min(40, $text.Length)))...', and the focus stayed on $(Short $f) (selected: $($f.selected))"
  }

  Try-Check "B" "space-activates" "Space opens the focused row" {
    Press Down; Press Space; Start-Sleep -Milliseconds 300
    $after = Status-Text $h
    Check "B" "space-activates" "Space opens the focused row" (Verdict ($after -eq "Opened 3 of 24: Dictation 3")) "after Down and Space the status line reads '$after'"
  }

  Try-Check "B" "tab-leaves-list" "Tab leaves the list in one step" {
    Press Tab; $f = Focused
    Press Tab Shift; $back = Focused
    $ok = ($f.type -eq "Edit" -and $f.name -eq "Transcript") -and ($back.type -eq "ListItem" -and $back.name -match "^Dictation 3,")
    Check "B" "tab-leaves-list" "Tab leaves the list in one step" (Verdict $ok) "one Tab from row 3 moved the focus to $(Short $f); Shift+Tab moved it back to $(Short $back)"
  }

  Try-Check "B" "switch-by-keyboard" "The switch turns with Space and reports its state" {
    Press Tab Shift -times 2; $f = Focused
    Press Space; $on = Focused; $rowsOn = (Rows $h).Count
    Press Space; $off = Focused
    $ok = ($f.name -eq "Notes only") -and ($on.toggle -eq "On") -and ($off.toggle -eq "Off")
    Check "B" "switch-by-keyboard" "The switch turns with Space and reports its state" (Verdict $ok) "Shift+Tab twice from the list reached $(Short $f) (state $($f.toggle)); Space made it '$($on.toggle)' ($rowsOn rows in the tree, notes only), Space again '$($off.toggle)'"
  }

  Try-Check "B" "search-by-keyboard" "Typing in the search field filters the list" {
    Press Tab Shift; $f = Focused
    Type-Keys "dentist"; Start-Sleep -Milliseconds 300
    $rows = Rows $h; $names = @($rows | ForEach-Object { ($_.Current.Name -split ",")[0] })
    [void](Shot-Client $h "keyboard-search")
    Press Tab -times 2; $button = Focused; Press Space; Start-Sleep -Milliseconds 300
    $all = (Rows $h).Count
    $ok = ($f.name -eq "Search transcripts") -and ($names.Count -eq 2) -and ($button.name -eq "Clear search") -and ($all -ge 4)
    Check "B" "search-by-keyboard" "Typing in the search field filters the list" (Verdict $ok) "typed 'dentist' into $(Short $f): the tree's rows became $($names -join ' and '); Tab twice reached $(Short $button), and Space on it brought back $all rows in view"
  }
  Dump-Tree $h "after-keyboard"

  # =========================== C: text entry ==================================
  # In the same window. The editor is reached by keyboard: from the button,
  # Tab to the list and Tab again.
  $sel = [ordered]@{}
  Try-Check "C" "type" "Typing with real key events" {
    Press Tab -times 2; $f = Focused
    if ($f.name -ne "Transcript") { throw "the editor was not reached by Tab (focus on $(Short $f))" }
    Press A Ctrl; Press Delete
    $empty = Editor-Text $h
    Type-Keys "The quick brown fox"
    $text = Editor-Text $h
    $report.text.afterTyping = $text
    Check "C" "type" "Typing with real key events" (Verdict ($empty -eq "" -and $text -ceq "The quick brown fox")) "Ctrl+A and Delete emptied the editor ('$empty'); 19 key presses, Shift held for the capital, gave '$text'"
  }

  Try-Check "C" "shift-arrows" "Selecting with Shift and the arrow keys" {
    Press Home Ctrl; Press Right Shift -times 3
    $said = Editor-Selection $h
    Clipboard-Clear; Press C Ctrl; Start-Sleep -Milliseconds 250; $clip = Clipboard-Text
    Press Right; Press End Shift; Clipboard-Clear; Press C Ctrl; Start-Sleep -Milliseconds 250; $rest = Clipboard-Text
    $sel.shiftRight = $clip; $sel.shiftEnd = $rest; $sel.uiaSelection = $said
    $ok = ($clip -ceq "The") -and ($rest -ceq " quick brown fox")
    Check "C" "shift-arrows" "Selecting with Shift and the arrow keys" (Verdict $ok) "Ctrl+Home, Shift+Right three times, Ctrl+C put '$clip' on the clipboard (UI Automation's selection: $(if ($null -eq $said) { 'not exposed' } else { "'$said'" })); Right, Shift+End, Ctrl+C put '$rest'"
  }

  Try-Check "C" "select-all-copy" "Ctrl+A and copy through the clipboard" {
    Clipboard-Clear; Press A Ctrl; Press C Ctrl; Start-Sleep -Milliseconds 250; $clip = Clipboard-Text
    Check "C" "select-all-copy" "Ctrl+A and copy through the clipboard" (Verdict ($clip -ceq "The quick brown fox")) "Ctrl+A then Ctrl+C put '$clip' on the Windows clipboard"
  }

  Try-Check "C" "selection-drawn" "The selection is drawn" {
    $e = Rect-Of (Editor-El $h)
    Press A Ctrl; Start-Sleep -Milliseconds 250
    $withSel = [Px]::Grab($e.x, $e.y, $e.w, $e.h); $withSel.Save((Join-Path $out "editor-selection.png"), [Drawing.Imaging.ImageFormat]::Png)
    Press End Ctrl; Start-Sleep -Milliseconds 250
    $noSel = [Px]::Grab($e.x, $e.y, $e.w, $e.h); $noSel.Save((Join-Path $out "editor-no-selection.png"), [Drawing.Imaging.ImageFormat]::Png)
    # The kit's selection color on dark themes (Theme.selection, #0237a4).
    $blue = [Px]::CountNear($withSel, 2, 55, 164, 12); $blueAfter = [Px]::CountNear($noSel, 2, 55, 164, 12)
    $withSel.Dispose(); $noSel.Dispose()
    $report.text.selectionPixels = [ordered]@{ selected = $blue; notSelected = $blueAfter }
    Check "C" "selection-drawn" "The selection is drawn" (Verdict ($blue -gt 400 -and $blueAfter -lt 20)) "with everything selected $blue pixels of the editor are the selection blue (#0237a4); after Ctrl+End, $blueAfter"
  }

  Try-Check "C" "caret-drawn" "The caret is drawn and blinks" {
    $e = Rect-Of (Editor-El $h)
    Press End Ctrl; Start-Sleep -Milliseconds 200
    $first = [Px]::Grab($e.x, $e.y, $e.w, $e.h)
    $l = [int]::MaxValue; $t = [int]::MaxValue; $r = -1; $b = -1; $changedFrames = 0; $saved = $false
    for ($i = 0; $i -lt 24; $i++) {
      Start-Sleep -Milliseconds 110
      $frame = [Px]::Grab($e.x, $e.y, $e.w, $e.h)
      $box = [Px]::DiffBox($first, $frame, 40)
      if ($box) {
        $changedFrames++
        $p = $box.Split(","); $bl = [int]$p[0]; $bt = [int]$p[1]
        $l = [math]::Min($l, $bl); $t = [math]::Min($t, $bt); $r = [math]::Max($r, $bl + [int]$p[2] - 1); $b = [math]::Max($b, $bt + [int]$p[3] - 1)
        if (-not $saved) { $frame.Save((Join-Path $out "editor-caret-b.png"), [Drawing.Imaging.ImageFormat]::Png); $saved = $true }
      }
      $frame.Dispose()
    }
    $first.Save((Join-Path $out "editor-caret-a.png"), [Drawing.Imaging.ImageFormat]::Png); $first.Dispose()
    if ($r -lt 0) { Check "C" "caret-drawn" "The caret is drawn and blinks" "fail" "24 pictures of the focused editor over 2.6 s are all the same: no caret appears or it does not blink"; return }
    $w = $r - $l + 1; $hh = $b - $t + 1
    $report.text.caret = [ordered]@{ x = $l; y = $t; width = $w; height = $hh; framesThatDiffer = $changedFrames }
    Check "C" "caret-drawn" "The caret is drawn and blinks" (Verdict ($w -le 3 -and $hh -ge 8)) "over 24 pictures in 2.6 s the only pixels that change are a bar $w px wide and $hh px tall at $l,$t of the editor, in $changedFrames of the pictures: a blinking caret after the last letter"
  }

  Try-Check "C" "paste" "Paste from the clipboard" {
    Clipboard-Set "PASTED "; Press Home Ctrl; Press V Ctrl
    $text = Editor-Text $h; $report.text.afterPaste = $text
    Check "C" "paste" "Paste from the clipboard" (Verdict ($text -ceq "PASTED The quick brown fox")) "with 'PASTED ' put on the clipboard by the script, Ctrl+Home and Ctrl+V gave '$text'"
  }

  Try-Check "C" "undo" "Undo and redo" {
    Press Z Ctrl; $undone = Editor-Text $h
    Press Y Ctrl; $redone = Editor-Text $h
    Press Z Ctrl; $again = Editor-Text $h
    $report.text.undo = [ordered]@{ afterUndo = $undone; afterRedo = $redone; afterSecondUndo = $again }
    $undoOk = $undone -ceq "The quick brown fox"
    $redoOk = $redone -ceq "PASTED The quick brown fox"
    Check "C" "undo" "Undo and redo" (Verdict ($undoOk -and $redoOk -and ($again -ceq "The quick brown fox"))) "Ctrl+Z after the paste gave '$undone'; Ctrl+Y gave '$redone'$(if (-not $redoOk) { ' (Ctrl+Y did not redo)' }); Ctrl+Z again gave '$again'"
  }

  Try-Check "C" "word-move" "Moving and selecting by word" {
    Press A Ctrl; Press Delete; Type-Keys "The quick brown fox"
    Press Home Ctrl; Press Right Ctrl -times 2; Type-Keys "X"
    $text = Editor-Text $h
    Press Z Ctrl
    Press Home Ctrl; Press Right Ctrl; Press Right @("Ctrl", "Shift"); Clipboard-Clear; Press C Ctrl; Start-Sleep -Milliseconds 250; $word = Clipboard-Text
    Press End Ctrl; Press Left Ctrl; Type-Keys "Y"; $left = Editor-Text $h; Press Z Ctrl
    $report.text.wordMove = [ordered]@{ afterCtrlRightTwiceAndX = $text; ctrlShiftRightCopied = $word; afterCtrlLeftAndY = $left }
    # Windows puts the caret at the start of the next word; some toolkits stop at the end of the word.
    $windowsWay = $text -ceq "The quick Xbrown fox"
    $endWay = $text -ceq "The quickX brown fox"
    $leftOk = $left -ceq "The quick brown Yfox"
    $ok = ($windowsWay -or $endWay) -and $leftOk -and ($word.Trim() -ceq "quick")
    $how = if ($windowsWay) { "the caret went to the start of the third word, as Windows' own fields do" } elseif ($endWay) { "the caret stopped at the END of the second word; Windows' own fields stop at the start of the next" } else { "the caret did not move by word" }
    Check "C" "word-move" "Moving and selecting by word" (Verdict $ok) "Ctrl+Home, Ctrl+Right twice, X gave '$text' ($how); Ctrl+Right then Ctrl+Shift+Right copied '$word'; Ctrl+End, Ctrl+Left, Y gave '$left'"
  }

  Try-Check "C" "enter-new-line" "Enter starts a new line" {
    Press End Ctrl; Press Enter; Type-Keys "second line"
    $text = Editor-Text $h
    $lines = @($text -split "`r?`n")
    $report.text.afterEnter = $text
    Check "C" "enter-new-line" "Enter starts a new line" (Verdict ($lines.Count -eq 2 -and $lines[1] -ceq "second line")) "Ctrl+End, Enter, then typing gave $($lines.Count) lines: '$($lines -join "' / '")'"
  }

  Try-Check "C" "mouse-select" "Double-click selects a word" {
    $e = Rect-Of (Editor-El $h)
    # Inside "quick" on the first line (the element is the text itself, so
    # its corner is the first letter's).
    Click-At ($e.x + 40) ($e.y + 9) 2
    Clipboard-Clear; Press C Ctrl; Start-Sleep -Milliseconds 250; $clip = Clipboard-Text
    $report.text.doubleClickCopied = $clip
    Check "C" "mouse-select" "Double-click selects a word" (Verdict ($clip.Trim() -cmatch "^(The|quick)$")) "a real double-click on the first line's second word, then Ctrl+C, put '$clip' on the clipboard"
  }

  Try-Check "C" "non-ascii" "Characters outside ASCII arrive" {
    Press A Ctrl; Press Delete
    $want = "caf$([char]0x00E9) na$([char]0x00EF)ve $([char]0x4F60)$([char]0x597D)"
    foreach ($ch in $want.ToCharArray()) { [K]::Unicode($ch); Start-Sleep -Milliseconds 20 }
    # The first Chinese characters are the first the shell has no font of
    # its own for (a fallback font, found and read then). Of 64 runs this
    # check took 1.1 to 1.4 s in 58, 1.7 to 3.0 s in 5 and 18.8 s in one
    # (run 49161106266), while every other check took its usual time; the
    # window takes no message meanwhile, and UI Automation then reads the
    # bare window without the editor. Read the editor once its thread
    # answers, until every character has arrived or a minute has passed.
    # Each read can itself wait up to a minute for the thread, so the worst
    # case before the verdict is about 120 s. How long the window stayed
    # frozen is reported on a line of its own below, apart from the verdict.
    $sw = [Diagnostics.Stopwatch]::StartNew(); $busy = 0; $reads = 0; $text = ""
    while ($true) {
      $busy = [math]::Max($busy, (Wait-Responsive $h)); $reads++
      $e = Editor-El $h; $p = $null
      if ($e -and $e.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$p)) { $text = $p.Current.Value }
      if ($text -ceq $want -or $sw.Elapsed.TotalSeconds -gt 60) { break }
      Start-Sleep -Milliseconds 150
    }
    $report.text.nonAscii = $text
    $report.text.nonAsciiWait = [ordered]@{ ms = [int]$sw.ElapsedMilliseconds; longestBusyMs = $busy; reads = $reads }
    [void](Shot-Client $h "text-non-ascii")
    Check "C" "non-ascii" "Characters outside ASCII arrive" (Verdict ($text -ceq $want)) "the characters of 'cafe naive' with accents and two Chinese characters, sent as Unicode key events (not through an input method), read back as '$text' after $($sw.ElapsedMilliseconds) ms and $reads reads (the window's thread was busy for at least $busy ms at its longest); whether their glyphs are drawn is in text-non-ascii.png"
    # The freeze itself, reported apart from the verdict: a window that
    # stops answering for seconds while it takes a fallback font is worth
    # seeing even when the characters arrive.
    $frozen = if ($busy -gt 3000) { "FROZE" } else { "ok" }
    $report.text.nonAsciiFreeze = [ordered]@{ result = $frozen; longestBusyMs = $busy }
    Note "non-ASCII input: $frozen, the window's thread was busy for at least $busy ms at its longest (flagged over 3000 ms)"
  }

  Try-Check "C" "dead-keys" "Dead keys compose an accented letter" {
    # US-International: the apostrophe key is a dead key, and then e gives e-acute.
    $hkl = [W]::LoadKeyboardLayout("00020409", 1)
    [void][W]::PostMessage($h, 0x0050, [IntPtr]::Zero, $hkl)
    Start-Sleep -Milliseconds 600
    [uint32]$tid = 0; $threadId = [W]::GetWindowThreadProcessId($h, [ref]$tid)
    $active = [W]::GetKeyboardLayout($threadId)
    if ($active -ne $hkl) {
      Check "C" "dead-keys" "Dead keys compose an accented letter" "not-run" ("the window's thread did not take the US-International layout (asked for {0:x}, it has {1:x}), so no dead key exists to press" -f $hkl.ToInt64(), $active.ToInt64())
      return
    }
    Press A Ctrl; Press Delete
    # Scan codes: 0x28 is the apostrophe key, 0x12 is E, 0x1E is A.
    [K]::Scan(0x28, $false); [K]::Scan(0x28, $true); Start-Sleep -Milliseconds 60
    [K]::Scan(0x12, $false); [K]::Scan(0x12, $true); Start-Sleep -Milliseconds 60
    [K]::Scan(0x28, $false); [K]::Scan(0x28, $true); Start-Sleep -Milliseconds 60
    [K]::Scan(0x1E, $false); [K]::Scan(0x1E, $true); Start-Sleep -Milliseconds 300
    $text = Editor-Text $h
    $report.text.deadKeys = $text
    # Back to the layout the runner started with.
    $us = [W]::LoadKeyboardLayout("00000409", 1); [void][W]::PostMessage($h, 0x0050, [IntPtr]::Zero, $us); Start-Sleep -Milliseconds 400
    $want = "$([char]0x00E9)$([char]0x00E1)"
    Check "C" "dead-keys" "Dead keys compose an accented letter" (Verdict ($text -ceq $want)) "on the US-International layout, the apostrophe key then E, and the apostrophe key then A, typed as key positions, gave '$text' (expected e-acute and a-acute)"
  }
  Dump-Tree $h "after-text"
  Stop-Shell

  # =========================== D: scaling =====================================
  $scales = @(@("100", "1"), @("125", "1.25"), @("150", "1.5"), @("200", "2"))
  $byScale = [ordered]@{}
  foreach ($s in $scales) {
    $pct = $s[0]; $factor = [double]$s[1]
    Try-Check "D" "scale-$pct" "The window at $pct%" {
      Start-Shell "scale-$pct" $s[1]
      $h = Wait-Window; Start-Sleep -Seconds 2
      [void](Bring-Front $h)
      # A row opened and the list focused, so the picture has text in every part and a focus ring.
      Press Tab -times 4; Press Down; Press Enter; Start-Sleep -Milliseconds 500
      $c = Client $h
      $bmp = Shot-Client $h "scale-$pct"
      $label = (Find-Like $h "^Scale \d+%$" "Text" | Select-Object -First 1)
      $labelText = if ($label) { $label.Current.Name } else { "" }
      $parts = [ordered]@{}
      foreach ($p in @(@("History", "Text"), @("Search transcripts", "Edit"), @("Notes only", "Button"), @("Clear search", "Button"), @("Transcripts", "List"), @("Transcript", "Edit"))) {
        $e = Find-El $h $p[0] $p[1]
        if ($e) { $r = Rect-Of $e; $parts["$($p[1]) $($p[0])"] = @(($r.x - $c.x), ($r.y - $c.y), $r.w, $r.h) }
      }
      $i = 0
      foreach ($row in (Rows $h | Select-Object -First 3)) { $i++; $r = Rect-Of $row; $parts["Row $i"] = @(($r.x - $c.x), ($r.y - $c.y), $r.w, $r.h) }
      # The 1 px border of the list's panel: the colors across its left edge and down across its top edge.
      $list = $parts["List Transcripts"]
      $across = @(); $down = @()
      if ($list) {
        $across = [Px]::Line($bmp, [math]::Max(0, $list[0] - 4), $list[1] + [int]($list[3] / 2), 1, 0, 10)
        $down = [Px]::Line($bmp, $list[0] + [int]($list[2] / 2), [math]::Max(0, $list[1] - 4), 0, 1, 10)
      }
      $edge = {
        param($colors)
        if ($colors.Count -eq 0) { return [ordered]@{ width = 0; colors = @(); crisp = $false } }
        $rgb = @($colors | ForEach-Object { ,@($_.Split(",") | ForEach-Object { [int]$_ }) })
        $far = { param($a, $b) ([math]::Abs($a[0] - $b[0]) -gt 3) -or ([math]::Abs($a[1] - $b[1]) -gt 3) -or ([math]::Abs($a[2] - $b[2]) -gt 3) }
        $outside = $rgb[0]; $inside = $rgb[$rgb.Count - 1]
        $line = @($rgb | Where-Object { (& $far $_ $outside) -and (& $far $_ $inside) })
        $distinct = @($line | ForEach-Object { $_ -join "," } | Select-Object -Unique)
        [ordered]@{ width = $line.Count; colors = $distinct; crisp = ($line.Count -ge 1 -and $distinct.Count -eq 1) }
      }
      $left = & $edge $across; $top = & $edge $down
      $aware = [W]::GetAwarenessFromDpiAwarenessContext([W]::GetWindowDpiAwarenessContext($h))
      $v2 = [W]::PerMonitorV2($h)
      $byScale[$pct] = [ordered]@{
        client = @($c.w, $c.h); label = $labelText; parts = $parts
        borderLeft = $left; borderTop = $top; borderLeftScan = $across; borderTopScan = $down
        dpiAwareness = $aware; perMonitorV2 = $v2; windowDpi = [W]::GetDpiForWindow($h)
      }
      $bmp.Dispose()
      $wantW = [int][math]::Round($BASE_W * $factor); $wantH = [int][math]::Round($BASE_H * $factor)
      $sizeOk = ([math]::Abs($c.w - $wantW) -le 1) -and ([math]::Abs($c.h - $wantH) -le 1)
      # Nothing clipped: every part lies inside the client area.
      $outsideParts = @($parts.Keys | Where-Object { $r = $parts[$_]; $r[0] -lt 0 -or $r[1] -lt 0 -or ($r[0] + $r[2]) -gt $c.w -or ($r[1] + $r[3]) -gt $c.h })
      $ok = $sizeOk -and ($labelText -eq "Scale $pct%") -and ($outsideParts.Count -eq 0) -and ($parts.Count -ge 9)
      Check "D" "scale-$pct" "The window at $pct%" (Verdict $ok) "client area $($c.w)x$($c.h) (expected $($wantW)x$($wantH)); the window says '$labelText'; $($parts.Count) parts measured, $($outsideParts.Count) outside the client area$(if ($outsideParts.Count) { ' (' + ($outsideParts -join ', ') + ')' }); the list's 1 px border is $($left.width) device px wide on the left ($(if ($left.crisp) { 'one flat color' } else { 'colors ' + ($left.colors -join ' / ') })) and $($top.width) on top ($(if ($top.crisp) { 'one flat color' } else { 'colors ' + ($top.colors -join ' / ') }))"
      Stop-Shell
    }
    if ($script:proc) { Stop-Shell }
  }
  $report.scaling.byScale = $byScale

  Try-Check "D" "layout-scales" "The layout is the same at every scale" {
    $base = $byScale["100"]
    if (-not $base) { throw "no 100% measurement" }
    $worst = 0.0; $worstWhat = ""; $compared = 0
    foreach ($s in $scales) {
      $pct = $s[0]; $factor = [double]$s[1]; $m = $byScale[$pct]
      if (-not $m -or $pct -eq "100") { continue }
      foreach ($name in $base.parts.Keys) {
        if (-not $m.parts.Contains($name)) { $worst = 999; $worstWhat = "$name is missing at $pct%"; continue }
        for ($k = 0; $k -lt 4; $k++) {
          $compared++
          # In logical pixels: what the part's edge is at this scale, against 100%.
          $off = [math]::Abs($m.parts[$name][$k] / $factor - $base.parts[$name][$k])
          if ($off -gt $worst) { $worst = $off; $worstWhat = "$name at $pct% (" + @("left", "top", "width", "height")[$k] + ")" }
        }
      }
    }
    $report.scaling.worstLayoutOffLogicalPx = [math]::Round($worst, 2)
    # Texts are measured in their own font size at each scale, so a label's width may differ by a pixel or two.
    Check "D" "layout-scales" "The layout is the same at every scale" (Verdict ($worst -le 2.0)) "$compared edges of $($base.parts.Count) parts at 125, 150 and 200% against 100%, in logical pixels: the largest difference is $([math]::Round($worst, 2)) px ($worstWhat)"
  }

  Try-Check "D" "dpi-awareness" "The process is per-monitor DPI aware" {
    $m = $byScale["100"]
    $ok = $m -and $m.perMonitorV2
    Check "D" "dpi-awareness" "The process is per-monitor DPI aware" (Verdict $ok) "GetWindowDpiAwarenessContext of the proof window: awareness $($m.dpiAwareness) (2 is per monitor), per-monitor V2: $($m.perMonitorV2); the window's DPI on this runner is $($m.windowDpi)"
  }

  # A change of scale while the window is open: what Windows sends when a
  # window lands on a monitor with another scale (WM_DPICHANGED), sent by the
  # shell to its own window on request. A runner has one monitor, so this is
  # the message without the move.
  Try-Check "D" "scale-change" "A change of scale while the window is open" {
    Start-Shell "scale-change"
    $h = Wait-Window; Start-Sleep -Seconds 2
    [void](Bring-Front $h)
    Press Tab -times 4; Press Down; Press Enter; Start-Sleep -Milliseconds 400
    $steps = New-Object System.Collections.ArrayList; $ok = $true
    foreach ($step in @(@(120, "125"), @(144, "150"), @(192, "200"), @(96, "100"))) {
      [IO.File]::WriteAllText((Join-Path $script:dataDir "proof-dpi.txt"), "$($step[0])")
      $want = "Scale $($step[1])%"
      $arrived = $true
      try { [void](Wait-Until $want { Find-Like $h ("^" + [regex]::Escape($want) + '$') "Text" | Select-Object -First 1 } 12) } catch { $arrived = $false }
      Start-Sleep -Milliseconds 700
      $c = Client $h
      $bmp = Shot-Client $h "scale-change-$($step[1])"; $bmp.Dispose()
      $static = $byScale[$step[1]]
      $list = Find-El $h "Transcripts" "List"; $lr = if ($list) { Rect-Of $list } else { $null }
      $sameSize = $static -and ([math]::Abs($c.w - $static.client[0]) -le 1) -and ([math]::Abs($c.h - $static.client[1]) -le 1)
      $sameList = $static -and $lr -and $static.parts["List Transcripts"] -and ([math]::Abs(($lr.x - $c.x) - $static.parts["List Transcripts"][0]) -le 1) -and ([math]::Abs($lr.w - $static.parts["List Transcripts"][2]) -le 1) -and ([math]::Abs($lr.h - $static.parts["List Transcripts"][3]) -le 1)
      $f = Focused
      [void]$steps.Add([ordered]@{ dpi = $step[0]; scale = $step[1]; arrived = $arrived; client = @($c.w, $c.h); sameSizeAsStartedAtThatScale = [bool]$sameSize; sameListRect = [bool]$sameList; focus = (Short $f) })
      if (-not ($arrived -and $sameSize -and $sameList)) { $ok = $false }
    }
    $report.scaling.change = $steps
    $said = ($steps | ForEach-Object { "to $($_.scale)%: $(if ($_.arrived) { 'the window re-laid out' } else { 'NO CHANGE' }), client $($_.client -join 'x'), same size as a window started at that scale: $($_.sameSizeAsStartedAtThatScale), same list box: $($_.sameListRect)" }) -join "; "
    Check "D" "scale-change" "A change of scale while the window is open" (Verdict $ok) "$said. The keyboard focus stayed on $($steps[$steps.Count - 1].focus)"
    Stop-Shell
  }
  if ($script:proc) { Stop-Shell }

  # =========================== M: memory ======================================
  Try-Check "M" "memory" "Memory with the window never opened, open and closed" {
    # Started as a sign-in launch does: the engine runs and no window exists.
    Start-Shell "memory" "" @("--minimized")
    Start-Sleep -Seconds 15
    if ($script:proc.HasExited) { throw "the shell exited with $($script:proc.ExitCode)" }
    $points = New-Object System.Collections.ArrayList
    [void]$points.Add((Sample "idle, window never opened (15 s after start)"))
    for ($cycle = 1; $cycle -le 3; $cycle++) {
      Second-Launch @("show")
      $h = Wait-Window; Start-Sleep -Seconds 1
      [void](Bring-Front $h)
      Press Tab -times 4; Press Down -times 5; Press Enter; Start-Sleep -Seconds 3
      [void]$points.Add((Sample "window open, cycle $cycle"))
      # Closed as the title bar's X closes it.
      [void][W]::PostMessage($h, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
      [void](Wait-Until "the window to close" { -not (Window-Shown) } 15)
      Start-Sleep -Seconds 5
      [void]$points.Add((Sample "window closed, cycle $cycle (5 s after closing)"))
    }
    Start-Sleep -Seconds 20
    [void]$points.Add((Sample "idle, 25 s after the last close"))
    $report.memory.points = $points
    $idle = $points[0]; $open = $points[1]; $closed = $points[2]; $last = $points[$points.Count - 1]
    $destroyed = -not $closed.proofWindowExists
    $report.memory.summary = [ordered]@{
      idlePrivateWorkingSetMb = $idle.privateWorkingSetMb; idlePrivateBytesMb = $idle.privateBytesMb
      openPrivateWorkingSetMb = $open.privateWorkingSetMb; openPrivateBytesMb = $open.privateBytesMb
      closedPrivateWorkingSetMb = $closed.privateWorkingSetMb; closedPrivateBytesMb = $closed.privateBytesMb
      finalPrivateWorkingSetMb = $last.privateWorkingSetMb; finalPrivateBytesMb = $last.privateBytesMb
      windowDestroyedOnClose = $destroyed
    }
    Check "M" "memory" "Memory with the window never opened, open and closed" (Verdict ($destroyed -and $null -ne $idle.privateWorkingSetMb)) "private working set (Task Manager's Memory column) / private bytes (commit), in MB: never opened $($idle.privateWorkingSetMb) / $($idle.privateBytesMb); open $($open.privateWorkingSetMb) / $($open.privateBytesMb); closed $($closed.privateWorkingSetMb) / $($closed.privateBytesMb); after three open and close cycles and 25 s idle $($last.privateWorkingSetMb) / $($last.privateBytesMb). The window is destroyed on close: $destroyed"
    Stop-Shell
  }
  if ($script:proc) { Stop-Shell }
}
catch {
  Note "the run stopped: $($_.Exception.Message) at $($_.InvocationInfo.PositionMessage)"
  $report.stopped = "$($_.Exception.Message)"
  try { if ($script:proc) { Stop-Shell } } catch {}
}
finally {
  Save-Report
}

$failed = @($report.checks | Where-Object { $_.result -eq "fail" })
$notRun = @($report.checks | Where-Object { $_.result -eq "not-run" })
Log "$($report.checks.Count) checks: $(@($report.checks | Where-Object { $_.result -eq 'pass' }).Count) passed, $($failed.Count) failed, $($notRun.Count) not run"
foreach ($f in $failed) { Log "FAILED $($f.proof) $($f.id): $($f.evidence)" }
if ($report.stopped) { Log "the run stopped early: $($report.stopped)"; if (-not $ReportOnly) { exit 1 } }
if ($failed.Count -and -not $ReportOnly) { exit 1 }
exit 0
