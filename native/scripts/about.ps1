# The Stage 4 proofs of the native About page (docs/NATIVE-PHASE3.md), on a
# hosted Windows runner: the release exe's real window on the fixture About
# engine (`--frame-proof`: the bundled changelog, today's fixture version
# 0.8.0, a diagnostics report that reads nothing, a clipboard and a browser
# that only take notes, every command written to about-calls.txt), driven
# with real keys and mouse (SendInput) and read back through UI Automation
# and the screen.
#
#   A  every behavior of today's page: the four tabs by mouse and by the
#      arrow keys, Copy diagnostics (Copied, and back after 2.5 s) and its
#      error line, Open General and Setup's three buttons, the release list
#      (the running version marked, scrolled by keys and by the wheel),
#      Releases on GitHub, the "What's new" line landing on the release
#      notes, and the Slint attribution (native only), by keyboard and by
#      mouse;
#   K  every control reached by Tab in today's order and every control
#      named for a screen reader;
#   M  memory: never opened, About open on each tab, after leaving it, after
#      closing the window.
#
# With -Look it draws the page on each tab beside today's (-Today\about,
# from native/gallery/web/frame-capture.mjs) in Midnight and Daylight
# instead, and measures how far they differ, box by box (the Slint
# attribution, which today's page has not, left out).
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\about.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out about-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "about-out",
  [switch]$Look,
  [string]$Today = "",
  [string]$Scale = "1",
  [int]$Width = 1120,
  [int]$Height = 760,
  # With -Look: the native page's exact boxes (tests/about_pictures.rs with
  # SCRIBE_ABOUT_PICTURES and SCRIBE_ABOUT_FONT=system).
  [string]$NativeGeometry = "",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "about.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-about-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "about.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

$RELEASES = "https://github.com/n8watkins/scribe/releases"
$SLINT = "https://slint.dev"

# ---- the page ------------------------------------------------------------------
function Calls { $f = Join-Path $script:dataDir "about-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Count-Calls([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
function Heard([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the About engine to hear '$call' $count times" { (Count-Calls $call) -ge $count } 10); $true } catch { $false }
}
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Tab-Of($h, [string]$name) { Find-El $h $name "TabItem" }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# About opened fresh (another page first), on `tab`.
function Fresh-About($h, [string]$tab = "App details") {
  Open-Page $h "Home"
  Open-Page $h "About"
  if ($tab -ne "App details") { Click-El (Tab-Of $h $tab); Start-Sleep -Milliseconds 400 }
  Mouse-Away
}
# What the window itself says (`focus-report`, not UI Automation): the open
# page and Slint's focused element as "x,y,w,h item <i> of component <p>
# visible <b>". UI Automation can keep reporting a page that went (Slint
# issue #13670), so pages opened are read from here.
function Slint-State {
  $f = Join-Path $script:dataDir "focus-report.txt"
  if (Test-Path $f) { Remove-Item $f }
  Request "focus-report"
  $lines = try { Wait-Until "the focus report" { if (Test-Path $f) { @(Get-Content $f) } } 5 } catch { @() }
  $s = [ordered]@{ page = ""; focus = ""; win32 = ""; winit = ""; slint = "" }
  foreach ($l in $lines) { if ($l -match '^(page|focus|win32|winit|slint): (.*)$') { $s[$Matches[1]] = $Matches[2] } }
  $s
}
# Windows' own view of the app's input thread: the window with the keyboard
# focus, the active one, and the thread's flags (GUI_INMENUMODE 0x4 and
# GUI_SYSTEMMENUMODE 0x8 mean a menu loop takes the keys).
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class AboutGui {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential)] public struct GUITHREADINFO {
    public int cbSize; public uint flags; public IntPtr hwndActive; public IntPtr hwndFocus; public IntPtr hwndCapture;
    public IntPtr hwndMenuOwner; public IntPtr hwndMoveSize; public IntPtr hwndCaret; public RECT rcCaret;
  }
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", SetLastError=true)] public static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);
  public static string Of(IntPtr h) {
    uint pid; uint thread = GetWindowThreadProcessId(h, out pid);
    return Thread(thread);
  }
  // Thread 0 is the foreground thread, whatever it is.
  public static string Thread(uint thread) {
    GUITHREADINFO g = new GUITHREADINFO(); g.cbSize = Marshal.SizeOf(typeof(GUITHREADINFO));
    if (!GetGUIThreadInfo(thread, ref g)) { return "unread (" + Marshal.GetLastWin32Error() + ")"; }
    return "focus " + g.hwndFocus + ", active " + g.hwndActive + ", capture " + g.hwndCapture + ", menu owner " + g.hwndMenuOwner + ", flags 0x" + g.flags.ToString("x");
  }

  // One key down or up as the proof kit's [K]::Key sends it (SendInput, the
  // virtual key and its scan code, the extended flag for the arrows and
  // their block), saying what SendInput gave back instead of throwing.
  [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] struct U { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public U u; }
  [DllImport("user32.dll", SetLastError=true)] static extern uint SendInput(uint n, INPUT[] inputs, int size);
  [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint mapType);
  static bool Ext(ushort vk) { return (vk >= 0x21 && vk <= 0x28) || vk == 0x2D || vk == 0x2E; }
  public static string Send(ushort vk, bool up) {
    var i = new INPUT(); i.type = 1; i.u.ki.wVk = vk; i.u.ki.wScan = (ushort)MapVirtualKey(vk, 0);
    i.u.ki.dwFlags = (up ? 2u : 0u) | (Ext(vk) ? 1u : 0u);
    uint n = SendInput(1, new[] { i }, Marshal.SizeOf(typeof(INPUT)));
    int err = Marshal.GetLastWin32Error();
    return (up ? "up " : "down ") + "sent " + n + (n == 1 ? "" : " (error " + err + ")");
  }

  // The keys the system thinks are down now, of Enter, Tab, Alt, Ctrl,
  // Shift and the two Windows keys.
  [DllImport("user32.dll")] static extern short GetAsyncKeyState(int vk);
  public static string Down() {
    var names = new[] { "Enter", "Tab", "Alt", "Ctrl", "Shift", "LWin", "RWin" };
    var keys = new[] { 0x0D, 0x09, 0x12, 0x11, 0x10, 0x5B, 0x5C };
    var held = new System.Collections.Generic.List<string>();
    for (int k = 0; k < keys.Length; k++) { if ((GetAsyncKeyState(keys[k]) & 0x8000) != 0) held.Add(names[k]); }
    return held.Count == 0 ? "none" : string.Join("+", held);
  }

  // Whether the system's key state has this key down now.
  public static bool IsDown(ushort vk) { return (GetAsyncKeyState(vk) & 0x8000) != 0; }

  // Windows' keyboard accessibility settings, which act on keys before any
  // application: FilterKeys (FKF_FILTERKEYSON 0x1; with a wait time it
  // ignores presses shorter than it, with a bounce time a key pressed again
  // too soon), StickyKeys (SKF_STICKYKEYSON 0x1) and ToggleKeys
  // (TKF_TOGGLEKEYSON 0x1).
  [StructLayout(LayoutKind.Sequential)] public struct FILTERKEYS { public uint cbSize, dwFlags, iWaitMSec, iDelayMSec, iRepeatMSec, iBounceMSec; }
  [StructLayout(LayoutKind.Sequential)] public struct FLAGSONLY { public uint cbSize, dwFlags; }
  [DllImport("user32.dll", SetLastError=true)] static extern bool SystemParametersInfo(uint action, uint param, ref FILTERKEYS fk, uint winIni);
  [DllImport("user32.dll", SetLastError=true)] static extern bool SystemParametersInfo(uint action, uint param, ref FLAGSONLY f, uint winIni);
  static FILTERKEYS Filter() { var f = new FILTERKEYS(); f.cbSize = (uint)Marshal.SizeOf(typeof(FILTERKEYS)); SystemParametersInfo(0x0032, f.cbSize, ref f, 0); return f; }
  static uint Flags(uint action) { var f = new FLAGSONLY(); f.cbSize = (uint)Marshal.SizeOf(typeof(FLAGSONLY)); SystemParametersInfo(action, f.cbSize, ref f, 0); return f.dwFlags; }
  public static bool FilterKeysOn() { return (Filter().dwFlags & 1u) != 0; }
  public static string Access() {
    var f = Filter();
    return "FilterKeys flags 0x" + f.dwFlags.ToString("x") + " (on " + ((f.dwFlags & 1u) != 0) + ", wait " + f.iWaitMSec + " ms, bounce " + f.iBounceMSec + " ms), StickyKeys flags 0x" + Flags(0x003A).ToString("x") + ", ToggleKeys flags 0x" + Flags(0x0034).ToString("x");
  }
  // FilterKeys switched off for this session only (not saved), and the
  // settings it had, to put back.
  static FILTERKEYS saved; static bool switched;
  public static bool FilterKeysOff() {
    var f = Filter();
    if ((f.dwFlags & 1u) == 0) return false;
    if (!switched) { saved = f; switched = true; }
    f.dwFlags &= ~1u;
    return SystemParametersInfo(0x0033, f.cbSize, ref f, 0);
  }
  public static string PutBack() {
    if (!switched) return "nothing to put back";
    var f = saved; switched = false;
    return "FilterKeys put back (flags 0x" + f.dwFlags.ToString("x") + "): " + SystemParametersInfo(0x0033, f.cbSize, ref f, 0);
  }
}
"@
# Runs 48197068257 to 48334536859: from the second Setup visit on, keys
# the proof sent never reached the app for a while, though clicks did.
# In run 48334536859 SendInput took each one (1 sent), the system's key
# state showed it down, FilterKeys, StickyKeys and ToggleKeys were off,
# the app was the foreground window with the keyboard focus, no process
# came or went, yet the app's own UI thread keyboard hook (WH_KEYBOARD,
# called as the thread takes a key from its queue) never saw it, until
# the check ended; the next check's keys worked. So a key here is only
# counted as pressed when that hook counts it: a press the app does not
# get is released, and once the key reads up and 300 ms have passed it
# is sent again, for up to 8 s (the Setup check then tries its steps
# back, see there). Real input through
# SendInput every time, as `Press` sends it (down, 25 ms, up, 120 ms
# after); never a posted key. The first dropped press of the run is held
# 1.5 s instead, to see whether a long press gets through where a short
# one does not (FilterKeys' wait). Each try records whether the system's
# key state showed the key down. Gives what happened: `took`, `dropped`
# and `said` for the evidence.
$script:lastKeyAt = $null
$script:droppedPresses = 0
$script:longPressTried = $false
$script:filterKeysSaid = @()
# The key-downs the app's UI thread hook has counted (`focus-report`).
function Hook-Down { $w = (Slint-State).win32; if ($w -match '^hook (\d+) down') { [int]$Matches[1] } else { -1 } }
function Verified-Press([string]$name) {
  $vk = [uint16]$KEYS[$name]
  $since = if ($script:lastKeyAt) { "$([int]((Get-Date) - $script:lastKeyAt).TotalMilliseconds) ms after the last key" } else { "the first key" }
  $before = "$since; keys down $([AboutGui]::Down()); foreground $([W]::GetForegroundWindow()), its thread $([AboutGui]::Thread(0)); $([AboutGui]::Access())"
  $first = Get-Date
  $end = $first.AddSeconds(8)
  $dropped = 0; $tries = @(); $took = $false
  while ($true) {
    $hookBefore = Hook-Down
    $long = $dropped -gt 0 -and -not $script:longPressTried
    if ($long) { $script:longPressTried = $true }
    $d = [AboutGui]::Send($vk, $false)
    $at = -1
    if ($long) {
      $w = [Diagnostics.Stopwatch]::StartNew()
      while ($w.ElapsedMilliseconds -lt 1500) { if ($at -lt 0 -and [AboutGui]::IsDown($vk)) { $at = $w.ElapsedMilliseconds }; Start-Sleep -Milliseconds 20 }
      $sys = $at -ge 0
    } else {
      Start-Sleep -Milliseconds 25
      $sys = [AboutGui]::IsDown($vk)
    }
    $u = [AboutGui]::Send($vk, $true)
    $script:lastKeyAt = Get-Date
    $hookAfter = $hookBefore
    $took = try { [bool](Wait-Until "the app's hook to count $name" { $script:hookNow = Hook-Down; $hookBefore -ge 0 -and $script:hookNow -gt $hookBefore } 2) } catch { $false }
    if ($took) { $hookAfter = $script:hookNow }
    $tries += "$d, $(if ($long) { 'held 1.5 s, system ' + $(if ($sys) { "down after $at ms" } else { 'never down' }) } elseif ($sys) { 'system down' } else { 'system not down' }), $u, app hook $hookBefore -> $(if ($took) { $hookAfter } else { 'none' })"
    if ($took) { break }
    $dropped++
    # FilterKeys on now would explain it: off for the run, put back at the end.
    if ([AboutGui]::FilterKeysOn()) { $script:filterKeysSaid += "FilterKeys was on at a dropped $name ($([AboutGui]::Access())); switched off: $([AboutGui]::FilterKeysOff())" }
    if ((Get-Date) -gt $end) { break }
    try { [void](Wait-Until "$name to read up" { -not [AboutGui]::IsDown($vk) } 2) } catch {}
    Start-Sleep -Milliseconds 300
  }
  Start-Sleep -Milliseconds 120
  $script:droppedPresses += $dropped
  $span = [int]((Get-Date) - $first).TotalMilliseconds
  [ordered]@{ took = $took; dropped = $dropped; said = "$name ($before; $($tries -join ' / '); $(if ($took) { "reached the app after $dropped dropped, $span ms after the first try" } else { "none of $($dropped) presses reached the app in 8 s" }))" }
}
# The names of the processes running, for a diff between two moments.
function Process-Names { @(Get-Process | ForEach-Object { $_.ProcessName } | Sort-Object -Unique) }
# The winit key-press count in the window's report.
function Winit-Pressed { $w = (Slint-State).winit; if ($w -match '^(\d+) pressed') { [int]$Matches[1] } else { -1 } }
# The window's focus and the key presses winit delivered and Slint's root
# key handler saw, and Windows' view of the input thread, as one line for
# the evidence.
function Keys-State {
  $s = Slint-State
  $win = if ($script:aboutHwnd) { [AboutGui]::Of($script:aboutHwnd) } else { "unread" }
  "Slint focus $($s.focus); app thread $($s.win32); winit $($s.winit); Slint keys $($s.slint); Windows $win"
}
# Waits up to 5 s for the window to say `want` is open; the page it says.
function Opened-Page([string]$want) {
  try { [void](Wait-Until "the $want page" { (Slint-State).page -eq $want } 5) } catch {}
  (Slint-State).page
}
function Seen([string]$what, [scriptblock]$test) { try { [bool](Wait-Until $what $test 5) } catch { $false } }
# The release items in view, by their accessible names (a release scrolled
# out of view is not in the tree).
function Releases-Shown($h) { @(foreach ($e in (Find-All $h "ListItem")) { try { $n = $e.Current.Name; if ($n -match '^\d+\.\d+\.\d+') { $n } } catch {} }) }

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "about"
  $h = Wait-Window; Start-Sleep -Seconds 3
  [void](Bring-Front $h)
  # Windows' keyboard accessibility settings as the run starts; FilterKeys
  # on would make the runner ignore short key presses, so it is switched
  # off for the run (not saved) and put back at the end, said in the
  # Setup check's evidence.
  $access = [AboutGui]::Access()
  Log "keyboard settings at the start: $access"
  if ([AboutGui]::FilterKeysOn()) { $script:filterKeysSaid += "FilterKeys was on at the start ($access); switched off: $([AboutGui]::FilterKeysOff())" }
  Fresh-About $h

  Try-Check "A" "details" "App details shows the version, the four blocks and the attribution" {
    Dump-Tree $h "about-details"
    $ok = (Has-Text $h "v0.8.0") -and (Find-El $h "Version" "Group") -and (Find-El $h "Updates" "Group") -and (Find-El $h "Privacy" "Group") -and (Find-El $h "Diagnostics" "Group") -and (Has-Text $h "Local-first") -and (Btn $h "Made with Slint")
    Check "A" "details" "App details shows the version, the four blocks and the attribution" (Verdict $ok) "v0.8.0: $(Has-Text $h 'v0.8.0'); the blocks and Local-first found: $ok; the attribution: $([bool](Btn $h 'Made with Slint'))"
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "ListItem", "List", "Tab") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check "K" "names" "Every control has a name a screen reader reads" (Verdict ($nameless.Count -eq 0)) "$(if ($nameless.Count) { 'nameless: ' + ($nameless -join '; ') } else { 'none nameless' })"
  }

  Try-Check "K" "tab-order" "Tab goes through each tab's controls in today's order, then leaves the page" {
    $orders = [ordered]@{}
    $want = [ordered]@{
      "App details" = @("Button 'Open General'", "Button 'Copy diagnostics'", "Button 'Made with Slint'")
      "Release notes" = @("List 'Release notes'", "Button 'Releases on GitHub'")
      "What Scribe does" = @()
      "Setup" = @("Button 'Open Models and language'", "Button 'Open Microphone'", "Button 'Open Hotkeys'")
    }
    $ok = $true; $links = 0; $outOfView = New-Object System.Collections.ArrayList
    foreach ($tab in $want.Keys) {
      Fresh-About $h $tab
      Click-El (Tab-Of $h $tab)
      $listBox = if ($tab -eq "Release notes") { Rect-Of (Find-El $h "Release notes" "List") } else { $null }
      $stops = New-Object System.Collections.ArrayList
      for ($i = 0; $i -lt 400; $i++) {
        Press "Tab"; $f = Focused
        if ($f.name -eq "Minimize" -or $f.type -eq "(none)" -or $PAGES -contains $f.name) { break }
        $s = Short $f
        # The release notes' links (#228's rich notes) come between the
        # list and its button; each is scrolled into the list's view.
        if ($listBox -and $s -like "Button *" -and $s -ne "Button 'Releases on GitHub'") {
          $links++
          $r = [ordered]@{ x = $f.rect[0]; y = $f.rect[1]; w = $f.rect[2]; h = $f.rect[3] }
          $inside = $r.y -ge $listBox.y - 1 -and ($r.y + $r.h) -le ($listBox.y + $listBox.h + 1)
          if (-not $inside) { [void]$outOfView.Add("$s at $($f.rect -join ',')") }
          continue
        }
        [void]$stops.Add($s)
      }
      $orders[$tab] = $stops
      if (($stops -join "|") -ne ($want[$tab] -join "|")) { $ok = $false }
    }
    $ok = $ok -and $links -gt 0 -and $outOfView.Count -eq 0
    $said = ($orders.Keys | ForEach-Object { "$_ -> $(if ($orders[$_].Count) { $orders[$_] -join ', ' } else { 'nothing on the page' })" }) -join "; "
    Check "K" "tab-order" "Tab goes through each tab's controls in today's order, then leaves the page" (Verdict $ok) "$said; the release notes' links between the list and its button: $links, out of the list's view when focused: $(if ($outOfView.Count) { $outOfView -join '; ' } else { 'none' })"
  }

  Try-Check "A" "tabs" "The tabs by mouse, and the arrow keys from the open one" {
    Fresh-About $h
    Click-El (Tab-Of $h "Setup")
    $setup = Seen "Setup's steps" { Btn $h "Open Hotkeys" }
    Press "Left"
    $features = Seen "What Scribe does" { Find-El $h "Dictate anywhere" "ListItem" }
    Press "Right"; Press "Right"
    $around = Seen "App details" { Btn $h "Copy diagnostics" }
    Shot-Client $h "about-tabs" | ForEach-Object { $_.Dispose() }
    Check "A" "tabs" "The tabs by mouse, and the arrow keys from the open one" (Verdict ($setup -and $features -and $around)) "a click on Setup showed its steps: $setup; Left showed What Scribe does: $features; Right twice went round to App details: $around"
  }

  Try-Check "A" "copy" "Copy diagnostics by mouse: Copied, the report reaches the clipboard, back after 2.5 s" {
    Fresh-About $h
    Click-El (Btn $h "Copy diagnostics")
    $copied = [bool](Wait-Until "Copied" { Btn $h "Copied" } 5)
    $heard = (Heard "diagnostics") -and (Heard "copy Scribe diagnostics | Window: native (Slint)")
    Shot-Client $h "about-copied" | ForEach-Object { $_.Dispose() }
    $back = [bool](Wait-Until "Copy diagnostics again" { Btn $h "Copy diagnostics" } 6)
    Check "A" "copy" "Copy diagnostics by mouse: Copied, the report reaches the clipboard, back after 2.5 s" (Verdict ($copied -and $heard -and $back)) "Copied shown: $copied; the engine gave the report and the clipboard got it with the shell's line: $heard; Copy diagnostics again: $back"
  }

  Try-Check "A" "copy-error" "A failed copy says why under the button, by keyboard; the next copy clears it" {
    Fresh-About $h
    Request "about-fail The log could not be read."
    Click-El (Tab-Of $h "App details"); Press "Tab"; Press "Tab"; $f = Focused
    Press "Enter"
    $said = Seen "the failed copy's line" { Has-Text $h "The log could not be read." }
    Shot-Client $h "about-error" | ForEach-Object { $_.Dispose() }
    Press "Space"
    $gone = Seen "the line to go" { -not (Has-Text $h "The log could not be read.") }
    Check "A" "copy-error" "A failed copy says why under the button, by keyboard; the next copy clears it" (Verdict ($f.name -eq "Copy diagnostics" -and $said -and $gone)) "two Tabs from the tab reached $(Short $f); Enter failed and said so: $said; Space copied again and the line went: $gone"
  }

  Try-Check "A" "open-general" "Open General by mouse and by keyboard" {
    Fresh-About $h
    Click-El (Btn $h "Open General")
    $mouse = Opened-Page "General"
    Fresh-About $h
    Click-El (Tab-Of $h "App details"); Press "Tab"; Press "Enter"
    $keys = Opened-Page "General"
    Check "A" "open-general" "Open General by mouse and by keyboard" (Verdict ($mouse -eq "General" -and $keys -eq "General")) "a click opened '$mouse'; Tab and Enter opened '$keys'"
  }

  Try-Check "A" "setup" "Setup's three buttons open their pages, by mouse and by keyboard (Tab and Enter)" {
    $said = @(); $ok = $true; $backBy = @()
    $i = 0
    $droppedBefore = $script:droppedPresses
    $procsBefore = Process-Names
    foreach ($pair in @(@("Open Models and language", "Models & language"), @("Open Microphone", "Microphone"), @("Open Hotkeys", "Hotkeys"))) {
      $i++
      Fresh-About $h "Setup"
      Click-El (Btn $h $pair[0])
      $mouse = Opened-Page $pair[1]
      Fresh-About $h "Setup"
      Click-El (Tab-Of $h "Setup")
      # Runs 48197068257 to 48334536859: from the second visit on, the
      # keys sent never reached the app (see `Verified-Press`). Each step
      # records the foreground window, what the window itself says has the
      # focus (`focus-report`), where the app counted the keys (its UI
      # thread's keyboard hook and its window), winit's and Slint's counts,
      # and Windows' keyboard accessibility settings; the processes running
      # at the second visit are compared with those before the first.
      $front = [W]::GetForegroundWindow()
      $isFront = $front -eq $h
      $script:aboutHwnd = $h
      $procs = ""
      if ($i -eq 2) {
        $now = Process-Names
        $new = @($now | Where-Object { $procsBefore -notcontains $_ })
        $gone = @($procsBefore | Where-Object { $now -notcontains $_ })
        $procs = "; processes since the first visit: new $(if ($new.Count) { $new -join ', ' } else { 'none' }), gone $(if ($gone.Count) { $gone -join ', ' } else { 'none' })"
      }
      $clicked = "UIA $(Short (Focused)), $(Keys-State)"
      # Run 48343051132: once keys stopped reaching the app they stayed
      # away for the rest of this check (84 presses over 5 minutes, each
      # down in the system's key state), yet worked again in the next
      # check, which opens About on App details and clicks a tab. So when
      # a press does not reach the app within 8 s, the visit tries these
      # steps in turn, each by mouse, and sends its Tabs and Enter again
      # after each; the evidence says which step brought the keys back.
      # The check still fails when none does.
      $steps = [ordered]@{
        "a click on the Setup tab" = { Click-El (Tab-Of $h "Setup") }
        "a click on App details, then on Setup" = { Click-El (Tab-Of $h "App details"); Start-Sleep -Milliseconds 400; Click-El (Tab-Of $h "Setup") }
        "Home, About on App details, the pointer away, then a click on Setup" = { Fresh-About $h; Click-El (Tab-Of $h "Setup") }
      }
      $stepNames = @($steps.Keys)
      $attempts = @()
      for ($a = 0; $a -le $stepNames.Count; $a++) {
        if ($a -gt 0) { & $steps[$stepNames[$a - 1]]; Start-Sleep -Milliseconds 400; $attempts += "then $($stepNames[$a - 1]):" }
        $f = $null; $path = @(); $through = $true
        for ($t = 0; $t -lt $i; $t++) {
          $press = Verified-Press "Tab"
          if (-not $press.took) { $through = $false }
          $f = Focused
          $path += "[$($press.said); UIA $(Short $f), $(Keys-State)]"
          if (-not $through) { break }
        }
        if ($through) { $enter = Verified-Press "Enter"; $through = $enter.took } else { $enter = [ordered]@{ took = $false; dropped = 0; said = "not sent: a Tab did not reach the app" } }
        $attempts += "$($path.Count) Tabs: $($path -join ' > '); Enter: $($enter.said)"
        if ($through) { if ($a -gt 0) { $backBy += "visit $i, $($stepNames[$a - 1])" }; break }
      }
      if (-not $through) {
        $ok = $false
        Shot-Client $h "about-setup-stuck-$i" | ForEach-Object { $_.Dispose() }
        Dump-Tree $h "about-setup-stuck-$i"
      }
      if ($f.name -ne $pair[0]) { $ok = $false }
      $keys = Opened-Page $pair[1]
      $afterEnter = Keys-State
      $uiaPage = Page-Title $h
      if ($mouse -ne $pair[1] -or $keys -ne $pair[1] -or -not $isFront) { $ok = $false }
      $said += "$($pair[0]): a click opened '$mouse'; the app was the foreground window: $isFront (foreground $front, app $h)$procs; after the click on Setup: $clicked; $($attempts -join ' '); Enter opened '$keys' ($afterEnter; UI Automation's title '$uiaPage', report only)"
    }
    $dropped = $script:droppedPresses - $droppedBefore
    # This script sends no Shift at all, so no Shift held 8 s (Windows'
    # shortcut for FilterKeys) can have come from it.
    $title = "Setup's three buttons open their pages, by mouse and by keyboard (Tab and Enter)$(if ($dropped -gt 0) { "; $dropped presses never reached the app and were sent again" })$(if ($backBy.Count) { "; keys back after $($backBy -join '; ')" })"
    $lead = "$dropped presses never reached the app before one did; keys back after a step: $(if ($backBy.Count) { $backBy -join '; ' } else { 'none needed or none worked' })$(if ($script:filterKeysSaid.Count) { '; ' + ($script:filterKeysSaid -join '; ') })"
    Check "A" "setup" $title (Verdict $ok) ("$lead; " + ($said -join "; "))
  }

  Try-Check "A" "releases" "Release notes: every release, the running one marked, scrolled by keys and the wheel" {
    # How long the tab takes to show the bundled changelog, from the click
    # to the window answering again (every release is built at once).
    Fresh-About $h
    $w = [Diagnostics.Stopwatch]::StartNew()
    Click-El (Tab-Of $h "Release notes")
    $answer = [W]::Answers($h, 5000)
    [void](Wait-Until "the release list" { Find-El $h "Release notes" "List" } 10)
    $openMs = $w.ElapsedMilliseconds
    $report.timings = [ordered]@{ releaseNotesOpenMs = $openMs; windowAnswerMs = $answer }
    Mouse-Away
    $first = @(Releases-Shown $h)
    $installedAtTop = @($first | Where-Object { $_ -like "*Installed*" }).Count
    Shot-Client $h "about-releases" | ForEach-Object { $_.Dispose() }
    Click-El (Tab-Of $h "Release notes"); Press "Tab"; $f = Focused
    Press "End"
    $oldest = Seen "the oldest release" { @(Releases-Shown $h | Where-Object { $_ -like "0.3.0*" }).Count -gt 0 }
    $end = @(Releases-Shown $h)
    $installed = @($end | Where-Object { $_ -like "0.8.0*Installed" }).Count -gt 0
    Press "Home"
    [void](Seen "the newest release" { @(Releases-Shown $h)[0] -eq $first[0] })
    $top = @(Releases-Shown $h)
    $list = Find-El $h "Release notes" "List"; $lc = Center $list
    [K]::MouseTo($lc[0], $lc[1]); Start-Sleep -Milliseconds 200
    for ($i = 0; $i -lt 60; $i++) { [K]::Wheel(-120); Start-Sleep -Milliseconds 20 }
    $moved = Seen "the list to move" { (@(Releases-Shown $h) -join "|") -ne ($top -join "|") }
    $wheeled = @(Releases-Shown $h)
    # 0.8.0 is far down: look for its badge on the way, page by page.
    if (-not $installed) {
      Click-El (Tab-Of $h "Release notes"); Press "Tab"; Press "Home"
      for ($i = 0; $i -lt 80 -and -not $installed; $i++) { Press "PageDown"; $installed = try { [bool](Wait-Until "0.8.0 Installed" { @(Releases-Shown $h | Where-Object { $_ -like "0.8.0*Installed" }).Count -gt 0 } 1) } catch { $false } }
    }
    $ok = $first.Count -ge 2 -and $first[0] -notlike "0.3.0*" -and $installedAtTop -eq 0 -and $f.name -eq "Release notes" -and $oldest -and $top[0] -eq $first[0] -and $moved -and $installed
    Check "A" "releases" "Release notes: every release, the running one marked, scrolled by keys and the wheel" (Verdict $ok) "first in view: $($first -join ' / '); Tab from the tab reached $(Short $f); End showed the oldest (0.3.0): $oldest; Home back to '$($top[0])'; 60 wheel notches moved the list: $moved (now from '$($wheeled[0])'); 0.8.0 marked Installed: $installed; the tab showed the list $openMs ms after the click (the window answered after $answer ms)"
  }

  Try-Check "A" "releases-link" "Releases on GitHub by mouse and by keyboard" {
    Fresh-About $h "Release notes"
    Click-El (Btn $h "Releases on GitHub"); $mouse = Heard "open $RELEASES"
    # From the tab: the list, then the notes' first link (Enter opens it,
    # through the update screens' link path, as on the "What's new" card).
    Click-El (Tab-Of $h "Release notes"); Press "Tab"; Press "Tab"; $link = Focused; Press "Enter"
    $updateCalls = Join-Path $script:dataDir "update-calls.txt"
    $linkOpened = [bool](Wait-Until "the link to open" { (Test-Path $updateCalls) -and @(Get-Content $updateCalls | Where-Object { $_ -like "open https://github.com/n8watkins/scribe/*" -and $_ -ne "open $RELEASES" }).Count -ge 1 } 10)
    # Then Tab past every link to the button.
    $f = $null
    for ($i = 0; $i -lt 400; $i++) { Press "Tab"; $f = Focused; if ($f.name -eq "Releases on GitHub" -or $f.name -eq "Minimize") { break } }
    $tabs = $i + 1
    Press "Enter"
    $keys = Heard "open $RELEASES" 2
    Check "A" "releases-link" "Releases on GitHub by mouse and by keyboard; a link in the notes opens" (Verdict ($mouse -and $keys -and $f.name -eq "Releases on GitHub" -and $linkOpened)) "a click opened the releases page: $mouse; two Tabs from the tab reached $(Short $link) and Enter opened it: $linkOpened; $tabs Tabs more reached $(Short $f) and Enter opened the releases page again: $keys"
  }

  Try-Check "A" "slint" "The Slint attribution opens slint.dev by mouse and by keyboard" {
    Fresh-About $h
    Click-El (Btn $h "Made with Slint"); $mouse = Heard "open $SLINT"
    Click-El (Tab-Of $h "App details"); Press "Tab" @() 3; $f = Focused; Press "Enter"
    $keys = Heard "open $SLINT" 2
    Check "A" "slint" "The Slint attribution opens slint.dev by mouse and by keyboard" (Verdict ($mouse -and $keys -and $f.name -eq "Made with Slint")) "a click: $mouse; three Tabs reached $(Short $f), Enter: $keys"
  }

  Try-Check "A" "whats-new" "See what changed opens About on the release notes" {
    Open-Page $h "Home"
    Request "whats-new on"
    $see = try { Wait-Until "See what changed" { Btn $h "See what changed" } 5 } catch { $null }
    Click-El $see
    $page = Opened-Page "About"
    $notes = Seen "the release list" { Find-El $h "Release notes" "List" }
    Fresh-About $h
    $details = [bool](Btn $h "Copy diagnostics")
    Check "A" "whats-new" "See what changed opens About on the release notes" (Verdict ([bool]$see -and $page -eq "About" -and $notes -and $details)) "the line's button: $([bool]$see); it opened '$page' on the release list: $notes; About from the sidebar afterwards opened App details: $details"
  }
  Stop-Shell

  # ---- memory ----
  Try-Check "M" "memory" "Memory: never opened, About on each tab, after leaving it, after closing" {
    Start-Shell "memory" "" @("--minimized")
    Start-Sleep -Seconds 12
    $m0 = Sample "window never opened (12 s after a sign-in start)"
    Second-Launch
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    $m1 = Sample "window open on Home"
    Open-Page $hm "About"; Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "About open, App details"
    Click-El (Tab-Of $hm "Release notes"); Mouse-Away; Start-Sleep -Seconds 2
    $m3 = Sample "About open, Release notes (the bundled changelog)"
    Open-Page $hm "Home"; Mouse-Away; Start-Sleep -Seconds 3
    $m4 = Sample "after leaving About (Home open)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m5 = Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4, $m5)) { [void]$report.memory.Add($m) }
    # Release notes measured 26.8 MB with only the releases in view built
    # (runs 48208640016, 48218186076) and about 292 MB with every release
    # built: at most 60 MB open, and at most 40 MB over App details.
    $notesUp = if ($m3.privateWorkingSetMb -ne $null -and $m2.privateWorkingSetMb -ne $null) { [math]::Round($m3.privateWorkingSetMb - $m2.privateWorkingSetMb, 2) } else { $null }
    $ok = $m0.privateWorkingSetMb -ne $null -and $m0.privateWorkingSetMb -le 2.6 -and -not $m5.windowExists -and $m3.windowExists -and $m3.privateWorkingSetMb -ne $null -and $m3.privateWorkingSetMb -le 60 -and $notesUp -ne $null -and $notesUp -le 40
    Check "M" "memory" "Memory: never opened, About on each tab, after leaving it, after closing" (Verdict $ok) ((($report.memory | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB (commit $($_.privateBytesMb) MB)" }) -join "; ") + "; Release notes over App details: $notesUp MB (at most 40; Release notes at most 60 MB, never opened at most 2.6 MB)")
    Stop-Shell
  }
}

# ---- the look ------------------------------------------------------------------
$LOOK_SCENES = [ordered]@{ details = "app-details"; releases = "release-notes"; features = "features"; setup = "setup" }
$CARDS = @{ details = "DetailsCard 0"; releases = "ReleasesCard 0"; features = "FeaturesCard 0"; setup = "SetupCard 0" }
$TAB_NAMES = @("App details", "Release notes", "What Scribe does", "Setup")
# Today's box and the native one for each part of a scene, as
# gallery/web/about-boxes.mjs pairs them.
function Box-Pairs([string]$scene, $g, $n) {
  $p = [ordered]@{ tabStrip = @($n.'Tabs 0', $g.tabs); card = @($n.($CARDS[$scene]), $g.card) }
  for ($i = 0; $i -lt 4; $i++) { $p["tab $($TAB_NAMES[$i])"] = @($n."$($TAB_NAMES[$i]) (Tab)", $(if ($g.tabList) { $g.tabList[$i] })) }
  if ($scene -ne "releases") { $p.lead = @($n.'Lead 0', $g.lead) }
  switch ($scene) {
    "details" {
      for ($i = 0; $i -lt @($g.blocks).Count; $i++) { $p["block $i"] = @($n."Block $i", $g.blocks[$i]) }
      $p.openGeneral = @($n.'Open General (Button)', $g.buttons[0]); $p.copyDiagnostics = @($n.'Copy diagnostics (Button)', $g.buttons[1])
    }
    "releases" {
      $p.list = @($n.'ReleaseList 0', $g.releaseList)
      for ($i = 0; $i -lt @($g.releases).Count; $i++) { $p["release $i"] = @($n."ReleaseItem $i", $g.releases[$i]) }
      $p.releasesOnGitHub = @($n.'Releases on GitHub (Button)', $g.releasesAll)
    }
    "features" { for ($i = 0; $i -lt @($g.features).Count; $i++) { $p["feature $i"] = @($n."FeatureCard $i", $g.features[$i]) } }
    "setup" {
      for ($i = 0; $i -lt @($g.steps).Count; $i++) { $p["step $i"] = @($n."Step $i", $g.steps[$i]) }
      $names = @("Open Models and language", "Open Microphone", "Open Hotkeys")
      for ($i = 0; $i -lt 3; $i++) { $p[$names[$i]] = @($n."$($names[$i]) (Button)", $g.buttons[$i]) }
    }
  }
  $p
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int]($fac * 100)
  $todayDir = Join-Path $Today "about"
  $geoFile = Join-Path $todayDir "geometry.json"
  $tg = if (Test-Path $geoFile) { Get-Content -Raw $geoFile | ConvertFrom-Json } else { $null }
  # Today's capture of the page failed (frame-capture.mjs --about writes why):
  # a failed look at every scale, with the reason, and nothing compared.
  $why = Join-Path $todayDir "capture-failed.txt"
  if (Test-Path $why) {
    $reason = (Get-Content -Raw $why)
    Check "L" "about-look-$pct" "The About page beside today's, at $pct%" "fail" "today's About page was not captured: $reason"
    Check "L" "about-boxes-$pct" "Every measured box of the four tabs within one device pixel of today's, at $pct%" "fail" "nothing compared: today's About page was not captured"
    return
  }
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
  Request "size $Width $Height"
  Request "badge off"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 600
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $toPx = { param($b) if (-not $b) { return $null }; @([int][math]::Floor($b[0] * $fac), [int][math]::Floor($b[1] * $fac), [int][math]::Ceiling($b[2] * $fac), [int][math]::Ceiling($b[3] * $fac)) }
  $pairs = New-Object System.Collections.ArrayList
  $boxes = [ordered]@{}; $worst = 0.0; $worstAt = ""; $unmeasured = @(); $excused = @()
  # Boxes each scene compares, written as the sum of its parts (a total
  # typed by hand said 10 for releases, whose parts are 11: run
  # 48238010466): the tab strip, the card and the four tabs, then details'
  # lead, four blocks and two buttons; releases' list, three releases
  # (less those excused) and its button; features' lead and six cards;
  # setup's lead, three steps and three buttons.
  $common = 1 + 1 + 4
  $BOX_COUNT = @{ details = $common + 1 + 4 + 2; releases = $common + 1 + 3 + 1; features = $common + 1 + 6; setup = $common + 1 + 3 + 3 }
  foreach ($theme in @("midnight", "daylight")) {
    Request "theme $theme"
    foreach ($scene in $LOOK_SCENES.Keys) {
      Request "page Home"; Request "page About"; Request "about-tab $($LOOK_SCENES[$scene])"
      [void](Bring-Front $h); Mouse-Away; Start-Sleep -Milliseconds 1200
      $nb = Shot-Client $h "look-$pct\native-$scene-$theme"
      $tf = Join-Path $todayDir "$scene-$theme.png"
      $pair = [ordered]@{ scene = $scene; theme = $theme; scale = $pct; native = @($nb.Width, $nb.Height) }
      if (Test-Path $tf) {
        $tb = [Drawing.Bitmap]::FromFile($tf)
        $pair.today = @($tb.Width, $tb.Height)
        $tw = $tb.Width; $th = $tb.Height
        $regions = [ordered]@{
          whole = @(0, 0, $tw, $th)
          page = @([int][math]::Round(190 * $fac), [int][math]::Round(32 * $fac), ($tw - [int][math]::Round(190 * $fac)), ($th - [int][math]::Round(32 * $fac)))
        }
        $g = if ($tg) { $tg.$scene } else { $null }
        if ($g) { foreach ($k in @("tabs", "card")) { if ($g.$k) { $regions[$k] = & $toPx $g.$k } } }
        $pair.differing = [ordered]@{}
        foreach ($k in $regions.Keys) {
          $r = $regions[$k]; if (-not $r) { continue }
          $d = [Px]::Diff($tb, $nb, $r[0], $r[1], $r[2], $r[3], 24).Split(",")
          $pair.differing[$k] = [ordered]@{ pixels = [int]$d[0]; of = [int]$d[1]; percent = if ([int]$d[1]) { [math]::Round(100.0 * [int]$d[0] / [int]$d[1], 2) } else { 0 }; maxChannelDelta = [int]$d[2] }
        }
        [Px]::SideBySide($tb, $nb, 24, (Join-Path $dir "pair-$scene-$theme.png"))
        Copy-Item $tf (Join-Path $dir "today-$scene-$theme.png")
        $tb.Dispose()
      } else { $pair.missing = "no picture of today's $scene in $theme" }
      # Box by box (Midnight): the page as Slint lays it out in the shell's
      # own font at this scale and window size (`tests/about_pictures.rs`,
      # `SCRIBE_ABOUT_FONT=system`) beside today's, in device pixels.
      $ngFile = Join-Path $NativeGeometry "$scene-geometry-$pct.json"
      if ($theme -eq "midnight" -and $g -and $NativeGeometry -and (Test-Path $ngFile)) {
        $ng = Get-Content -Raw $ngFile | ConvertFrom-Json
        $parts = Box-Pairs $scene $g $ng
        $eb = [ordered]@{}
        foreach ($k in $parts.Keys) {
          $nb2 = $parts[$k][0]; $t = $parts[$k][1]
          # The native list builds only the releases in its view; today's
          # page gives its first three whatever the list shows. A release
          # today lays out past the list's bottom is excused, with why.
          if (-not $nb2 -and $t -and $k -like "release *" -and $g.releaseList -and ($t[1] + $t[3]) -gt ($g.releaseList[1] + $g.releaseList[3])) {
            $excused += "$scene $k (today's ends past the list's bottom; the native list builds only the releases in view)"; continue
          }
          if (-not $nb2 -or -not $t) { $unmeasured += "$scene $k"; continue }
          $n = @(($nb2[0] * $fac), ($nb2[1] * $fac), (($nb2[0] + $nb2[2]) * $fac), (($nb2[1] + $nb2[3]) * $fac))
          $d = @(($t[0] * $fac), ($t[1] * $fac), (($t[0] + $t[2]) * $fac), (($t[1] + $t[3]) * $fac))
          $apart = @(0..3 | ForEach-Object { [math]::Round($n[$_] - $d[$_], 2) })
          foreach ($a in $apart) { if ([math]::Abs($a) -gt $worst) { $worst = [math]::Abs($a); $worstAt = "$scene $k" } }
          $eb[$k] = [ordered]@{ native = @($n | ForEach-Object { [math]::Round($_, 2) }); today = @($d | ForEach-Object { [math]::Round($_, 2) }); apart = $apart }
        }
        $boxes[$scene] = $eb
      } elseif ($theme -eq "midnight") { $unmeasured += "$scene (no geometry)" }
      $nb.Dispose()
      [void]$pairs.Add($pair)
      Log ("look $pct% $scene ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 6))
    }
  }
  $report.look["about$pct"] = $pairs
  $report.look["boxes$pct"] = [ordered]@{ worstDevicePx = $worst; worstAt = $worstAt; unmeasured = $unmeasured; parts = $boxes }
  $missing = @($pairs | Where-Object { $_.missing })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  # Runs 48208640016 and 48218186076 measured at most 7.1% (the feature
  # cards' glow) at any scale: a region over 10% fails.
  $over = @(foreach ($p in $pairs) { if ($p.differing) { foreach ($k in $p.differing.Keys) { if ($p.differing[$k].percent -gt 10) { "$($p.scene) $($p.theme) $k $($p.differing[$k].percent)%" } } } })
  Check "L" "about-look-$pct" "The About page beside today's, at $pct%, every region within 10% of pixels apart" (Verdict ($missing.Count -eq 0 -and $pairs.Count -eq 8 -and $over.Count -eq 0)) "share of pixels more than 24 of 255 apart in a channel, per region: $said$(if ($over.Count) { '; over 10%: ' + ($over -join ', ') })"
  $boxSaid = (@($boxes.Keys) | ForEach-Object { $s = $_; (@($boxes[$s].Keys) | ForEach-Object { "$s $_ $($boxes[$s][$_].apart -join '/')" }) -join "; " }) -join "; "
  # Each scene compared as many boxes as it should, less those excused.
  $counts = @(foreach ($s in $BOX_COUNT.Keys) { $want = $BOX_COUNT[$s] - @($excused | Where-Object { $_ -like "$s *" }).Count; $got = if ($boxes[$s]) { @($boxes[$s].Keys).Count } else { 0 }; [ordered]@{ scene = $s; want = $want; got = $got } })
  $short = @($counts | Where-Object { $_.got -ne $_.want })
  $countSaid = ($counts | ForEach-Object { "$($_.scene) $($_.got) of $($_.want)" }) -join ", "
  Check "L" "about-boxes-$pct" "Every measured box of the four tabs within one device pixel of today's, at $pct%" (Verdict ($boxes.Count -eq 4 -and $unmeasured.Count -eq 0 -and $short.Count -eq 0 -and $worst -le 1.05)) "worst edge $worst device px ($worstAt); boxes compared: $countSaid; per box, left/top/right/bottom apart in device px: $boxSaid$(if ($excused.Count) { '; excused: ' + ($excused -join ', ') })$(if ($unmeasured.Count) { '; not measured: ' + ($unmeasured -join ', ') })"
  Stop-Shell
}

# ---- the run ---------------------------------------------------------------------
try {
  $os = Get-CimInstance Win32_OperatingSystem
  $report.machine.os = "$($os.Caption) $($os.Version)"
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null; Start-Sleep -Seconds 2 } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
  $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $report.machine.screen = "$($screen.Width)x$($screen.Height)"
  Log "machine: $($report.machine.os), screen $($report.machine.screen)"
  if ($Look) { Run-Look } else { Run-Proofs }
}
catch {
  Note "the run stopped: $($_.Exception.Message) at $($_.InvocationInfo.PositionMessage)"
  $report.stopped = "$($_.Exception.Message)"
  try { if ($script:proc) { Stop-Shell } } catch {}
}
finally {
  try { Log ([AboutGui]::PutBack()) } catch {}
  Save-Report
}

$failed = @($report.checks | Where-Object { $_.result -eq "fail" })
$notRun = @($report.checks | Where-Object { $_.result -eq "not-run" })
Log "$($report.checks.Count) checks: $(@($report.checks | Where-Object { $_.result -eq 'pass' }).Count) passed, $($failed.Count) failed, $($notRun.Count) not run"
foreach ($f in $failed) { Log "FAILED $($f.proof) $($f.id): $($f.evidence)" }
if ($report.stopped) { Log "the run stopped early: $($report.stopped)"; if (-not $ReportOnly) { exit 1 } }
if ($failed.Count -and -not $ReportOnly) { exit 1 }
exit 0
