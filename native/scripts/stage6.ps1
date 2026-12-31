# Stage 6 of docs/NATIVE-PHASE3.md: the keyboard, screen-reader and High
# Contrast checks over every page of the native main window, on a hosted
# Windows runner, with real keys and mouse (SendInput) read back through UI
# Automation (the managed client and, for what a screen reader reads that it
# cannot, the COM client in proof-kit.ps1).
#
#   K  keyboard, per page: reached by keyboard and by mouse; Tab one key at
#      a time round the whole window back to where it started, every stop
#      named, a control, in view, no trap, every keyboard-focusable control
#      of the page among the stops; Shift+Tab the same way back, stop by
#      stop; the focus drawn at every stop; Escape closing the page's dialog
#      and the focus back on the control that opened it (and, opened and
#      closed by clicks, with no ring). And the About lane's lost keys (pull
#      request #236): keyboard Enter into a page, Slint's focus put at none
#      on purpose (the `focus-none` proof request; the placeholder pages did
#      it by themselves), mouse clicks into two other pages, then keys. And
#      every sidebar page with a control to focus is on the list.
#   S  screen reader, per page: every element named, live regions and
#      headings read through the COM client; a live region's change heard as
#      UI Automation's LiveRegionChanged event, as Narrator hears it.
#   H  High Contrast Black: opened by mouse, drawn, Tab round with the focus
#      drawn, the dialog and Escape. On one page ($STAGE6_CONTRAST_PAGE), and
#      with -ContrastEveryPage (the nightly run and a manual one) on every
#      page of the run. The kit draws every page's controls and their focus,
#      so one page with nearly every kind of control shows a broken focus
#      ring or a window that does not draw. Each page left out is reported
#      as "nightly": left to the nightly run, not passed.
#
# Every Tab and Shift+Tab of a round, and every Tab of the lost-keys check,
# is sent once and judged by its effect (UI Automation's focus moved). Such
# a key that moved nothing is counted as lost, sent once more and counted as
# resent; both counts are in the evidence and fail the check. Other keys
# (Enter, Escape, Ctrl+K) are judged by what they should do, not counted.
#
# The pages are $STAGE6_PAGES below, one line each. A sidebar page not
# listed must be a placeholder with nothing to focus: the every-page-listed
# check fails otherwise. With -Pages, only those pages run (a pull request
# that changes one page's files); the lost-keys and every-page-listed checks
# run on every run. A check that fails on a
# fault a page's own lane owns is listed in $STAGE6_KNOWN with the fault: it
# is reported as "known", not failed, and it fails once it passes, so the
# list is kept true.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground, and turns High Contrast on. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\stage6.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out stage6-out
#
# Writes to -Out: report.json (every check with pass, fail, known, nightly
# or not-run and its evidence, and per page its stops, names, live regions and
# headings), pictures of any stop whose focus was not seen, accessibility
# trees and the shell's logs. Exits 1 when a check failed.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "stage6-out",
  [int]$LimitSeconds = 3600,
  # The High Contrast round on every page of the run, not on one.
  [switch]$ContrastEveryPage,
  # Comma-separated NATIVE_PAGES names (`proof` below): only those pages'
  # rounds run. Empty: every page. Untyped on purpose: PowerShell's names
  # ignore case, so this is the same variable as $PAGES (the sidebar's pages,
  # which proof-kit reads), and a [string] here would turn that list into
  # one string.
  $Pages = ""
)
$ErrorActionPreference = "Stop"
# Kept before $PAGES is set below, which replaces -Pages; the parameter's
# variable is removed first so nothing of it (a type, an attribute) is left.
$STAGE6_PAGES_ARG = "$Pages"
Remove-Variable -Name Pages
if ($env:GITHUB_ACTIONS -ne "true") { throw "stage6.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-stage6-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Timeline", "Stats", "Transcribe a file", "Dictation", "Words", "Microphone", "Listening", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
# The Timeline and Listening are still being built: only a test copy started
# with this shows them (nav.rs, `unfinished`).
$STAGE6_SWITCH = @("--unfinished-pages")
$LOG_NAME = "stage6.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  pages = [ordered]@{}
  keys = [ordered]@{ sent = 0; lost = 0; resent = 0; lostAt = New-Object System.Collections.ArrayList }
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the pages -------------------------------------------------------------------
# One line per built page: its sidebar name; the Tab stops its page has on
# its fixture's first scene, exactly (another count fails: a control
# stopped being reachable, or a new one needs looking at; run 48434059877
# counted these, the same in High Contrast); the button that opens its
# dialog, or ""; and a proof request sent before the page opens, or "".
# Add a page by adding its line (its stops from its first run's report).
# `proof` is the page's name in the workflow's NATIVE_PAGES, which -Pages
# takes.
$STAGE6_PAGES = @(
  @{ page = "Home"; proof = "home"; stops = 15; dialog = ""; before = "" }
  @{ page = "History"; proof = "history"; stops = 107; dialog = "Clear all"; before = "" }
  # Stats, with a year of numbers: the map of the days is its one stop (the
  # arrow keys move inside it); the range stands in the top bar.
  @{ page = "Stats"; proof = "stats"; stops = 1; dialog = ""; before = "" }
  @{ page = "Transcribe a file"; proof = "transcribe"; stops = 2; dialog = ""; before = "" }
  @{ page = "Dictation"; proof = "dictation_page"; stops = 4; dialog = ""; before = "" }
  @{ page = "Words"; proof = "words"; stops = 21; dialog = "Format"; before = "" }
  @{ page = "Microphone"; proof = "microphone"; stops = 6; dialog = ""; before = "" }
  @{ page = "Hotkeys"; proof = "hotkeys"; stops = 19; dialog = ""; before = "" }
  @{ page = "Your data"; proof = "your_data"; stops = 20; dialog = "Delete all history"; before = "" }
  @{ page = "Appearance"; proof = "appearance"; stops = 13; dialog = ""; before = "" }
  @{ page = "General"; proof = "general"; stops = 10; dialog = ""; before = "" }
  @{ page = "Developer"; proof = "developer"; stops = 3; dialog = ""; before = "developer on" }
  # Local AI (#258): the 8 stops of its own proof's Tab order (local_ai.ps1).
  @{ page = "Local AI"; proof = "local_ai"; stops = 8; dialog = ""; before = "" }
  # Models & language (#259): on its own proof's scene, the 12 stops of its
  # tab-stops.txt (models.ps1, run 48467017549: Refresh to Graphics card).
  @{ page = "Models & language"; proof = "models"; stops = 12; dialog = ""; before = "models-scene models small.en-q5_1" }
  # About (#236): it opens on App details, whose stops are the tab list (one
  # stop, the arrow keys move inside it) and its three buttons (about.ps1's
  # tab order: Open General, Copy diagnostics, Made with Slint).
  @{ page = "About"; proof = "about"; stops = 4; dialog = ""; before = "" }
  # GitHub backup (#260), connected as its own proof opens it: Disconnect,
  # the repository's More link, the field, the two switches and Sync now
  # (github_backup.ps1's $GB_TAB_ORDER).
  @{ page = "GitHub backup"; proof = "github_backup"; stops = 6; dialog = ""; before = "github-backup account connected" }
  # Assistants, with four connected: Add assistant; Disconnect and the two
  # levels of each, Copy setup too for the one that waits; Open and Undo of
  # two notes and one Review.
  @{ page = "Assistants"; proof = "assistants"; stops = 19; dialog = "Add assistant"; before = "assistants scene many" }
  # The Timeline on its closed day: the stops of its own proof's Tab order
  # (timeline.ps1's $TL_TAB_ORDER). Its dialog has Cancel first.
  @{ page = "Timeline"; proof = "timeline"; stops = 22; dialog = "Delete last 10 minutes"; before = "timeline scene day" }
  # Listening set up and on (listening.ps1's $LS_TAB_ORDER). Its dialog has
  # Cancel first.
  @{ page = "Listening"; proof = "listening"; stops = 10; dialog = "Delete all"; before = "listening scene on" }
)
$STAGE6_BUILT = @($STAGE6_PAGES | ForEach-Object { $_.page })
# The pages this run checks: all, or those -Pages names. A name with no line
# here fails the run (a page pull request must add its line).
$STAGE6_ASKED = @($STAGE6_PAGES_ARG -split "," | ForEach-Object { $_.Trim() } | Where-Object { $_ })
$STAGE6_UNKNOWN = @($STAGE6_ASKED | Where-Object { $s6N = $_; -not ($STAGE6_PAGES | Where-Object { $_.proof -eq $s6N }) })
$STAGE6_RUN = if ($STAGE6_ASKED.Count) { @($STAGE6_PAGES | Where-Object { $STAGE6_ASKED -contains $_.proof }) } else { $STAGE6_PAGES }
# The page whose High Contrast round every run does: History has the most
# kinds of controls of the 16 (buttons, check boxes, a drop-down, fields, list
# rows and tabs, by tree-history.txt of run 51000657532; the next has three),
# the most Tab stops, and a dialog. A run for other pages only (-Pages) does
# the first of those instead, as the page the change touched.
$STAGE6_CONTRAST_PAGE = "History"
$STAGE6_CONTRAST = @(if ($ContrastEveryPage) { $STAGE6_RUN } else {
  @(@($STAGE6_RUN | Where-Object { $_.page -eq $STAGE6_CONTRAST_PAGE }) + @($STAGE6_RUN)) | Select-Object -First 1
})
$STAGE6_CONTRAST_LEFT = @($STAGE6_RUN | Where-Object { $s6L = $_.page; -not @($STAGE6_CONTRAST | Where-Object { $_.page -eq $s6L }).Count })
$STAGE6_PLACEHOLDERS = @($PAGES | Where-Object { $STAGE6_BUILT -notcontains $_ })
# #236's sequence: Enter into the first, clicks into the other two.
$STAGE6_LOST_KEYS = @("Models & language", "GitHub backup", "About")
# Checks that fail on a fault another lane owns, by check id, with the
# fault: reported as "known" while they fail, and failed once they pass.
$STAGE6_KNOWN = [ordered]@{}
# Slint 1.19 has no heading role (AccessibleRole), so no page has headings
# where today's has its title at level 1 and its cards' titles at level 2.
$STAGE6_KNOWN["headings"] = "Slint 1.19 has no heading role; needs Slint (upstream) before any page can say it"
# UI Automation control types a person can operate (and the scroll area
# that is a Tab stop when it holds nothing focusable, lesson 14).
$STAGE6_CONTROLS = @("Button", "CheckBox", "Edit", "ComboBox", "TabItem", "ListItem", "Hyperlink", "Slider", "RadioButton",
  "MenuItem", "Spinner", "List", "Document", "Tab", "Tree", "TreeItem", "DataItem", "ScrollBar", "Group")
# The controls a person operates: each must be a Tab stop.
$STAGE6_OPERABLE = @("Button", "CheckBox", "Edit", "ComboBox", "TabItem", "Hyperlink", "Slider", "RadioButton", "MenuItem", "Spinner")
# A focus drawn: at least this many pixels of a stop (and the 4 px around
# it, 12 px around a field) differ by more than 16 in a channel between the
# stop with the focus and the stop after the focus left. A field's and a
# check box's ring is the accent at 12 to 14 percent (today's
# `--scribe-accent-ring`), about 20 to 25 in a channel over the dark
# themes; a text caret alone is about 19 pixels.
$STAGE6_RING_PIXELS = 40
# Fields today's window shows no focus on, which the kit copies: its
# `textarea` and History's `.search-field input` have `outline: none` and
# no focus border or ring (app/src/App.css: the `input:focus, select:focus`
# rule leaves textareas out, and `.search-field input` sets `border: 0;
# box-shadow: none`). Run 48440298357: 17 and 19 pixels, the caret alone.
# A gap of both windows (WCAG 2.4.7), for the owner to decide.
$STAGE6_NO_RING = @{
  "Edit|Search transcripts" = "History's search (.search-field input)"
  "Edit|Custom words" = "Words' custom words (textarea)"
  "Edit|Filler words, comma-separated" = "Words' filler words (textarea)"
  # Run 48456790677: 19 pixels each, the caret alone.
  "Edit|Notes analysis prompt" = "Local AI's analysis prompt (BlurSavedTextArea, a textarea)"
  "Edit|Transform instruction" = "Local AI's transform instruction (.transform-instruction, a textarea)"
}
$STAGE6_RING_DELTA = 16
$STAGE6_FIELD_MARGIN = 12

Add-Type @"
using System; using System.Runtime.InteropServices; using System.Threading;
public static class S6 {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct GUITHREADINFO { public uint cbSize, flags; public IntPtr active, focus, capture, menuOwner, moveSize, caret; public RECT caretRect; }
  [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, IntPtr pid);
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern short GetAsyncKeyState(int vk);
  // What Windows says about the window's thread: its active and focus
  // windows, mouse capture, menu loop, and which modifiers are down.
  public static string State(IntPtr h) {
    var i = new GUITHREADINFO(); i.cbSize = (uint)Marshal.SizeOf(typeof(GUITHREADINFO));
    uint t = GetWindowThreadProcessId(h, IntPtr.Zero); bool ok = GetGUIThreadInfo(t, ref i);
    Func<int, string> down = vk => (GetAsyncKeyState(vk) & 0x8000) != 0 ? "down" : "up";
    return "foreground is the window: " + (GetForegroundWindow() == h) + "; thread info " + ok + ": active " + (i.active == h ? "the window" : i.active.ToString()) +
      ", focus " + (i.focus == h ? "the window" : i.focus.ToString()) + ", capture " + i.capture + ", menu owner " + i.menuOwner + ", flags 0x" + i.flags.ToString("x") +
      "; Shift " + down(0x10) + ", Ctrl " + down(0x11) + ", Alt " + down(0x12) + ", Tab " + down(0x09);
  }
  // A low-level keyboard hook on a thread of its own: counts the key-down
  // events that entered the system's input stream (injected or not), so a
  // lost key can be told apart as lost before or after Windows had it.
  delegate IntPtr HookProc(int code, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern IntPtr SetWindowsHookEx(int id, HookProc f, IntPtr mod, uint thread);
  [DllImport("user32.dll")] static extern IntPtr CallNextHookEx(IntPtr h, int code, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool UnhookWindowsHookEx(IntPtr h);
  [DllImport("user32.dll")] static extern int GetMessage(out MSG m, IntPtr h, uint a, uint b);
  [DllImport("user32.dll")] static extern bool PostThreadMessage(uint t, uint m, IntPtr w, IntPtr l);
  [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
  [DllImport("kernel32.dll")] static extern IntPtr GetModuleHandle(string n);
  [StructLayout(LayoutKind.Sequential)] public struct MSG { public IntPtr h; public uint m; public IntPtr w, l; public uint t; public int x, y; }
  static HookProc keep; static uint hookThread; static int downs;
  public static int Downs { get { return Interlocked.CompareExchange(ref downs, 0, 0); } }
  public static void Hook() {
    var ready = new ManualResetEvent(false);
    var t = new Thread(() => {
      hookThread = GetCurrentThreadId();
      keep = (code, w, l) => { if (code >= 0 && ((int)w == 0x0100 || (int)w == 0x0104)) Interlocked.Increment(ref downs); return CallNextHookEx(IntPtr.Zero, code, w, l); };
      IntPtr hook = SetWindowsHookEx(13, keep, GetModuleHandle(null), 0);
      ready.Set();
      MSG m; while (GetMessage(out m, IntPtr.Zero, 0, 0) > 0) { }
      UnhookWindowsHookEx(hook);
    });
    t.IsBackground = true; t.Start(); ready.WaitOne(5000);
  }
  public static void Unhook() { if (hookThread != 0) PostThreadMessage(hookThread, 0x0012, IntPtr.Zero, IntPtr.Zero); }
}
"@

# ---- helpers -----------------------------------------------------------------------
# Every function here starts with S6- and every local with s6, so nothing
# meets proof-kit's or the caller's names (lesson 2).
function S6-Rid($s6E) { try { (@($s6E.GetRuntimeId()) -join ".") } catch { "" } }
function S6-Focus {
  $s6E = $null
  try { $s6E = $UIA::FocusedElement } catch {}
  if (-not $s6E) { return [ordered]@{ el = $null; rid = ""; d = (Describe $null) } }
  [ordered]@{ el = $s6E; rid = (S6-Rid $s6E); d = (Describe $s6E) }
}
function S6-Short($s6F) { "$($s6F.d.type) '$($s6F.d.name)'" }
# What the window itself says (`focus-report`, not UI Automation, which can
# lag, Slint issue #13670): the open page, and Slint's focused element as
# "x,y,w,h item <i> of component <p> visible <b>", or "none".
function S6-SlintState {
  $s6File = Join-Path $script:dataDir "focus-report.txt"
  if (Test-Path $s6File) { Remove-Item $s6File }
  Request "focus-report"
  $s6Lines = try { Wait-Until "the focus report" { if (Test-Path $s6File) { @(Get-Content $s6File) } } 5 } catch { @() }
  $s6State = [ordered]@{ page = ""; focus = "(no report)" }
  foreach ($s6L in $s6Lines) { if ($s6L -match '^(page|focus): (.*)$') { $s6State[$Matches[1]] = $Matches[2] } }
  $s6State
}
# Whether the element lies inside the page's area: a group named after the
# page among its ancestors (ui/frame/frame.slint names the page area so).
function S6-InPage($s6E, [string]$s6Page) {
  if (-not $s6E) { return $false }
  $s6Walker = [Windows.Automation.TreeWalker]::ControlViewWalker
  $s6At = $s6E
  for ($s6I = 0; $s6I -lt 40; $s6I++) {
    try { $s6At = $s6Walker.GetParent($s6At) } catch { return $false }
    if (-not $s6At) { return $false }
    try { if ($s6At.Current.Name -eq $s6Page -and (Type-Name $s6At) -eq "Group") { return $true } } catch { return $false }
  }
  $false
}
# One key, judged by its effect: the focus moved off `prev` within 1.5 s
# (UI Automation can lag the focus, Slint issue #13670). A key that moved
# nothing is counted lost, with what Windows said then, and sent once more
# (counted resent). Gives the focus after, and whether it moved.
function S6-Key([string]$s6Name, [string[]]$s6Mods, [string]$s6Prev, $s6Window, [string]$s6Where) {
  for ($s6Try = 0; $s6Try -lt 2; $s6Try++) {
    $s6Hooked = [S6]::Downs
    # No modifiers: Press's own default (an empty list); an empty list handed
    # on arrives as $null, which Press cannot reverse.
    if (@($s6Mods | Where-Object { $_ }).Count) { Press $s6Name $s6Mods } else { Press $s6Name }
    $report.keys.sent++
    $s6End = (Get-Date).AddMilliseconds(1500)
    do {
      Start-Sleep -Milliseconds 120
      $s6F = S6-Focus
      if ($s6F.rid -and $s6F.rid -ne $s6Prev) { return [ordered]@{ f = $s6F; moved = $true } }
    } while ((Get-Date) -lt $s6End)
    $report.keys.lost++
    $s6Seen = [S6]::Downs - $s6Hooked
    $s6Lost = "$((Get-Date).ToString('HH:mm:ss.fff')) $s6Where`: $(($s6Mods + $s6Name) -join '+') moved nothing from $(S6-Short $s6F); the system input stream saw $s6Seen key-down(s); $([S6]::State([IntPtr]$s6Window))"
    [void]$report.keys.lostAt.Add($s6Lost)
    Log "LOST KEY $s6Lost"
    if ($s6Try -eq 0) { $report.keys.resent++; Log "resending $s6Name once (counted)" }
  }
  [ordered]@{ f = $s6F; moved = $false }
}
function S6-InView($s6Rect, $s6Client) {
  $s6Rect -and $s6Rect.Count -eq 4 -and $s6Rect[2] -gt 0 -and $s6Rect[3] -gt 0 -and
    $s6Rect[0] -ge $s6Client.x - 1 -and $s6Rect[1] -ge $s6Client.y - 1 -and
    ($s6Rect[0] + $s6Rect[2]) -le ($s6Client.x + $s6Client.w + 1) -and ($s6Rect[1] + $s6Rect[3]) -le ($s6Client.y + $s6Client.h + 1)
}
# A stop's picture with the 4 px around it, inside the window's client area.
function S6-Grab($s6Rect, $s6Client, [int]$s6Margin = 4) {
  $s6X = [math]::Max($s6Client.x, $s6Rect[0] - $s6Margin); $s6Y = [math]::Max($s6Client.y, $s6Rect[1] - $s6Margin)
  $s6R = [math]::Min($s6Client.x + $s6Client.w, $s6Rect[0] + $s6Rect[2] + $s6Margin); $s6B = [math]::Min($s6Client.y + $s6Client.h, $s6Rect[1] + $s6Rect[3] + $s6Margin)
  if ($s6R - $s6X -lt 2 -or $s6B - $s6Y -lt 2) { return $null }
  [ordered]@{ x = $s6X; y = $s6Y; w = $s6R - $s6X; h = $s6B - $s6Y; bmp = [Px]::Grab($s6X, $s6Y, $s6R - $s6X, $s6B - $s6Y) }
}

# The whole Tab round from the focused control back to it (Shift+Tab with
# -back). Gives: start, stops (each: rid, name, type, inPage, rect, inView,
# focusable, ring), closed (back at the start), trap (where it stopped
# going round), keys lost and resent during it, and with -pictures each page
# stop's focus judged: drawn, not drawn (a picture kept), or moved (the stop
# moved as the focus left, so not judged).
function S6-Round($s6Window, [string]$s6Page, [switch]$back, [switch]$pictures, [string]$s6Tag = "", [int]$s6Most = 300) {
  $s6Client = Client $s6Window
  [string[]]$s6Mods = @(); if ($back) { $s6Mods = @("Shift") }
  $s6Start = S6-Focus
  $s6Res = [ordered]@{ start = (S6-Short $s6Start); startRid = $s6Start.rid; stops = New-Object System.Collections.ArrayList
    closed = $false; trap = ""; lost = 0; resent = 0; ringDrawn = 0; ringMissing = New-Object System.Collections.ArrayList; ringMoved = 0 }
  $s6LostBefore = $report.keys.lost; $s6ResentBefore = $report.keys.resent
  $s6Seen = @{}; $s6Prev = $s6Start.rid; $s6Pending = $null
  Log "mark: $(if ($back) { 'Shift+Tab' } else { 'Tab' }) round on $s6Page$s6Tag from $(S6-Short $s6Start)"
  for ($s6I = 0; $s6I -lt $s6Most; $s6I++) {
    $s6K = S6-Key "Tab" $s6Mods $s6Prev $s6Window "$s6Page$s6Tag stop $($s6I + 1)"
    $s6F = $s6K.f
    if ($s6Pending) {
      $s6Now = $null; try { $s6Now = Rect-Of $s6Pending.el } catch {}
      $s6Was = $s6Pending.rect
      if (-not $s6Now -or [math]::Abs($s6Now.x - $s6Was[0]) -gt 1 -or [math]::Abs($s6Now.y - $s6Was[1]) -gt 1 -or [math]::Abs($s6Now.w - $s6Was[2]) -gt 1 -or [math]::Abs($s6Now.h - $s6Was[3]) -gt 1) {
        $s6Res.ringMoved++; $s6Pending.stop.ring = "moved"
      } else {
        $s6G = $s6Pending.grab
        $s6After = [Px]::Grab($s6G.x, $s6G.y, $s6G.w, $s6G.h)
        $s6Diff = [int](([Px]::Diff($s6G.bmp, $s6After, 0, 0, $s6G.w, $s6G.h, $STAGE6_RING_DELTA)).Split(",")[0])
        $s6Pending.stop.ring = $s6Diff
        if ($s6Diff -ge $STAGE6_RING_PIXELS) { $s6Res.ringDrawn++ } else {
          [void]$s6Res.ringMissing.Add("$($s6Pending.stop.type) '$($s6Pending.stop.name)' ($s6Diff px)")
          if ($s6Res.ringMissing.Count -le 4) {
            $s6File = Join-Path $out ("ring-{0}{1}-{2}.png" -f ($s6Page -replace '[^A-Za-z]', ''), ($s6Tag -replace '[^A-Za-z]', ''), $s6Res.ringMissing.Count)
            [Px]::SideBySide($s6G.bmp, $s6After, $STAGE6_RING_DELTA, $s6File)
          }
        }
        $s6After.Dispose()
      }
      $s6Pending.grab.bmp.Dispose(); $s6Pending = $null
    }
    if (-not $s6K.moved) { $s6Res.trap = "the focus stayed on $(S6-Short $s6F) after two presses"; break }
    if ($s6F.rid -eq $s6Start.rid) { $s6Res.closed = $true; break }
    if ($s6Seen.ContainsKey($s6F.rid)) { $s6Res.trap = "came back to $(S6-Short $s6F) (stop $($s6Seen[$s6F.rid] + 1)) without reaching the start"; break }
    $s6Seen[$s6F.rid] = $s6Res.stops.Count
    $s6Stop = [ordered]@{ rid = $s6F.rid; name = $s6F.d.name; type = $s6F.d.type; inPage = (S6-InPage $s6F.el $s6Page)
      rect = $s6F.d.rect; inView = [bool](S6-InView $s6F.d.rect $s6Client); focusable = $s6F.d.focusable; ring = $null }
    [void]$s6Res.stops.Add($s6Stop)
    if ($pictures -and $s6Stop.inPage -and $s6Stop.inView) {
      # A field's ring is around its box, outside the text's own padding.
      $s6Grab = S6-Grab $s6F.d.rect $s6Client $(if ($s6Stop.type -eq "Edit") { $STAGE6_FIELD_MARGIN } else { 4 })
      if ($s6Grab) { $s6Pending = @{ el = $s6F.el; rect = $s6F.d.rect; grab = $s6Grab; stop = $s6Stop } }
    }
    $s6Prev = $s6F.rid
  }
  if ($s6Pending) { $s6Pending.grab.bmp.Dispose() }
  if (-not $s6Res.closed -and -not $s6Res.trap) { $s6Res.trap = "not back at the start after $s6Most keys" }
  $s6Res.lost = $report.keys.lost - $s6LostBefore; $s6Res.resent = $report.keys.resent - $s6ResentBefore
  $s6Res
}
function S6-Path($s6Round, [int]$s6Max = 400) {
  $s6Said = @($s6Round.stops | ForEach-Object { "$($_.type) '$($_.name)'$(if ($_.inPage) { '' } else { ' (frame)' })" }) -join " > "
  if ($s6Said.Length -gt $s6Max * 10) { $s6Said = $s6Said.Substring(0, $s6Max * 10) + " ..." }
  $s6Said
}

# A check whose id is in $STAGE6_KNOWN is recorded and logged "known"
# while its facts fail, and "fail" once they pass (the list must be kept
# true): Check-All's own `Check` is wrapped for that one call (a function
# defined here is the one Check-All finds), so no FAIL line is written for
# a known fault. A known check that stops (an exception) stays "fail".
function S6-Check([string]$s6Id, [string]$s6Title, [System.Collections.Specialized.OrderedDictionary]$s6Facts, [string]$s6Context, [string]$s6Proof) {
  if ($STAGE6_KNOWN.Contains($s6Id)) {
    $s6RealCheck = ${function:Check}
    function Check($s6P, $s6I, $s6T, $s6R, $s6E) {
      if ($s6R -eq "fail") { $s6R = "known"; $s6E = "known fault (not counted): $($STAGE6_KNOWN[$s6I]); $s6E" }
      elseif ($s6R -eq "pass") { $s6R = "fail"; $s6E = "listed as a known fault ($($STAGE6_KNOWN[$s6I])) but it passed: take it off `$STAGE6_KNOWN; $s6E" }
      & $s6RealCheck $s6P $s6I $s6T $s6R $s6E
    }
  }
  Check-All $s6Id $s6Title $s6Facts $s6Context $s6Proof
}
function S6-Try([string]$s6Proof, [string]$s6Id, [string]$s6Title, [scriptblock]$s6Body) {
  Try-Check $s6Proof $s6Id $s6Title $s6Body
}

# Nothing focused, nothing open: Escape twice (a dialog, a pop-up), then
# Ctrl+K and Escape, which empties the search and hands the focus back to
# the window (frame.slint).
function S6-Reset($s6Window) {
  Press Escape; Press Escape
  Press K @("Ctrl"); Press Escape
  Mouse-Away
}
function S6-Open-By-Keys($s6Window, [string]$s6Page) {
  S6-Reset $s6Window
  $s6Path = Tab-To $s6Window $s6Page 60
  Press Enter
  $s6Ok = Wait-Shown $s6Window { param($w) [bool]((Page-Title $w) -eq $s6Page) } "the $s6Page page" 10
  [ordered]@{ ok = $s6Ok; path = ($s6Path -join " > "); title = (Page-Title $s6Window) }
}
function S6-Open-By-Mouse($s6Window, [string]$s6Page) {
  $s6E = Entry $s6Window $s6Page
  if (-not $s6E) { return [ordered]@{ ok = $false; title = (Page-Title $s6Window); why = "no sidebar entry named '$s6Page'" } }
  $s6P = Center $s6E; Click-At $s6P[0] $s6P[1]; Mouse-Away
  $s6Ok = Wait-Shown $s6Window { param($w) [bool]((Page-Title $w) -eq $s6Page) } "the $s6Page page" 10
  [ordered]@{ ok = $s6Ok; title = (Page-Title $s6Window); why = "" }
}
# The page's keyboard-focusable controls as its tree lists them now (what
# is scrolled out of view is not in the tree): name, type and rid.
function S6-Focusables($s6Window, [string]$s6Page) {
  $s6G = Find-El $s6Window $s6Page "Group"
  if (-not $s6G) { return @() }
  @(foreach ($s6E in @($s6G.FindAll($Desc, [Windows.Automation.Condition]::TrueCondition))) {
    try { if ($s6E.Current.IsKeyboardFocusable -and $s6E.Current.IsEnabled -and $s6E.Current.IsControlElement -and -not $s6E.Current.IsOffscreen) {
      [ordered]@{ rid = (S6-Rid $s6E); name = $s6E.Current.Name; type = (Type-Name $s6E) } } } catch {}
  })
}
# The page's control view: every element, its name and type, for the names
# check and the tree file.
function S6-PageElements($s6Window, [string]$s6Page) {
  $s6G = Find-El $s6Window $s6Page "Group"
  if (-not $s6G) { return $null }
  @(foreach ($s6E in @($s6G.FindAll($Desc, [Windows.Automation.Condition]::TrueCondition))) {
    try { if ($s6E.Current.IsControlElement) { $s6D = Describe $s6E; $s6D.enabled = $s6E.Current.IsEnabled; $s6D } } catch {}
  })
}

# ---- the keyboard round of one page ---------------------------------------------
function S6-Keyboard-Page($h, $s6Line, [switch]$contrast) {
  $s6Page = $s6Line.page
  $s6Slug = ($s6Page.ToLower() -replace '[^a-z]', '-') + $(if ($contrast) { "-hc" } else { "" })
  $s6Proof = if ($contrast) { "H" } else { "K" }
  if (-not $report.pages.Contains($s6Slug)) { $report.pages[$s6Slug] = [ordered]@{} }
  $s6Info = $report.pages[$s6Slug]
  # What one check's block finds for the next: a block runs in a scope of
  # its own (Try-Check's `&`), so it hands its results over in this table.
  $s6Hold = @{}
  if ($s6Line.before) { Request $s6Line.before }

  # Reached by mouse, then by keyboard (the round starts on its entry).
  $s6Mouse = $null
  S6-Try $s6Proof "mouse-$s6Slug" "$s6Page opens by mouse" {
    S6-Reset $h
    $s6Mouse = S6-Open-By-Mouse $h $s6Page
    S6-Check "mouse-$s6Slug" "$s6Page opens by mouse" ([ordered]@{
      "a click on its sidebar entry opened it" = @($s6Mouse.ok, "the page says '$($s6Mouse.title)'$(if ($s6Mouse.why) { ': ' + $s6Mouse.why })")
    }) "" $s6Proof
  }
  $s6Keys = $null
  S6-Try $s6Proof "reach-$s6Slug" "$s6Page opens by keyboard" {
    $s6Keys = S6-Open-By-Keys $h $s6Page
    $s6Hold.keys = $s6Keys
    S6-Check "reach-$s6Slug" "$s6Page opens by keyboard" ([ordered]@{
      "Ctrl+K, Escape, Tab to its entry and Enter opened it" = @($s6Keys.ok, "the page says '$($s6Keys.title)'; Tab went $($s6Keys.path)")
    }) "" $s6Proof
  }
  $s6Keys = $s6Hold.keys
  if (-not $s6Keys -or -not $s6Keys.ok) { return }
  [void](Wait-Shown $h { param($w) [bool](@(S6-Focusables $w $s6Page).Count -gt 0) } "the $s6Page page's controls" 10)
  Start-Sleep -Milliseconds 800
  Mouse-Away
  $s6Before = @(S6-Focusables $h $s6Page)
  # Every control a person can operate, focusable or not as the tree says.
  $s6Operable = @(S6-PageElements $h $s6Page | Where-Object { $STAGE6_OPERABLE -contains $_.type -and $_.enabled -ne $false })

  # The Tab round, with the focus judged at every page stop.
  $s6Fwd = $null
  S6-Try $s6Proof "tab-$s6Slug" "$s6Page`: Tab reaches every control once, named, in view, and comes back round" {
    $s6Fwd = S6-Round $h $s6Page -pictures -s6Tag $(if ($contrast) { " (High Contrast)" } else { "" })
    $s6Hold.fwd = $s6Fwd
    $s6InPage = @($s6Fwd.stops | Where-Object { $_.inPage })
    $s6Nameless = @($s6Fwd.stops | Where-Object { -not $_.name } | ForEach-Object { "$($_.type) at $($_.rect -join ',')" })
    $s6NotControl = @($s6Fwd.stops | Where-Object { $STAGE6_CONTROLS -notcontains $_.type } | ForEach-Object { "$($_.type) '$($_.name)'" })
    $s6OutOfView = @($s6InPage | Where-Object { -not $_.inView } | ForEach-Object { "$($_.type) '$($_.name)' at $($_.rect -join ',')" })
    $s6Reached = @{}; foreach ($s6S in $s6Fwd.stops) { $s6Reached[$s6S.rid] = $true; $s6Reached["$($s6S.type)|$($s6S.name)"] = $true }
    # Not every control is its own stop, by design (as in today's window):
    # arrows move inside a radio group and a page's tab list (Dictation's
    # After dictation, History's Dictations and Notes), so one stop of that
    # kind in the page is enough; a list's row is acted on through its own
    # buttons; and Space or F4 in a date field opens its calendar, as in
    # Chromium, so its calendar button is no stop. Each is still listed.
    $s6Group = @{}; foreach ($s6S in @($s6Fwd.stops | Where-Object { $_.inPage })) { $s6Group[$s6S.type] = $true }
    $s6Excused = New-Object System.Collections.ArrayList
    $s6NeedsStop = {
      param($s6C)
      # A page element (S6-PageElements) has no runtime id: name and type.
      if (($s6C.rid -and $s6Reached[[string]$s6C.rid]) -or $s6Reached["$($s6C.type)|$($s6C.name)"]) { return $false }
      $s6Why = if ($s6C.type -in @("RadioButton", "TabItem") -and $s6Group["$($s6C.type)"]) { "arrows" }
        elseif ($s6C.type -eq "ListItem") { "a row" } elseif ($s6C.name -eq "Show calendar") { "Space or F4" } else { "" }
      if ($s6Why) { [void]$s6Excused.Add("$($s6C.type) '$($s6C.name)' ($s6Why)"); return $false }
      $true
    }
    $s6Missed = @($s6Before | Where-Object { & $s6NeedsStop $_ } | ForEach-Object { "$($_.type) '$($_.name)'" })
    $s6Unreached = @($s6Operable | Where-Object { & $s6NeedsStop $_ } | ForEach-Object { "$($_.type) '$($_.name)'" })
    $s6Info.notStops = @($s6Excused | Select-Object -Unique)
    $s6Info.stops = $s6InPage.Count; $s6Info.frameStops = $s6Fwd.stops.Count - $s6InPage.Count
    $s6Info.order = @($s6InPage | ForEach-Object { "$($_.type) '$($_.name)'" })
    S6-Check "tab-$s6Slug" "$s6Page`: Tab reaches every control once, named, in view, and comes back round" ([ordered]@{
      "back at the start ($($s6Fwd.start)) with no trap" = @($s6Fwd.closed, $(if ($s6Fwd.trap) { $s6Fwd.trap } else { "$($s6Fwd.stops.Count) stops" }))
      "$($s6InPage.Count) stops in the page, exactly $($s6Line.stops)" = ($s6InPage.Count -eq $s6Line.stops -and $s6InPage.Count -ge 1)
      "every stop named" = @(($s6Nameless.Count -eq 0), $(if ($s6Nameless.Count) { $s6Nameless -join "; " } else { "all $($s6Fwd.stops.Count)" }))
      "every stop a control" = @(($s6NotControl.Count -eq 0), $(if ($s6NotControl.Count) { $s6NotControl -join "; " } else { "all" }))
      "every page stop in view when it had the focus" = @(($s6OutOfView.Count -eq 0), $(if ($s6OutOfView.Count) { $s6OutOfView -join "; " } else { "all $($s6InPage.Count)" }))
      "every keyboard-focusable control the page's tree listed ($($s6Before.Count)) was a stop" = @(($s6Missed.Count -eq 0), $(if ($s6Missed.Count) { "missed: " + ($s6Missed -join "; ") } else { "all" }))
      "every control a person can operate ($($s6Operable.Count)) was a stop" = @(($s6Unreached.Count -eq 0), $(if ($s6Unreached.Count) { "$($s6Unreached.Count) never reached: " + ($s6Unreached -join "; ") } else { "all" }))
      "no key lost ($($s6Fwd.lost) lost, $($s6Fwd.resent) resent)" = ($s6Fwd.lost -eq 0)
    }) "not stops by design: $(if ($s6Info.notStops.Count) { $s6Info.notStops -join '; ' } else { 'none' }); the round: $(S6-Path $s6Fwd)" $s6Proof
  }
  S6-Try $s6Proof "ring-$s6Slug" "$s6Page`: the focus is drawn at every page stop" {
    $s6Fwd = $s6Hold.fwd
    if (-not $s6Fwd) { throw "the Tab round did not run" }
    $s6Judged = $s6Fwd.ringDrawn + $s6Fwd.ringMissing.Count
    $s6InPage = @($s6Fwd.stops | Where-Object { $_.inPage }).Count
    # The stops today's window shows no focus on ($STAGE6_NO_RING): judged
    # apart, so a ring missing anywhere else still fails, and a ring that
    # appears on one of them fails until it is taken off the list.
    $s6Judge = @($s6Fwd.stops | Where-Object { $_.inPage -and $null -ne $_.ring -and $_.ring -ne "moved" })
    $s6Listed = { param($s6S) $STAGE6_NO_RING.Contains("$($s6S.type)|$($s6S.name)") }
    $s6Missing = @($s6Judge | Where-Object { [int]$_.ring -lt $STAGE6_RING_PIXELS -and -not (& $s6Listed $_) } | ForEach-Object { "$($_.type) '$($_.name)' ($($_.ring) px)" })
    $s6AsToday = @($s6Judge | Where-Object { [int]$_.ring -lt $STAGE6_RING_PIXELS -and (& $s6Listed $_) } | ForEach-Object { "$($_.type) '$($_.name)' ($($_.ring) px)" })
    $s6NowDrawn = @($s6Judge | Where-Object { [int]$_.ring -ge $STAGE6_RING_PIXELS -and (& $s6Listed $_) } | ForEach-Object { "$($_.type) '$($_.name)' ($($_.ring) px)" })
    S6-Check "ring-$s6Slug" "$s6Page`: the focus is drawn at every page stop" ([ordered]@{
      "$s6Judged of $s6InPage page stops judged (at least one; $($s6Fwd.ringMoved) moved as the focus left, not judged)" = ($s6Judged -ge 1)
      "the focus drawn at every judged stop ($STAGE6_RING_PIXELS pixels or more changed)" = @(($s6Missing.Count -eq 0), $(if ($s6Missing.Count) { "not seen: " + ($s6Missing -join "; ") } else { "all $($s6Judged - $s6AsToday.Count) others" }))
      "no stop listed as showing no focus (as today's) draws one now" = @(($s6NowDrawn.Count -eq 0), $(if ($s6NowDrawn.Count) { "take off `$STAGE6_NO_RING: " + ($s6NowDrawn -join "; ") } else { "none" }))
    }) "no focus drawn, as in today's window: $(if ($s6AsToday.Count) { $s6AsToday -join '; ' } else { 'none here' })" $s6Proof
  }
  if ($contrast) {
    S6-Try "H" "drawn-$s6Slug" "$s6Page draws in High Contrast" {
      $s6Bmp = Shot-Client $h "hc-$($s6Page.ToLower() -replace '[^a-z]', '-')"; $s6Colors = [Px]::Colors($s6Bmp); $s6Bmp.Dispose()
      S6-Check "drawn-$s6Slug" "$s6Page draws in High Contrast" ([ordered]@{
        "High Contrast is on" = [bool]([W]::HighContrastOn())
        "the window drew ($s6Colors colors in its picture, more than 12)" = ($s6Colors -gt 12)
      }) "" "H"
    }
  } else {
    S6-Try "K" "back-$s6Slug" "$s6Page`: Shift+Tab goes round the same way back" {
      $s6Fwd = $s6Hold.fwd
      if (-not $s6Fwd -or -not $s6Fwd.closed) { throw "the Tab round did not come back to its start, so there is nothing to walk back" }
      $s6Back = S6-Round $h $s6Page -back
      $s6Want = @($s6Fwd.stops | ForEach-Object { $_.rid }); [array]::Reverse($s6Want)
      $s6Got = @($s6Back.stops | ForEach-Object { $_.rid })
      $s6First = -1
      for ($s6I = 0; $s6I -lt [math]::Max($s6Want.Count, $s6Got.Count); $s6I++) { if ($s6I -ge $s6Want.Count -or $s6I -ge $s6Got.Count -or $s6Want[$s6I] -ne $s6Got[$s6I]) { $s6First = $s6I; break } }
      $s6Where = ""
      if ($s6First -ge 0) {
        $s6W = if ($s6First -lt $s6Want.Count) { $s6Fwd.stops[$s6Want.Count - 1 - $s6First] } else { $null }
        $s6G2 = if ($s6First -lt $s6Got.Count) { $s6Back.stops[$s6First] } else { $null }
        $s6Where = "at back stop $($s6First + 1): wanted $(if ($s6W) { "$($s6W.type) '$($s6W.name)'" } else { 'the end' }), got $(if ($s6G2) { "$($s6G2.type) '$($s6G2.name)'" } else { 'the end' })"
      }
      S6-Check "back-$s6Slug" "$s6Page`: Shift+Tab goes round the same way back" ([ordered]@{
        "back at the start with no trap" = @($s6Back.closed, $(if ($s6Back.trap) { $s6Back.trap } else { "$($s6Back.stops.Count) stops" }))
        "the $($s6Got.Count) stops are the $($s6Want.Count) of the Tab round in reverse" = @(($s6First -lt 0), $s6Where)
        "no key lost ($($s6Back.lost) lost, $($s6Back.resent) resent)" = ($s6Back.lost -eq 0)
      }) "" "K"
    }
  }
  if ($s6Line.dialog) {
    S6-Try $s6Proof "dialog-$s6Slug" "$s6Page`: Escape closes its dialog and the focus goes back to '$($s6Line.dialog)'" {
      S6-Escape-Dialog $h $s6Page $s6Line.dialog "dialog-$s6Slug" $s6Proof
    }
  }
}
# Tab to the opener, Enter, the dialog takes the focus, Escape, the focus
# back on the opener.
function S6-Escape-Dialog($h, [string]$s6Page, [string]$s6Opener, [string]$s6Id, [string]$s6Proof) {
  $s6Path = Tab-To $h $s6Opener 150
  $s6O = S6-Focus
  Log "mark: Enter on $(S6-Short $s6O)"
  Press Enter
  $s6Took = Wait-Shown $h { param($w) $s6N = S6-Focus; [bool]($s6N.rid -and $s6N.rid -ne $s6O.rid -and -not (S6-InPage $s6N.el $s6Page)) } "a dialog to take the focus" 6
  $s6In = S6-Focus
  Log "mark: Escape on $(S6-Short $s6In)"
  Press Escape
  $s6Back = Wait-Shown $h { param($w) [bool]((S6-Focus).rid -eq $s6O.rid) } "the focus back on '$s6Opener'" 4
  $s6After = S6-Focus
  # Gone: no element in the window has the runtime id of the dialog's
  # control that had the focus (a name alone could be the title bar's Close).
  $s6Gone = $true
  if ($s6In.rid -and $s6In.rid -ne $s6O.rid) {
    foreach ($s6E in @((Root $h).FindAll($Desc, [Windows.Automation.Condition]::TrueCondition))) {
      try { if ((S6-Rid $s6E) -eq $s6In.rid -and -not $s6E.Current.IsOffscreen) { $s6Gone = $false; break } } catch {}
    }
  }
  S6-Check $s6Id "$s6Page`: Escape closes its dialog and the focus goes back to '$s6Opener'" ([ordered]@{
    "Tab reached '$s6Opener'" = @(($s6O.d.name -eq $s6Opener), (S6-Short $s6O))
    "Enter opened a dialog that took the focus" = @($s6Took, (S6-Short $s6In))
    "Escape closed it" = $s6Gone
    "the focus is back on '$s6Opener'" = @($s6Back, "it is on $(S6-Short $s6After)")
  }) "Tab went $($s6Path -join ' > ')" $s6Proof
  if ($s6Back) { S6-Mouse-Dialog $h $s6Page $s6Opener $s6O "$s6Id-mouse" $s6Proof }
  Press Escape
}
# The same dialog opened and closed by clicks (closed with a click on its
# scrim, in the window's bottom left corner): the focus comes back to the
# opener with no ring, as the ring follows how the dialog closed. Pictures
# of the opener's box: with the focus given back after the keyboard close
# (the ring), unfocused (Tab away), and with the focus given back after the
# click; the first differs from the unfocused one, the last does not.
function S6-Mouse-Dialog($h, [string]$s6Page, [string]$s6Opener, $s6O, [string]$s6Id, [string]$s6Proof) {
  $s6Title = "$s6Page`: a dialog opened and closed by clicks gives the focus back to '$s6Opener' with no ring"
  $s6Client = Client $h
  Mouse-Away
  $s6R = Rect-Of $s6O.el; $s6Box = @($s6R.x, $s6R.y, $s6R.w, $s6R.h)
  $s6Ring = S6-Grab $s6Box $s6Client
  Press Tab; Start-Sleep -Milliseconds 300
  $s6R2 = Rect-Of $s6O.el
  $s6Still = ($s6R2.x -eq $s6R.x -and $s6R2.y -eq $s6R.y)
  $s6Plain = S6-Grab $s6Box $s6Client
  $s6C = Center $s6O.el
  Log "mark: a click on $(S6-Short $s6O)"
  Click-At $s6C[0] $s6C[1]
  $s6Took = Wait-Shown $h { param($w) $s6N = S6-Focus; [bool]($s6N.rid -and $s6N.rid -ne $s6O.rid -and -not (S6-InPage $s6N.el $s6Page)) } "a dialog to take the focus" 6
  Log "mark: a click on the scrim"
  Click-At ($s6Client.x + 6) ($s6Client.y + $s6Client.h - 6)
  Mouse-Away
  $s6Back = Wait-Shown $h { param($w) [bool]((S6-Focus).rid -eq $s6O.rid) } "the focus back on '$s6Opener'" 4
  Start-Sleep -Milliseconds 300
  $s6After = S6-Grab $s6Box $s6Client
  $s6KeyDiff = [int](([Px]::Diff($s6Plain.bmp, $s6Ring.bmp, 0, 0, $s6Plain.w, $s6Plain.h, $STAGE6_RING_DELTA)).Split(",")[0])
  $s6MouseDiff = [int](([Px]::Diff($s6Plain.bmp, $s6After.bmp, 0, 0, $s6Plain.w, $s6Plain.h, $STAGE6_RING_DELTA)).Split(",")[0])
  if ($s6MouseDiff -ge $STAGE6_RING_PIXELS) {
    [Px]::SideBySide($s6Plain.bmp, $s6After.bmp, $STAGE6_RING_DELTA, (Join-Path $out ("mouse-dialog-{0}.png" -f ($s6Page -replace '[^A-Za-z]', ''))))
  }
  foreach ($s6G in @($s6Ring, $s6Plain, $s6After)) { if ($s6G) { $s6G.bmp.Dispose() } }
  S6-Check $s6Id $s6Title ([ordered]@{
    "the opener stayed in place while it was pictured" = $s6Still
    "a click opened a dialog that took the focus" = $s6Took
    "a click on the scrim gave the focus back to '$s6Opener'" = @($s6Back, "it is on $(S6-Short (S6-Focus))")
    "after the keyboard close its ring was drawn ($STAGE6_RING_PIXELS pixels or more changed from unfocused)" = @(($s6KeyDiff -ge $STAGE6_RING_PIXELS), "$s6KeyDiff px")
    "after the click no ring is drawn (fewer than $STAGE6_RING_PIXELS pixels changed from unfocused)" = @(($s6MouseDiff -lt $STAGE6_RING_PIXELS), "$s6MouseDiff px")
  }) "" $s6Proof
}

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  [S6]::Hook()
  Start-Shell "stage6" "" $STAGE6_SWITCH
  $h = Wait-Window; Start-Sleep -Seconds 3
  Request "size 1120 760"
  [void](Bring-Front $h)
  Mouse-Away

  # -Pages: every name asked for has its line here.
  if ($STAGE6_ASKED.Count) {
    S6-Check "pages-asked" "Every page -Pages asked for is on `$STAGE6_PAGES" ([ordered]@{
      "asked: $($STAGE6_ASKED -join ', '); running: $(@($STAGE6_RUN | ForEach-Object { $_.page }) -join ', ')" = @(($STAGE6_UNKNOWN.Count -eq 0), $(if ($STAGE6_UNKNOWN.Count) { "no line for: $($STAGE6_UNKNOWN -join ', '): add it to `$STAGE6_PAGES" } else { "all" }))
    }) "" "K"
  }

  foreach ($s6Line in $STAGE6_RUN) {
    S6-Keyboard-Page $h $s6Line
    # What a screen reader reads on the page.
    $s6Page = $s6Line.page; $s6Slug = $s6Page.ToLower() -replace '[^a-z]', '-'
    S6-Try "S" "names-$s6Slug" "$s6Page`: every element has a name and a role" {
      # A dialog the keyboard checks left open would be read with the page.
      Press Escape; Press Escape; Mouse-Away
      if ((Page-Title $h) -ne $s6Page) { [void](S6-Open-By-Mouse $h $s6Page) }
      if (-not (Find-El $h $s6Page "Group")) { throw "no group named '$s6Page' in the window" }
      # An element that goes away while the tree is read (a closing dialog, a
      # toast) is not the page's: read again, at most three times, and say so.
      $s6Reads = 0
      do {
        if ($s6Reads) { Start-Sleep -Milliseconds 700 }
        $s6Els = @(S6-PageElements $h $s6Page); $s6Reads++
        $s6Away = @($s6Els | Where-Object { $_.type -eq "(went away)" }).Count
      } while ($s6Away -and $s6Reads -lt 3)
      if ($s6Away) { Log "names-$s6Slug`: $s6Away element(s) went away while read $s6Reads times" }
      $s6Lines = @($s6Els | ForEach-Object { "{0} | '{1}' | said as: {2} | focusable: {3} | {4}" -f $_.type, $_.name, $_.said, $_.focusable, ($_.rect -join ",") })
      Set-Content (Join-Path $out "tree-$s6Slug.txt") $s6Lines -Encoding utf8
      # An element that went away on every read is reported, not judged.
      $s6Els = @($s6Els | Where-Object { $_.type -ne "(went away)" })
      $s6Nameless = @($s6Els | Where-Object { -not $_.name } | ForEach-Object { "$($_.type) at $($_.rect -join ',')" })
      $s6Roleless = @($s6Els | Where-Object { $_.type -in @("Custom", "Pane", "Unknown") } | ForEach-Object { "$($_.type) '$($_.name)'" })
      $s6Com = @(Uia-Elements $h)
      $s6Live = @($s6Com | Where-Object { $_.live -ne "off" } | ForEach-Object { "$($_.live): '$($_.name)'" })
      $s6Heads = @($s6Com | Where-Object { $_.heading -gt 0 } | ForEach-Object { "h$($_.heading) '$($_.name)'" })
      $report.pages[$s6Slug].elements = $s6Els.Count; $report.pages[$s6Slug].live = $s6Live; $report.pages[$s6Slug].headings = $s6Heads
      $report.pages[$s6Slug].types = @($s6Els | Group-Object { $_.type } | ForEach-Object { "$($_.Name) $($_.Count)" })
      S6-Check "names-$s6Slug" "$s6Page`: every element has a name and a role" ([ordered]@{
        "$($s6Els.Count) elements in the page's control view (at least one)" = ($s6Els.Count -ge 1)
        "every element named" = @(($s6Nameless.Count -eq 0), $(if ($s6Nameless.Count) { "$($s6Nameless.Count) nameless: " + ($s6Nameless -join "; ") } else { "all" }))
        "every element has a role" = @(($s6Roleless.Count -eq 0), $(if ($s6Roleless.Count) { $s6Roleless -join "; " } else { "all" }))
        "the COM client read the window ($($s6Com.Count) elements)" = ($s6Com.Count -ge $s6Els.Count)
      }) "went away while read ($s6Reads reads): $s6Away; live regions: $(if ($s6Live.Count) { $s6Live -join '; ' } else { 'none' }); headings: $(if ($s6Heads.Count) { $s6Heads -join '; ' } else { 'none' })" "S"
    }
    Save-Report
  }

  # Headings: today's window has the page's title as a level-1 heading and
  # each card's title as a level-2 one (App.tsx, components/layout.tsx).
  # There is no positive control: no element of the window can carry a
  # heading role in Slint 1.19, so a reader that failed to read HeadingLevel
  # would look the same as this known fault. The COM client's other reads
  # (names, LiveSetting) are judged by names-<page> and announce.
  S6-Try "S" "headings" "Every page has headings (its title at level 1, its cards' titles at level 2)" {
    $s6Without = @($STAGE6_RUN | ForEach-Object { $_.page } | Where-Object { $s6S = $_.ToLower() -replace '[^a-z]', '-'; -not ($report.pages[$s6S].headings) })
    S6-Check "headings" "Every page has headings (its title at level 1, its cards' titles at level 2)" ([ordered]@{
      "every one of the $($STAGE6_RUN.Count) pages has a heading" = @(($s6Without.Count -eq 0), $(if ($s6Without.Count) { "none on: " + ($s6Without -join ", ") } else { "all" }))
    }) "no positive control: no element can have a heading role in Slint 1.19, so a broken HeadingLevel read would look the same" "S"
  }

  # A live region's change is announced: Home's error line (assertive) as
  # it appears, heard as UI Automation's LiveRegionChanged event.
  S6-Try "S" "announce" "Home's error line is announced as it appears (LiveRegionChanged, assertive)" {
    $s6Said = "The settings could not be saved."
    if ((Page-Title $h) -ne "Home") { [void](S6-Open-By-Mouse $h "Home") }
    Request "home warnings"
    [void](Wait-Shown $h { param($w) [bool](Find-El $w "Turn on Live transcription" "Button") } "Turn on Live transcription" 10)
    $s6Quiet = Live-Heard $h { param($w) } 1500
    Request "home-fail set $s6Said"
    $s6Btn = Find-El $h "Turn on Live transcription" "Button"
    if (-not $s6Btn) { throw "no 'Turn on Live transcription' button" }
    $s6Heard = Live-Heard $h { param($w) $s6P = Center $s6Btn; Click-At $s6P[0] $s6P[1]; Mouse-Away } 2500
    $s6Line = @($s6Heard | Where-Object { $_.Split("|", 3)[2] -eq $s6Said })
    $s6Shown = [bool](Find-El $h $s6Said "Text")
    S6-Check "announce" "Home's error line is announced as it appears (LiveRegionChanged, assertive)" ([ordered]@{
      "before the click, nothing named '$s6Said' was announced" = @((@($s6Quiet | Where-Object { $_.Split("|", 3)[2] -eq $s6Said }).Count -eq 0), "$($s6Quiet.Count) events while idle")
      "the line shows after the click" = $s6Shown
      "its LiveRegionChanged event was heard" = @(($s6Line.Count -ge 1), "$($s6Heard.Count) events: $($s6Heard -join '; ')")
      "as assertive" = @((@($s6Line | Where-Object { $_.Split("|", 3)[1] -eq "2" }).Count -ge 1), ($s6Line -join "; "))
    }) "" "S"
  }

  # Every sidebar page that has a control to focus is on $STAGE6_PAGES: a
  # page not on it is opened by mouse, and it fails here unless it is a
  # placeholder with nothing to focus. A new page cannot go unchecked.
  S6-Try "K" "every-page-listed" "Every sidebar page with a control to focus is on `$STAGE6_PAGES" {
    S6-Reset $h
    # Developer's entry shows only with developer settings on.
    Request "developer on"; Start-Sleep -Milliseconds 500
    if ((Page-Title $h) -ne "Home") { [void](S6-Open-By-Mouse $h "Home") }
    $s6Entries = @(foreach ($s6E in @(Find-All $h "TabItem")) { try { if (-not (S6-InPage $s6E "Home")) { $s6E.Current.Name } } catch {} })
    $s6Unknown = @($s6Entries | Where-Object { $PAGES -notcontains $_ -and $_ -ne "Developer" })
    $s6Missing = @($STAGE6_BUILT | Where-Object { $s6Entries -notcontains $_ })
    $s6Unlisted = @($s6Entries | Where-Object { $STAGE6_BUILT -notcontains $_ })
    $s6WithControls = New-Object System.Collections.ArrayList; $s6Placeholders = New-Object System.Collections.ArrayList
    foreach ($s6P in $s6Unlisted) {
      $s6M = S6-Open-By-Mouse $h $s6P
      $s6F = @(S6-Focusables $h $s6P)
      if (-not $s6M.ok) { [void]$s6WithControls.Add("'$s6P' did not open (the page says '$($s6M.title)')") }
      elseif ($s6F.Count) { [void]$s6WithControls.Add("'$s6P' has $($s6F.Count) control(s) to focus ($(@($s6F | Select-Object -First 4 | ForEach-Object { "$($_.type) '$($_.name)'" }) -join ', ')): add its line to `$STAGE6_PAGES") }
      else { [void]$s6Placeholders.Add($s6P) }
    }
    S6-Check "every-page-listed" "Every sidebar page with a control to focus is on `$STAGE6_PAGES" ([ordered]@{
      "the sidebar's entries were read ($($s6Entries.Count): $($s6Entries -join ', '))" = ($s6Entries.Count -ge $STAGE6_PAGES.Count)
      "every entry is a page this script knows" = @(($s6Unknown.Count -eq 0), $(if ($s6Unknown.Count) { "unknown: " + ($s6Unknown -join ", ") } else { "all" }))
      "every listed page has an entry" = @(($s6Missing.Count -eq 0), $(if ($s6Missing.Count) { "no entry: " + ($s6Missing -join ", ") } else { "all" }))
      "every page not on the list is a placeholder with nothing to focus" = @(($s6WithControls.Count -eq 0), $(if ($s6WithControls.Count) { $s6WithControls -join "; " } else { "placeholders: $(if ($s6Placeholders.Count) { $s6Placeholders -join ', ' } else { 'none' })" }))
    }) "" "K"
  }
  Stop-Shell
  Save-Report

  # The About lane's lost keys (pull request #236, "Takeover diagnosis"):
  # keyboard Enter into a page that left Slint's keyboard focus at none
  # (the placeholder pages did, by taking the focused control away), mouse
  # clicks into two other pages, then keys. Every page is built now, so no
  # page leaves the focus at none by itself: the `focus-none` proof request
  # puts the window in that state on purpose, after the Enter, and the
  # window's own focus report (`focus-report`, not UI Automation) must say
  # "none" before the keys go. Only Tab keys are judged for loss here.
  S6-Try "K" "lost-keys" "Keys still arrive after Enter into a page with Slint's focus at none, and clicks into two more" {
    Start-Shell "lost-keys" "" $STAGE6_SWITCH
    $h = Wait-Window; Start-Sleep -Seconds 3
    Request "size 1120 760"
    [void](Bring-Front $h)
    $s6P1 = $STAGE6_LOST_KEYS[0]; $s6P2 = $STAGE6_LOST_KEYS[1]; $s6P3 = $STAGE6_LOST_KEYS[2]
    $s6LostBefore = $report.keys.lost; $s6ResentBefore = $report.keys.resent; $s6SentBefore = $report.keys.sent
    $s6Steps = New-Object System.Collections.ArrayList
    $s6Open = S6-Open-By-Keys $h $s6P1
    $s6Natural = (S6-SlintState).focus
    Request "focus-none"
    $s6None = (S6-SlintState).focus
    [void]$s6Steps.Add("Enter opened '$($s6Open.title)' (Tab went $($s6Open.path)); Slint's focus then: $s6Natural; after focus-none: $s6None; $([S6]::State([IntPtr]$h))")
    $s6Clicks = [ordered]@{}
    foreach ($s6P in @($s6P2, $s6P3)) {
      $s6M = S6-Open-By-Mouse $h $s6P
      $s6Clicks[$s6P] = $s6M
      [void]$s6Steps.Add("a click opened '$($s6M.title)'; the focus is $(S6-Short (S6-Focus))")
    }
    # Then keys: Tab, one at a time, each judged.
    $s6Arrived = 0; $s6Tabs = 12
    $s6Prev = (S6-Focus).rid
    for ($s6I = 0; $s6I -lt $s6Tabs; $s6I++) {
      $s6K = S6-Key "Tab" @() $s6Prev $h "lost-keys Tab $($s6I + 1)"
      if ($s6K.moved) { $s6Arrived++ }
      $s6Prev = $s6K.f.rid
      [void]$s6Steps.Add("Tab $($s6I + 1): $(if ($s6K.moved) { 'moved to' } else { 'did not move, on' }) $(S6-Short $s6K.f)")
    }
    # And straight after the state itself: Enter into the third page, the
    # focus at none again, then one Tab.
    $s6Again = S6-Open-By-Keys $h $s6P3
    Request "focus-none"
    $s6None2 = (S6-SlintState).focus
    $s6K2 = S6-Key "Tab" @() (S6-Focus).rid $h "lost-keys after Enter into $s6P3 with the focus at none"
    [void]$s6Steps.Add("Enter opened '$($s6Again.title)'; after focus-none: $s6None2; then Tab $(if ($s6K2.moved) { 'moved to' } else { 'did not move, on' }) $(S6-Short $s6K2.f)")
    $s6Lost = $report.keys.lost - $s6LostBefore; $s6Resent = $report.keys.resent - $s6ResentBefore
    Stop-Shell
    S6-Check "lost-keys" "Keys still arrive after Enter into a page with Slint's focus at none, and clicks into two more" ([ordered]@{
      "Enter opened '$s6P1'" = @($s6Open.ok, "the page says '$($s6Open.title)'")
      "Slint's focus was at none after it (#236's state, by focus-none)" = @(($s6None -eq "none"), "the window said '$s6None'")
      "a click opened '$s6P2'" = @($s6Clicks[$s6P2].ok, "the page says '$($s6Clicks[$s6P2].title)'")
      "a click opened '$s6P3'" = @($s6Clicks[$s6P3].ok, "the page says '$($s6Clicks[$s6P3].title)'")
      "every one of the $s6Tabs Tabs after the clicks moved the focus" = @(($s6Arrived -eq $s6Tabs), "$s6Arrived arrived")
      "Enter opened '$s6P3' a second time" = @($s6Again.ok, "the page says '$($s6Again.title)'")
      "Slint's focus was at none again" = @(($s6None2 -eq "none"), "the window said '$s6None2'")
      "the Tab after it moved the focus" = $s6K2.moved
      "no key lost ($s6Lost lost, $s6Resent resent, of $($report.keys.sent - $s6SentBefore) sent)" = ($s6Lost -eq 0)
    }) ($s6Steps -join " | ") "K"
  }
  Save-Report

  # High Contrast Black: a page by mouse, drawn, the Tab round with the focus
  # drawn, and its dialog with Escape ($STAGE6_CONTRAST).
  $s6Set = [W]::HighContrast($true); Start-Sleep -Seconds 3
  try {
    Note "High Contrast Black turned on: $([W]::HighContrastOn()) (asked: $s6Set)"
    Start-Shell "high-contrast" "" $STAGE6_SWITCH
    $h = Wait-Window; Start-Sleep -Seconds 3
    Request "size 1120 760"
    [void](Bring-Front $h)
    foreach ($s6Line in $STAGE6_CONTRAST) { S6-Keyboard-Page $h $s6Line -contrast; Save-Report }
    Stop-Shell
  } finally { [void][W]::HighContrast($false); Start-Sleep -Seconds 2 }
  # Every page of the run is accounted for: its High Contrast round ran (its
  # window was judged), or it is left to the nightly run and reported so.
  foreach ($s6Line in $STAGE6_CONTRAST_LEFT) {
    $s6Slug = $s6Line.page.ToLower() -replace '[^a-z]', '-'
    Check "H" "contrast-$s6Slug" "$($s6Line.page) in High Contrast" "nightly" "not checked in this run: left to the nightly run (-ContrastEveryPage)"
  }
  $s6Ran = @($STAGE6_CONTRAST | ForEach-Object { $_.page } | Where-Object { $s6D = "drawn-" + ($_.ToLower() -replace '[^a-z]', '-') + "-hc"; @($report.checks | Where-Object { $_.id -eq $s6D }).Count })
  S6-Check "contrast-pages" "Every page's High Contrast round ran or is left to the nightly run" ([ordered]@{
    "at least one page was checked" = @(($s6Ran.Count -ge 1), "checked: $($s6Ran -join ', ')")
    "checked and left add up to the run's $(@($STAGE6_RUN).Count) page(s)" = @((($s6Ran.Count + $STAGE6_CONTRAST_LEFT.Count) -eq @($STAGE6_RUN).Count), "$($s6Ran.Count) checked, $($STAGE6_CONTRAST_LEFT.Count) left to the nightly run$(if ($STAGE6_CONTRAST_LEFT.Count) { ': ' + (@($STAGE6_CONTRAST_LEFT | ForEach-Object { $_.page }) -join ', ') })")
  }) "" "H"
  [S6]::Unhook()
}

try {
  $os = Get-CimInstance Win32_OperatingSystem
  $report.machine.os = "$($os.Caption) $($os.Version)"
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null; Start-Sleep -Seconds 2 } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
  $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $report.machine.screen = "$($screen.Width)x$($screen.Height)"
  Log "machine: $($report.machine.os), screen $($report.machine.screen); pages checked: $(@($STAGE6_RUN | ForEach-Object { $_.page }) -join ', ')$(if ($STAGE6_ASKED.Count) { " (-Pages $($STAGE6_ASKED -join ','))" } else { ' (every page)' }); not on the list (every-page-listed judges them): $(if ($STAGE6_PLACEHOLDERS.Count) { $STAGE6_PLACEHOLDERS -join ', ' } else { 'none' })"
  Run-Proofs
}
catch {
  Note "the run stopped: $($_.Exception.Message) at $($_.InvocationInfo.PositionMessage)"
  $report.stopped = "$($_.Exception.Message)"
  try { if ($script:proc) { Stop-Shell } } catch {}
}
finally {
  try { if ([W]::HighContrastOn()) { [void][W]::HighContrast($false) } } catch {}
  Save-Report
}

$failed = @($report.checks | Where-Object { $_.result -eq "fail" })
$known = @($report.checks | Where-Object { $_.result -eq "known" })
$notRun = @($report.checks | Where-Object { $_.result -eq "not-run" })
$nightly = @($report.checks | Where-Object { $_.result -eq "nightly" })
Log "$($report.checks.Count) checks: $(@($report.checks | Where-Object { $_.result -eq 'pass' }).Count) passed, $($failed.Count) failed, $($known.Count) known faults, $($notRun.Count) not run, $($nightly.Count) left to the nightly run"
Log "keys: $($report.keys.sent) sent, $($report.keys.lost) lost, $($report.keys.resent) resent"
foreach ($f in $known) { Log "KNOWN $($f.proof) $($f.id): $($f.evidence)" }
foreach ($f in $failed) { Log "FAILED $($f.proof) $($f.id): $($f.evidence)" }
foreach ($f in $notRun) { Log "NOT RUN $($f.proof) $($f.id): $($f.evidence)" }
if ($report.stopped) { Log "the run stopped early: $($report.stopped)"; exit 1 }
# A check that did not run (over the time limit, or stopped) is no pass.
if ($failed.Count -or $notRun.Count) { exit 1 }
exit 0
