# The Stage 4 proofs of the native Hotkeys page (docs/PARITY.md, "Hotkeys,
# behavior by behavior"), on a hosted Windows runner, driven with real keys
# and mouse (SendInput) and read back through UI Automation and the screen.
#
# Two kinds of shell run here, and only the second takes a real global hotkey:
#
#   * The release exe's real window on the fixture Hotkeys engine
#     (`--frame-proof`, no `--hotkeys`): the shortcuts and choices kept in
#     memory, nothing registered with Windows, every command it hears written
#     to hotkeys-calls.txt. Every behavior of today's page is proved here.
#   * A shell on the real engine (no `--frame-proof`), once with `--hotkeys`
#     (R: a bound key pressed while recording is recorded and does not fire;
#     it fires again once recording ends; the two keys of all-day listening
#     are free for another program until its setup is clicked through, and
#     Scribe's from that moment and at the next start) and once without (the
#     page with hotkeys off). It runs on this throwaway runner only, is killed
#     when its checks end, and `clean` then proves, by registering each
#     shortcut itself, that no hotkey is left registered.
#
#   H  every behavior of today's page: a new shortcut recorded for each
#      action, Escape and a press elsewhere ending a recording, a shortcut
#      Windows refuses shown on its row, Press and Release, Reset to
#      defaults, Refresh after a failed read, the hold-to-talk note; and
#      Clear, which takes a shortcut away (not in today's app); the two rows
#      of all-day listening before its setup;
#   K  every control named for a screen reader, Tab order and Shift+Tab back;
#   R  the real engine: recording does not fire the bound key, the keys of
#      all-day listening before and after its setup, one of them held by
#      another program (this script) when the setup ends, hotkeys off (on this
#      page and on Home's Hotkeys card);
#   M  memory: the window open on Home, the page open, left, and the window
#      closed.
#
# Not provable here: a shortcut another program holds, recorded on the real
# engine. Windows gives such a key to the program that registered it, so the
# page never sees it pressed; the refusal and its words are proved on the fixture
# (`refused`), and the engine's own refusal in crates/scribe-core.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\hotkeys.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out hotkeys-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "hotkeys-out",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "hotkeys.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-hotkeys-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Timeline", "Stats", "Transcribe a file", "Dictation", "Words", "Microphone", "Listening", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
$LOG_NAME = "hotkeys.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# The keys the kit does not know: digits, and the letters of today's
# defaults (a virtual-key code is the key's ASCII for these).
foreach ($d in 0..9) { $KEYS["D$d"] = 0x30 + $d }
foreach ($c in @("F", "V", "X", "R", "L")) { $KEYS[$c] = [int][char]$c }

# A shortcut registered by this script itself (RegisterHotKey, on this
# thread, which never pumps messages): proves that a shortcut is free, and
# that the shell left none behind.
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class HK {
  [DllImport("user32.dll", SetLastError=true)] static extern bool RegisterHotKey(IntPtr h, int id, uint mods, uint vk);
  [DllImport("user32.dll", SetLastError=true)] static extern bool UnregisterHotKey(IntPtr h, int id);
  public static string Probe(int id, uint mods, uint vk) {
    if (!RegisterHotKey(IntPtr.Zero, id, mods, vk)) return "held (error " + Marshal.GetLastWin32Error() + ")";
    UnregisterHotKey(IntPtr.Zero, id);
    return "free";
  }
  // Keeps it, as another program does, until Release.
  public static bool Hold(int id, uint mods, uint vk) { return RegisterHotKey(IntPtr.Zero, id, mods, vk); }
  public static bool Release(int id) { return UnregisterHotKey(IntPtr.Zero, id); }
}
"@

# ---- the page ------------------------------------------------------------------
# The rows in today's order: name, the engine's name for the action, and the
# shortcut as the page shows it on Windows (`formatHotkey`).
$HK_ROWS = @(
  , @("Hold to talk", "hold_to_talk", "Ctrl + Win")
  , @("Toggle dictation", "toggle_dictation", "~ (tilde)")
  , @("Paste last transcript", "paste_last_transcript", "Ctrl + Alt + V")
  , @("Paste last audio", "paste_last_audio", "Ctrl + Alt + A")
  , @("Paste last note", "paste_last_note", "Ctrl + Alt + Q")
  , @("Open Scribe", "open_dashboard", "Ctrl + Alt + F")
  , @("Discard recording", "discard_dictation", "Ctrl + Alt + X")
  , @("Transform selection", "transform_selection", "Ctrl + Alt + R")
  , @("All-day listening", "toggle_listening", "Ctrl + Alt + L")
  , @("Delete the last 10 minutes", "delete_last_minutes", "Ctrl + Alt + Backspace")
)
# The rows whose shortcut can be taken away.
$HK_CLEARS = @("Paste last audio", "Paste last note", "All-day listening", "Delete the last 10 minutes")
$REFUSED = "Could not register the hotkey. Another app may be using it; choose a different shortcut."
$HOLD_NOTE = "Hold-to-talk release is tracked by a native key watcher, so modifier-only chords like Ctrl+Shift work for holding."
$STATUS_FAILED = "The hotkey registration status could not be read."
# The two rows of all-day listening before its setup.
$LISTENING_LINE = "Works once all-day listening is set up"
function Calls { $f = Join-Path $script:dataDir "hotkeys-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Times([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
function Heard([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the Hotkeys engine to hear '$call'" { (Times $call) -ge $count } 10); $true } catch { $false }
}
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Texts($h) { @(Find-All $h "Text" | ForEach-Object { try { $_.Current.Name } catch {} }) }
# How many rows say $LISTENING_LINE. A row's line is its description, which
# only the COM client reads.
function Waiting-Rows($h) { @(Uia-Elements $h | Where-Object { $_.description -eq $LISTENING_LINE }).Count }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# The shortcut button of a row: named "<row>: <shortcut>. Click to change.",
# or while it records "Capturing new keys for <row>. Press Escape to cancel".
function Bind-El($h, [string]$label) {
  foreach ($e in (All-Els $h)) {
    try {
      if ((Type-Name $e) -eq "Button") {
        $n = $e.Current.Name
        if ($n.StartsWith("${label}: ") -or $n -eq "Capturing new keys for $label. Press Escape to cancel") { return $e }
      }
    } catch {}
  }
  $null
}
function Bind-Name($h, [string]$label) { $e = Bind-El $h $label; if ($e) { $e.Current.Name } else { "" } }
function Bound-Name([string]$label, [string]$shown) { "${label}: $shown. Click to change." }
function Capturing-Name([string]$label) { "Capturing new keys for $label. Press Escape to cancel" }
function Is-Bound($h, [string]$label, [string]$shown) {
  [bool](Wait-Shown $h { param($w) [bool]((Bind-Name $h $label) -eq (Bound-Name $label $shown)) } "'$label' to show '$shown'" 8)
}
function Is-Recording($h, [string]$label) {
  [bool](Wait-Shown $h { param($w) [bool]((Bind-Name $h $label) -eq (Capturing-Name $label)) } "'$label' to record" 8)
}
# Press or Release of a row: the tab of that name inside the row's box.
function Trigger-El($h, [string]$label, [string]$option) {
  $row = Find-El $h $label "Group"
  if (-not $row) { return $null }
  $r = Rect-Of $row
  foreach ($e in (All-Els $h)) {
    try {
      if ((Type-Name $e) -eq "TabItem" -and $e.Current.Name -eq $option) {
        $c = Center $e
        if ($c[0] -ge $r.x -and $c[0] -le $r.x + $r.w -and $c[1] -ge $r.y -and $c[1] -le $r.y + $r.h) { return $e }
      }
    } catch {}
  }
  $null
}
# Clear, on a row of $HK_CLEARS.
function Clear-El($h, [string]$label) { Btn $h "Clear the shortcut of $label" }
function Chosen($e) { if ($e) { [bool](Describe $e).selected } else { $false } }
# The page opened fresh (another page first, so its state starts over), the
# fixture on Local AI on so Transform selection registers and with all-day
# listening set up, and, with -Reset, on today's defaults.
function Fresh-Page($h, [switch]$Reset) {
  Open-Page $h "Home"
  Request "hotkeys-local-ai on"
  Request "hotkeys-listening on"
  Open-Page $h "Hotkeys"
  [void](Wait-Shown $h { param($w) [bool](Bind-El $h "Hold to talk") } "the rows" 15)
  if ($Reset) {
    $n = Times "reset"
    Click-El (Btn $h "Reset to defaults"); [void](Heard "reset" ($n + 1))
    [void](Is-Bound $h "Open Scribe" "Ctrl + Alt + F")
  }
  Mouse-Away
}
# Focus at the top of the window, as a person who has just opened the page
# (Ctrl+K and Escape: the settings search is the stop before the page).
function Focus-Top { Press K @("Ctrl"); Press Escape }

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "hotkeys"
  $h = Wait-Window; Start-Sleep -Seconds 3
  [void](Bring-Front $h)
  # Tall enough for all ten rows, at the top of the screen.
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 400, 8, 0, 0, 0x0001 -bor 0x0004)
  Request "size 1120 1000"
  Fresh-Page $h

  Try-Check "H" "rows" "The ten rows in order with their shortcuts, Press and Release, the toolbar and the hold note" {
    Dump-Tree $h "hotkeys-default"
    Shot-Client $h "hotkeys-default" | ForEach-Object { $_.Dispose() }
    $facts = [ordered]@{}
    $facts["the engine was asked for the hotkeys and their status"] = [bool]((Heard "stored") -and (Heard "status"))
    foreach ($row in $HK_ROWS) {
      $facts["row '$($row[0])' is a group"] = [bool](Find-El $h $row[0] "Group")
      $facts["'$($row[0])' shows $($row[2])"] = @([bool]((Bind-Name $h $row[0]) -eq (Bound-Name $row[0] $row[2])), "the button is named '$(Bind-Name $h $row[0])'")
    }
    $facts["Reset to defaults and Refresh are there"] = [bool]((Btn $h "Reset to defaults") -and (Btn $h "Refresh"))
    foreach ($row in $HK_ROWS[1..9]) {
      $press = Trigger-El $h $row[0] "Press"; $release = Trigger-El $h $row[0] "Release"
      $wantRelease = ($row[0] -eq "Toggle dictation")
      $facts["'$($row[0])' has Press and Release, $(if ($wantRelease) { 'Release' } else { 'Press' }) chosen"] = [bool]($press -and $release -and (Chosen $release) -eq $wantRelease -and (Chosen $press) -eq (-not $wantRelease))
    }
    foreach ($row in $HK_ROWS) {
      $can = $row[0] -in $HK_CLEARS
      $facts["'$($row[0])' has $(if ($can) { 'a' } else { 'no' }) Clear"] = [bool]([bool](Clear-El $h $row[0]) -eq $can)
    }
    $facts["Hold to talk has no Press and Release"] = [bool](-not (Trigger-El $h "Hold to talk" "Press"))
    $facts["the hold-to-talk note is on the page"] = [bool](Has-Text $h $HOLD_NOTE)
    Check-All "rows" "The ten rows in order with their shortcuts, Press and Release, the toolbar and the hold note" $facts "the lines under the names are accessible descriptions, which UI Automation's HelpText does not carry; tests/hotkeys.rs checks them headless" "H"
  }

  Try-Check "H" "before-setup" "Before all-day listening is set up its two rows say when they work, and can be changed and cleared" {
    Open-Page $h "Home"
    Request "hotkeys-listening off"
    Open-Page $h "Hotkeys"
    [void](Wait-Shown $h { param($w) [bool]((Waiting-Rows $w) -eq 2) } "the two rows' line" 15)
    Mouse-Away
    Shot-Client $h "hotkeys-before-setup" | ForEach-Object { $_.Dispose() }
    $said = @(Texts $h)
    $lines = Waiting-Rows $h
    $bad = @($said | Where-Object { $_ -like "Not registered*" -or $_ -like "Could not register*" })
    $facts = [ordered]@{
      "both rows say '$LISTENING_LINE'" = @([bool]($lines -eq 2), "$lines such lines")
      "no row says that it is not registered" = @([bool]($bad.Count -eq 0), $(if ($bad.Count) { $bad -join " | " } else { "none" }))
    }
    foreach ($row in $HK_ROWS[8..9]) {
      $facts["'$($row[0])' shows $($row[2]) and has a Clear"] = [bool]((Bind-Name $h $row[0]) -eq (Bound-Name $row[0] $row[2]) -and (Clear-El $h $row[0]))
    }
    Click-El (Bind-El $h "All-day listening"); [void](Is-Recording $h "All-day listening")
    Press "D9" @("Ctrl", "Alt")
    $facts["it takes another shortcut"] = [bool]((Heard "rebind toggle_listening=Ctrl+Alt+9") -and (Is-Bound $h "All-day listening" "Ctrl + Alt + 9"))
    Click-El (Clear-El $h "All-day listening"); Mouse-Away
    $facts["and can be left without one"] = [bool]((Heard "rebind toggle_listening=") -and (Wait-Shown $h { param($w) [bool]((Bind-Name $h "All-day listening") -eq "All-day listening: Not set. Click to set.") } "the row to say Not set" 8))
    $n = Times "reset"
    Click-El (Btn $h "Reset to defaults"); [void](Heard "reset" ($n + 1))
    $facts["Reset to defaults gives Ctrl + Alt + L again"] = [bool](Is-Bound $h "All-day listening" "Ctrl + Alt + L")
    Check-All "before-setup" "Before all-day listening is set up its two rows say when they work, and can be changed and cleared" $facts "" "H"
    Fresh-Page $h
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "TabItem", "TabList", "Group", "CheckBox", "ComboBox") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    # Slint's tab list reaches UI Automation as some control type; it is
    # found by its name, whatever the type, and the types are recorded.
    $lists = @(All-Els $h | Where-Object { try { $_.Current.Name -eq "Act on key press or release" } catch { $false } })
    $listTypes = @($lists | ForEach-Object { Type-Name $_ } | Sort-Object -Unique)
    Check-All "names" "Every control has a name a screen reader reads" ([ordered]@{
      "no control is nameless" = @([bool]($nameless.Count -eq 0), $(if ($nameless.Count) { 'nameless: ' + ($nameless -join '; ') } else { 'none nameless' }))
      "nine Press and Release choices are named 'Act on key press or release'" = @([bool]($lists.Count -eq 9), "found $($lists.Count), control type $($listTypes -join ', ')")
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in today's order, each in view, and Shift+Tab walks it back" {
    # In the window as it opens, where the last rows have to scroll into view.
    Request "size 1120 760"
    Fresh-Page $h -Reset
    $client = Client $h
    Focus-Top
    $stops = New-Object System.Collections.ArrayList; $outOfView = New-Object System.Collections.ArrayList
    [void](Tab-To $h "Reset to defaults")
    [void]$stops.Add("Reset to defaults")
    for ($i = 0; $i -lt 40; $i++) {
      Press Tab; $f = Focused
      [void]$stops.Add($f.name)
      $r = [ordered]@{ x = $f.rect[0]; y = $f.rect[1]; w = $f.rect[2]; h = $f.rect[3] }
      if ($f.name -ne "Minimize" -and $f.type -ne "(none)" -and -not ($r.x -ge $client.x - 1 -and $r.y -ge $client.y - 1 -and ($r.x + $r.w) -le ($client.x + $client.w + 1) -and ($r.y + $r.h) -le ($client.y + $client.h + 1))) { [void]$outOfView.Add("$(Short $f) at $($f.rect -join ',')") }
      if ($f.name -eq "Minimize" -or $f.type -eq "(none)") { break }
    }
    $page = @($stops | Where-Object { $_ -ne "Minimize" -and $_ -ne "(none)" })
    $binds = @($page | Where-Object { $_ -like "*Click to change.*" })
    $wantBinds = @($HK_ROWS | ForEach-Object { Bound-Name $_[0] $_[2] })
    # Today's order: Reset to defaults, Refresh, then each row's Press and
    # Release (not Hold to talk's) before its shortcut.
    $inOrder = ($binds -join "|") -eq ($wantBinds -join "|")
    $firstTwo = $page.Count -ge 2 -and $page[0] -eq "Reset to defaults" -and $page[1] -eq "Refresh"
    $choices = @($page | Where-Object { $_ -in @("Press", "Release") }).Count
    $clears = @($page | Where-Object { $_ -like "Clear the shortcut of *" }).Count
    # Back: Shift+Tab from where the walk ended (the title bar) to Reset to
    # defaults, one key at a time; the stops are the forward ones in reverse.
    $back = New-Object System.Collections.ArrayList
    [void]$back.Add((Focused).name)
    for ($i = 0; $i -lt 40; $i++) {
      Press Tab @("Shift"); $f = Focused; [void]$back.Add($f.name)
      if ($f.name -eq "Reset to defaults") { break }
    }
    $forward = @($stops); [array]::Reverse($forward)
    Set-Content (Join-Path $out "tab-stops.txt") (@("forward") + $stops + @("", "back") + $back) -Encoding utf8
    Check-All "tab-order" "Tab reaches every control in today's order, each in view, and Shift+Tab walks it back" ([ordered]@{
      "Reset to defaults then Refresh come first" = [bool]$firstTwo
      "the ten shortcut buttons follow in order" = [bool]$inOrder
      "the nine rows with a choice give Press and Release a stop each" = @([bool]($choices -eq 9), "$choices stops named Press or Release")
      "Clear is a stop on the four rows that have it" = @([bool]($clears -eq 4), "$clears stops named Clear the shortcut of ...")
      "the page is left for the title bar after the last shortcut" = [bool]($stops[$stops.Count - 1] -eq "Minimize" -and $page[$page.Count - 1] -eq (Bound-Name "Delete the last 10 minutes" "Ctrl + Alt + Backspace"))
      "every stop is in view" = @([bool]($outOfView.Count -eq 0), $(if ($outOfView.Count) { $outOfView -join '; ' } else { 'none out of view' }))
      "Shift+Tab walks the same stops back" = @([bool](($back -join "|") -eq ($forward -join "|")), "back: $($back -join ' > ')")
    }) "forward: $($stops -join ' > ')" "K"
  }

  Try-Check "H" "record-mouse" "A click on each shortcut records the keys pressed and saves them for that action" {
    Request "size 1120 1000"
    Fresh-Page $h -Reset
    $facts = [ordered]@{}
    $digit = 1
    foreach ($row in $HK_ROWS) {
      $label = $row[0]; $ev = $row[1]; $shown = "Ctrl + Alt + $digit"; $want = "Ctrl+Alt+$digit"
      $suspends = Times "suspend"; $rebinds = @(Calls | Where-Object { $_ -like "rebind *" }).Count
      Click-El (Bind-El $h $label)
      $facts["$label records after a click"] = [bool](Is-Recording $h $label)
      $facts["$label released the hotkeys for it"] = [bool](Heard "suspend" ($suspends + 1))
      Press "D$digit" @("Ctrl", "Alt")
      $facts["$label saved $want"] = [bool](Heard "rebind $ev=$want")
      $facts["$label shows $shown"] = [bool](Is-Bound $h $label $shown)
      $facts["$label saved exactly once"] = @([bool](@(Calls | Where-Object { $_ -like "rebind *" }).Count -eq $rebinds + 1), "rebind lines now $(@(Calls | Where-Object { $_ -like 'rebind *' }).Count)")
      $digit = ($digit + 1) % 10
    }
    Mouse-Away
    Shot-Client $h "hotkeys-recorded" | ForEach-Object { $_.Dispose() }
    Check-All "record-mouse" "A click on each shortcut records the keys pressed and saves them for that action" $facts "" "H"
  }

  Request "size 1120 760"

  Try-Check "H" "record-keyboard" "Tab to a shortcut and Enter or Space records; Escape ends it with nothing saved" {
    Fresh-Page $h -Reset
    Focus-Top
    $bound = Bound-Name "Paste last transcript" "Ctrl + Alt + V"
    [void](Tab-To $h $bound)
    $suspends = Times "suspend"; $rebinds = @(Calls | Where-Object { $_ -like "rebind *" }).Count; $resumes = Times "resume"
    Press Enter
    $enter = [bool](Is-Recording $h "Paste last transcript")
    $held = Heard "suspend" ($suspends + 1)
    Press Escape
    $escaped = [bool](Is-Bound $h "Paste last transcript" "Ctrl + Alt + V")
    $resumed = Heard "resume" ($resumes + 1)
    Press Space
    $space = [bool](Is-Recording $h "Paste last transcript")
    Press Escape
    $again = [bool](Is-Bound $h "Paste last transcript" "Ctrl + Alt + V")
    # The key that started a recording, held down, must not end it: a held
    # Enter repeats, and only the first press counts.
    Check-All "record-keyboard" "Tab to a shortcut and Enter or Space records; Escape ends it with nothing saved" ([ordered]@{
      "Enter on the shortcut starts recording" = $enter
      "the hotkeys were released for it" = [bool]$held
      "Escape ends it and the shortcut is as it was" = $escaped
      "the released hotkeys were registered again" = [bool]$resumed
      "Space on the shortcut starts recording too" = $space
      "Escape ends that one as well" = $again
      "nothing was saved" = @([bool](@(Calls | Where-Object { $_ -like "rebind *" }).Count -eq $rebinds), "rebind lines: $(@(Calls | Where-Object { $_ -like 'rebind *' }).Count) (were $rebinds)")
    }) "" "H"
  }

  Try-Check "H" "record-ends" "A second click, a press on blank space, on a row's words and on another page's control end a recording with nothing saved" {
    Fresh-Page $h -Reset
    $rebinds = @(Calls | Where-Object { $_ -like "rebind *" }).Count
    $facts = [ordered]@{}
    $n = Times "resume"
    Click-El (Bind-El $h "Open Scribe"); $facts["a click starts recording"] = [bool](Is-Recording $h "Open Scribe")
    Click-El (Bind-El $h "Open Scribe"); $facts["a second click on the button ends it"] = [bool](Is-Bound $h "Open Scribe" "Ctrl + Alt + F")
    $facts["it registered the hotkeys again"] = [bool](Heard "resume" ($n + 1))
    # As a hand clicks, with the button held a moment: the page can scroll, so
    # it keeps a press back for 100 ms.
    $n = Times "suspend"
    Click-El (Bind-El $h "Open Scribe"); [void](Is-Recording $h "Open Scribe")
    $p = Center (Bind-El $h "Open Scribe")
    [K]::MouseTo($p[0], $p[1]); Start-Sleep -Milliseconds 60
    [K]::MouseButton($true); Start-Sleep -Milliseconds 250; [K]::MouseButton($false)
    $facts["a slow second click ends it too"] = [bool](Is-Bound $h "Open Scribe" "Ctrl + Alt + F")
    Start-Sleep -Milliseconds 400
    $facts["and starts no other"] = @([bool]((Times "suspend") -eq $n + 1 -and (Bind-Name $h "Open Scribe") -eq (Bound-Name "Open Scribe" "Ctrl + Alt + F")), "released for a recording $((Times 'suspend') - $n) time(s)")
    $n = Times "resume"
    Click-El (Bind-El $h "Open Scribe")
    [void](Is-Recording $h "Open Scribe")
    # The toolbar's blank space, between Refresh and its "Global shortcuts".
    $bar = Rect-Of (Btn $h "Reset to defaults"); $wide = Rect-Of (Find-El $h "Hold to talk" "Group")
    Click-At ($wide.x + [int]($wide.w / 2)) ($bar.y + [int]($bar.h / 2))
    $facts["a press on the toolbar's blank space ends it"] = [bool](Is-Bound $h "Open Scribe" "Ctrl + Alt + F")
    $facts["that registered the hotkeys again"] = [bool](Heard "resume" ($n + 1))
    $n = Times "resume"
    Click-El (Bind-El $h "Open Scribe")
    [void](Is-Recording $h "Open Scribe")
    $row = Rect-Of (Find-El $h "Discard recording" "Group")
    Click-At ($row.x + [int]($row.w * 0.55)) ($row.y + [int]($row.h / 2))
    $facts["a press on another row's blank space ends it"] = [bool](Is-Bound $h "Open Scribe" "Ctrl + Alt + F")
    $facts["that registered the hotkeys again"] = [bool](Heard "resume" ($n + 1))
    $n = Times "resume"
    Click-El (Bind-El $h "Open Scribe")
    [void](Is-Recording $h "Open Scribe")
    Click-El (Entry $h "About")
    $facts["leaving for another page ends it"] = [bool](Wait-Shown $h { param($w) [bool]((Page-Title $h) -eq "About") } "the About page" 10)
    $facts["leaving registered the hotkeys again"] = [bool](Heard "resume" ($n + 1))
    Open-Page $h "Hotkeys"
    $facts["the page reopens with nothing recording"] = [bool](Is-Bound $h "Open Scribe" "Ctrl + Alt + F")
    $facts["nothing was saved"] = @([bool](@(Calls | Where-Object { $_ -like "rebind *" }).Count -eq $rebinds), "rebind lines: $(@(Calls | Where-Object { $_ -like 'rebind *' }).Count) (were $rebinds)")
    Check-All "record-ends" "A second click, a press on blank space, on a row's words and on another page's control end a recording with nothing saved" $facts "" "H"
  }

  Try-Check "H" "refused" "A shortcut Windows refuses is shown on its row in today's words and the working one is kept" {
    Fresh-Page $h -Reset
    Request "hotkeys-refuse Ctrl+Alt+7"
    Click-El (Bind-El $h "Discard recording"); [void](Is-Recording $h "Discard recording")
    Press "D7" @("Ctrl", "Alt")
    $heard = Heard "rebind discard_dictation=Ctrl+Alt+7"
    $said = [bool](Wait-Shown $h { param($w) [bool](Has-Text $h $REFUSED) } "the refusal on the row" 10)
    Shot-Client $h "hotkeys-refused" | ForEach-Object { $_.Dispose() }
    $kept = Is-Bound $h "Discard recording" "Ctrl + Alt + X"
    # The next change on the row clears it: record a free shortcut.
    Click-El (Bind-El $h "Discard recording"); [void](Is-Recording $h "Discard recording")
    Press "D8" @("Ctrl", "Alt")
    $saved = Heard "rebind discard_dictation=Ctrl+Alt+8"
    $cleared = [bool](Wait-Shown $h { param($w) [bool](-not (Has-Text $h $REFUSED)) } "the refusal to go" 10)
    Check-All "refused" "A shortcut Windows refuses is shown on its row in today's words and the working one is kept" ([ordered]@{
      "the engine heard the refused shortcut" = [bool]$heard
      "the row says '$REFUSED'" = [bool]$said
      "the shortcut that worked is kept: Ctrl + Alt + X" = [bool]$kept
      "a free shortcut is saved afterwards" = [bool]$saved
      "and the refusal goes" = [bool]$cleared
    }) "" "H"
  }

  Try-Check "H" "triggers" "Press and Release save the row's choice, and only that row's" {
    Fresh-Page $h -Reset
    $facts = [ordered]@{}
    $triggersBefore = @(Calls | Where-Object { $_ -like "trigger *" }).Count
    Click-El (Trigger-El $h "Paste last transcript" "Release")
    $facts["a click on Release saves it for Paste last transcript"] = [bool](Heard "trigger paste_last_transcript=release")
    $facts["Release is chosen there"] = [bool](Wait-Shown $h { param($w) [bool](Chosen (Trigger-El $h "Paste last transcript" "Release")) } "Release chosen" 8)
    $facts["Open Scribe is untouched"] = [bool](-not (Chosen (Trigger-El $h "Open Scribe" "Release")) -and (Chosen (Trigger-El $h "Open Scribe" "Press")))
    Click-El (Trigger-El $h "Paste last transcript" "Press")
    $facts["a click on Press puts it back"] = [bool](Heard "trigger paste_last_transcript=press")
    Click-El (Trigger-El $h "Toggle dictation" "Press")
    $facts["Toggle dictation's own Press is saved"] = [bool](Heard "trigger toggle_dictation=press")
    $facts["its line now says it acts on press"] = [bool](Wait-Shown $h { param($w) [bool](Chosen (Trigger-El $h "Toggle dictation" "Press")) } "Press chosen" 8)
    $triggers = @(Calls | Where-Object { $_ -like "trigger *" }).Count - $triggersBefore
    $facts["three choices, three saves"] = @([bool]($triggers -eq 3), "$triggers trigger lines")
    Check-All "triggers" "Press and Release save the row's choice, and only that row's" $facts "" "H"
  }

  Try-Check "H" "clear" "Clear takes the shortcut of Paste last audio away, the row says Not set, and new keys can be recorded" {
    Fresh-Page $h -Reset
    $unset = "Paste last audio: Not set. Click to set."
    Click-El (Clear-El $h "Paste last audio"); Mouse-Away
    $heard = Heard "rebind paste_last_audio="
    $shown = [bool](Wait-Shown $h { param($w) [bool]((Bind-Name $h "Paste last audio") -eq $unset) } "the row to say Not set" 8)
    $gone = [bool](-not (Clear-El $h "Paste last audio") -and -not (Trigger-El $h "Paste last audio" "Press"))
    $other = [bool]((Bind-Name $h "Paste last note") -eq (Bound-Name "Paste last note" "Ctrl + Alt + Q"))
    Shot-Client $h "hotkeys-not-set" | ForEach-Object { $_.Dispose() }
    Click-El (Bind-El $h "Paste last audio"); $rec = [bool](Is-Recording $h "Paste last audio")
    Press "D9" @("Ctrl", "Alt")
    $saved = Heard "rebind paste_last_audio=Ctrl+Alt+9"
    $set = Is-Bound $h "Paste last audio" "Ctrl + Alt + 9"
    $n = Times "reset"
    Click-El (Btn $h "Reset to defaults"); [void](Heard "reset" ($n + 1))
    Check-All "clear" "Clear takes the shortcut of Paste last audio away, the row says Not set, and new keys can be recorded" ([ordered]@{
      "the engine heard that it has none" = [bool]$heard
      "the button is named '$unset'" = $shown
      "Clear and the choice went with it" = $gone
      "Paste last note keeps its shortcut" = $other
      "a click records new keys" = $rec
      "Ctrl + Alt + 9 is saved" = [bool]($saved -and $set)
      "Reset to defaults gives Ctrl + Alt + A again" = [bool](Is-Bound $h "Paste last audio" "Ctrl + Alt + A")
    }) "" "H"
  }

  Try-Check "H" "reset" "Reset to defaults puts every shortcut and choice back" {
    Fresh-Page $h -Reset
    Click-El (Bind-El $h "Open Scribe"); [void](Is-Recording $h "Open Scribe")
    Press "D5" @("Ctrl", "Alt")
    $changed = Is-Bound $h "Open Scribe" "Ctrl + Alt + 5"
    Click-El (Trigger-El $h "Open Scribe" "Release"); [void](Heard "trigger open_dashboard=release")
    $n = Times "reset"
    Click-El (Btn $h "Reset to defaults")
    $heard = Heard "reset" ($n + 1)
    $back = Is-Bound $h "Open Scribe" "Ctrl + Alt + F"
    $press = [bool](Wait-Shown $h { param($w) [bool](Chosen (Trigger-El $h "Open Scribe" "Press")) } "Press chosen again" 8)
    $toggle = Chosen (Trigger-El $h "Toggle dictation" "Release")
    Check-All "reset" "Reset to defaults puts every shortcut and choice back" ([ordered]@{
      "a new shortcut was saved first" = [bool]$changed
      "Reset to defaults reached the engine" = [bool]$heard
      "Open Scribe is Ctrl + Alt + F again" = [bool]$back
      "its choice is Press again" = [bool]$press
      "Toggle dictation is on Release again" = [bool]$toggle
    }) "" "H"
  }

  Try-Check "H" "status-error" "A status that cannot be read shows the line with Refresh, and Refresh reads it again" {
    Fresh-Page $h -Reset
    Request "hotkeys-fail $STATUS_FAILED"
    $n = Times "status"
    Click-El (Btn $h "Refresh")
    $said = [bool](Wait-Shown $h { param($w) [bool](Has-Text $h $STATUS_FAILED) } "the status error line" 10)
    Shot-Client $h "hotkeys-error" | ForEach-Object { $_.Dispose() }
    $buttons = @(Find-All $h "Button" | Where-Object { $_.Current.Name -eq "Refresh" }).Count
    $afterFail = Times "status"
    Click-El (Find-All $h "Button" | Where-Object { $_.Current.Name -eq "Refresh" } | Sort-Object { (Rect-Of $_).y } | Select-Object -Last 1)
    $read = Heard "status" ($afterFail + 1)
    $gone = [bool](Wait-Shown $h { param($w) [bool](-not (Has-Text $h $STATUS_FAILED)) } "the line to go" 10)
    Check-All "status-error" "A status that cannot be read shows the line with Refresh, and Refresh reads it again" ([ordered]@{
      "the failed read says '$STATUS_FAILED'" = [bool]$said
      "the toolbar's Refresh asked for the status" = @([bool]($afterFail -gt $n), "status lines $n then $afterFail")
      "the line has a Refresh of its own" = @([bool]($buttons -ge 2), "$buttons Refresh buttons")
      "that Refresh read the status again" = [bool]$read
      "and the line went" = [bool]$gone
    }) "" "H"
  }
  Stop-Shell

  # Memory on a shell of its own.
  Try-Check "M" "memory" "Memory: Home, the page open, left, the window closed" {
    Start-Shell "memory"
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    $m1 = Sample "window open on Home"
    Open-Page $hm "Hotkeys"; Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "Hotkeys open"
    Open-Page $hm "Home"; Mouse-Away; Start-Sleep -Seconds 3
    $m3 = Sample "after leaving Hotkeys (Home open)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    $open = @($m1, $m2, $m3 | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $HK_MEMORY_OPEN_MB })
    $closedOver = $null -eq $m4.privateWorkingSetMb -or $m4.privateWorkingSetMb -gt $HK_MEMORY_CLOSED_MB
    $ok = $m2.windowExists -and -not $m4.windowExists -and $open.Count -eq 0 -and -not $closedOver
    Check "M" "memory" "Memory: Home, the page open, left, the window closed" (Verdict $ok) ("ceilings: $HK_MEMORY_OPEN_MB MB private working set with the window open, $HK_MEMORY_CLOSED_MB MB closed; " + (($report.memory | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB (commit $($_.privateBytesMb) MB)" }) -join "; "))
    Stop-Shell
  }

  Run-Real
}
# The memory ceilings, in MB of private working set: the first run measures
# them (they are in the evidence); these are the Your data page's, which has
# a page of about the same size.
$HK_MEMORY_OPEN_MB = 16
$HK_MEMORY_CLOSED_MB = 8

# ---- the real engine -----------------------------------------------------------
# A shell with no `--frame-proof`: the page runs on the real engine in a data
# folder of its own, or with -Again in the last one's. Started by this script
# only for the checks below.
function Start-Real([string]$name, [string[]]$more = @(), [switch]$Again) {
  $script:runIndex++
  if (-not $Again) { $script:dataDir = Join-Path $work ("data-{0}-{1}" -f $script:runIndex, $name) }
  $psi = New-Object Diagnostics.ProcessStartInfo $exePath
  $psi.UseShellExecute = $false
  $all = @("--no-dialog", "--data-dir", $script:dataDir, "--exit-after-ms", "1500000") + $more
  $psi.Arguments = ($all | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join " "
  $psi.EnvironmentVariables.Remove("SLINT_SCALE_FACTOR")
  $script:proc = [Diagnostics.Process]::Start($psi)
  Log "started the real shell ($name, pid $($script:proc.Id)): $($psi.Arguments)"
}
# The window hidden or shown by the Open Scribe shortcut, which toggles it.
function Window-Hidden { -not (Window-Shown) }
# What a shell might leave on the machine besides its own --data-dir: a
# value in the current user's Run key, and a data folder of an installed
# Scribe or Scribe Dev.
function Machine-Traces {
  $run = @()
  $key = Get-Item "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -ErrorAction SilentlyContinue
  if ($key) { $run = @($key.GetValueNames() | Sort-Object | ForEach-Object { "$_=" + $key.GetValue($_) }) }
  $folders = @()
  foreach ($root in @($env:APPDATA, $env:LOCALAPPDATA)) {
    foreach ($leaf in @("com.natkins.scribe", "com.natkins.scribe.dev")) {
      if (Test-Path (Join-Path $root $leaf)) { $folders += (Join-Path $root $leaf) }
    }
  }
  [pscustomobject]@{ run = $run; folders = $folders }
}
function Run-Real {
  $tracesBefore = Machine-Traces
  # The voice detector's model where an installed copy has it: all-day
  # listening does not start without it.
  $models = Join-Path (Split-Path $exePath) "models"
  New-Item -ItemType Directory -Force $models | Out-Null
  Copy-Item (Join-Path $PSScriptRoot "..\..\app\src-tauri\resources\models\ggml-silero-v5.1.2.bin") $models
  # Windows' list of who uses the microphone, which a runner's fresh account
  # has not got yet. Without it Scribe can't tell a call, so it does not listen.
  $micList = "HKCU:\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone"
  if (-not (Test-Path $micList)) { New-Item -Force $micList | Out-Null }
  Start-Real "real-hotkeys" @("--hotkeys")
  $h = Wait-Window; Start-Sleep -Seconds 4
  [void](Bring-Front $h)
  Open-Page $h "Hotkeys"
  [void](Wait-Shown $h { param($w) [bool](Bind-El $h "Open Scribe") } "the rows on the real engine" 20)
  Mouse-Away

  Try-Check "R" "fires" "The real Open Scribe shortcut, outside a recording, hides and shows the window" {
    # A Dev build's default for Open Scribe has Shift too (the engine's log
    # says it registered Ctrl+Shift+Alt+F); the fixture's list is today's
    # Windows defaults, which is why the fixture shows Ctrl + Alt + F.
    $name = Bind-Name $h "Open Scribe"
    Press F @("Ctrl", "Shift", "Alt")
    $hid = [bool](Wait-Shown $h { param($w) [bool](Window-Hidden) } "the window hidden by the default Open Scribe shortcut" 8)
    Press F @("Ctrl", "Shift", "Alt")
    $shown = [bool](Wait-Shown $h { param($w) [bool](Window-Shown) } "the window shown by the default Open Scribe shortcut" 8)
    [void](Bring-Front (Hwnd))
    Check-All "fires" "The real Open Scribe shortcut, outside a recording, hides and shows the window" ([ordered]@{
      "the default Open Scribe shortcut hid the window" = $hid
      "and showed it again" = $shown
    }) "the control for the next check: the same keys do something when nothing records; the button was '$name'" "R"
  }

  Try-Check "R" "recording-does-not-fire" "A bound key pressed while recording is recorded, does not fire, and fires again afterwards" {
    $h = Hwnd
    if (-not (Bind-El $h "Open Scribe")) { Open-Page $h "Hotkeys"; [void](Wait-Shown $h { param($w) [bool](Bind-El $h "Open Scribe") } "the rows" 15) }
    Click-El (Bind-El $h "Open Scribe")
    $rec = [bool](Is-Recording $h "Open Scribe")
    # Open Scribe's real default on this build, registered at this moment.
    Press F @("Ctrl", "Alt", "Shift")
    $recorded = [bool](Is-Bound $h "Open Scribe" "Ctrl + Shift + Alt + F")
    # The window would have hidden at once if the hotkey had fired.
    Start-Sleep -Milliseconds 1500
    $still = [bool](Window-Shown)
    Shot-Client $h "hotkeys-real-recorded" | ForEach-Object { $_.Dispose() }
    Mouse-Away
    Press F @("Ctrl", "Alt", "Shift")
    $fires = [bool](Wait-Shown $h { param($w) [bool](Window-Hidden) } "the window hidden by Ctrl+Alt+Shift+F after the recording" 8)
    Press F @("Ctrl", "Alt", "Shift")
    $back = [bool](Wait-Shown $h { param($w) [bool](Window-Shown) } "the window shown again" 8)
    [void](Bring-Front (Hwnd))
    Check-All "recording-does-not-fire" "A bound key pressed while recording is recorded, does not fire, and fires again afterwards" ([ordered]@{
      "the button records after a click" = $rec
      "Ctrl + Shift + Alt + F, Open Scribe's own registered shortcut, is recorded for it (the page names the modifiers Ctrl, Shift, Alt)" = $recorded
      "the window did not hide while recording" = $still
      "afterwards Ctrl+Alt+Shift+F hides the window" = $fires
      "and shows it again" = $back
    }) "" "R"
  }

  Try-Check "R" "real-record" "A shortcut recorded on the real engine is saved and works; Escape registers the hotkeys again" {
    $h = Hwnd
    if (-not (Bind-El $h "Open Scribe")) { Open-Page $h "Hotkeys"; [void](Wait-Shown $h { param($w) [bool](Bind-El $h "Open Scribe") } "the rows" 15) }
    Click-El (Bind-El $h "Paste last transcript"); $rec = [bool](Is-Recording $h "Paste last transcript")
    Press "D4" @("Ctrl", "Alt")
    $saved = [bool](Is-Bound $h "Paste last transcript" "Ctrl + Alt + 4")
    Click-El (Bind-El $h "Open Scribe"); [void](Is-Recording $h "Open Scribe")
    Press Escape
    $ended = [bool](Is-Bound $h "Open Scribe" "Ctrl + Shift + Alt + F")
    Press F @("Ctrl", "Alt", "Shift")
    $fires = [bool](Wait-Shown $h { param($w) [bool](Window-Hidden) } "the window hidden after Escape" 8)
    Press F @("Ctrl", "Alt", "Shift")
    [void](Wait-Shown $h { param($w) [bool](Window-Shown) } "the window shown again" 8)
    [void](Bring-Front (Hwnd))
    Check-All "real-record" "A shortcut recorded on the real engine is saved and works; Escape registers the hotkeys again" ([ordered]@{
      "a click records" = $rec
      "Ctrl + Alt + 4 is saved for Paste last transcript" = $saved
      "Escape ends a recording on Open Scribe" = $ended
      "the released hotkeys work again" = $fires
    }) "" "R"
  }

  # The two keys of all-day listening, which a Dev build has with Shift too:
  # nobody's until somebody goes through its setup, which this does with the
  # mouse. Modifiers: Alt 1, Ctrl 2, Shift 4. A runner has no microphone and
  # this shell no speech model, so nothing is heard or written down.
  [void][W]::SetWindowPos((Hwnd), [IntPtr]::Zero, 400, 8, 1120, 1000, 0x0004)
  Try-Check "R" "listening-keys-before" "Before the setup another program can register both keys of all-day listening, and Scribe does nothing on them" {
    $h = Hwnd
    Open-Page $h "Hotkeys"
    [void](Wait-Shown $h { param($w) [bool]((Waiting-Rows $w) -eq 2) } "the two rows' line" 15)
    $said = @(Texts $h)
    $lines = Waiting-Rows $h
    $bad = @($said | Where-Object { $_ -like "Not registered*" -or $_ -like "Could not register*" })
    Shot-Client $h "hotkeys-real-before-setup" | ForEach-Object { $_.Dispose() }
    # Scribe's Open Scribe key is the control: this probe sees what it holds.
    $control = [HK]::Probe(9100, 7, 0x46)
    $l = [HK]::Probe(9101, 7, 0x4C); $delete = [HK]::Probe(9102, 7, 0x08)
    Press L @("Ctrl", "Shift", "Alt")
    Press Back @("Ctrl", "Shift", "Alt")
    Start-Sleep -Seconds 2
    $title = Page-Title $h
    $opened = [bool]((Find-El $h "Listen all day, step 1 of 4" "Group") -or (Find-El $h "Delete the last 10 minutes?" "Group"))
    $made = @(Get-ChildItem $script:dataDir -Recurse -Force | Where-Object { $_.FullName -like "*ambient*" } | ForEach-Object { $_.FullName })
    Check-All "listening-keys-before" "Before the setup another program can register both keys of all-day listening, and Scribe does nothing on them" ([ordered]@{
      "another program can't register Ctrl+Alt+Shift+F, Open Scribe's" = @([bool]($control -like "held*"), $control)
      "another program can register Ctrl+Alt+Shift+L" = @([bool]($l -eq "free"), $l)
      "another program can register Ctrl+Alt+Shift+Backspace" = @([bool]($delete -eq "free"), $delete)
      "both rows say '$LISTENING_LINE'" = @([bool]($lines -eq 2), "$lines such lines")
      "no row says that it is not registered" = @([bool]($bad.Count -eq 0), $(if ($bad.Count) { $bad -join " | " } else { "none" }))
      "pressed, they open nothing" = @([bool]($title -eq "Hotkeys" -and -not $opened), "on $title, a dialog open: $opened")
      "nothing of all-day listening was made in the data folder" = @([bool]($made.Count -eq 0), $(if ($made.Count) { $made -join "; " } else { "nothing" }))
    }) "" "R"
  }

  Try-Check "R" "listening-keys-setup" "The end of the setup registers them without a restart; one that another program holds shows on Hotkeys" {
    $h = Hwnd
    $held = [HK]::Hold(9103, 7, 0x08)
    try {
      Open-Page $h "Timeline"
      [void](Wait-Shown $h { param($w) [bool](Btn $w "Set up listening") } "the Timeline's button" 15)
      Click-El (Btn $h "Set up listening"); Mouse-Away
      [void](Wait-Shown $h { param($w) [bool](Find-El $w "Listen all day, step 1 of 4" "Group") } "step 1" 10)
      Click-El (Btn $h "Next"); [void](Wait-Shown $h { param($w) [bool](Find-El $w "Other people, step 2 of 4" "Group") } "step 2" 10)
      Click-El (Find-El $h "Everyone I record will know and agree first" "CheckBox")
      [void](Wait-Shown $h { param($w) [bool]((Btn $w "Next").Current.IsEnabled) } "Next to be usable" 10)
      Click-El (Btn $h "Next"); [void](Wait-Shown $h { param($w) [bool](Find-El $w "What is kept, step 3 of 4" "Group") } "step 3" 10)
      Click-El (Btn $h "Next"); [void](Wait-Shown $h { param($w) [bool](Find-El $w "Room test, step 4 of 4" "Group") } "step 4" 10)
      $halfway = [HK]::Probe(9104, 7, 0x4C)
      Click-El (Btn $h "Start listening"); Mouse-Away
      $done = [bool](Wait-Shown $h { param($w) [bool](-not (Find-El $w "Room test, step 4 of 4" "Group")) } "the setup to close" 20)
      $after = [HK]::Probe(9105, 7, 0x4C)
      Open-Page $h "Hotkeys"
      $refusal = [bool](Wait-Shown $h { param($w) [bool](@(Texts $w | Where-Object { $_ -like "Could not register *Backspace*" }).Count -eq 1) } "the held key on its row" 10)
      $texts = @(Texts $h)
      $lines = Waiting-Rows $h
      Shot-Client $h "hotkeys-real-key-held" | ForEach-Object { $_.Dispose() }
    } finally { [void][HK]::Release(9103) }
    $errors = @($texts | Where-Object { $_ -like "Not registered*" -or $_ -like "Could not register*" })
    Check-All "listening-keys-setup" "The end of the setup registers them without a restart; one that another program holds shows on Hotkeys" ([ordered]@{
      "another program registered Ctrl+Alt+Shift+Backspace first" = $held
      "at its last step Ctrl+Alt+Shift+L is still free" = @([bool]($halfway -eq "free"), $halfway)
      "Start listening ends the setup" = $done
      "from then on Scribe has Ctrl+Alt+Shift+L" = @([bool]($after -like "held*"), $after)
      "the row of the other key says that it can't be registered" = $refusal
      "it is the only row that says so" = @([bool]($errors.Count -eq 1), "$($errors -join ' | ')")
      "no row waits for the setup any more" = @([bool]($lines -eq 0), "$lines such lines")
    }) "" "R"
  }
  Stop-Shell

  Try-Check "R" "listening-keys-after" "At the next start Scribe has both keys, and they work" {
    $free = [HK]::Probe(9106, 7, 0x08)
    Start-Real "real-hotkeys-again" @("--hotkeys") -Again
    $h = Wait-Window; Start-Sleep -Seconds 4
    [void](Bring-Front $h)
    $l = [HK]::Probe(9107, 7, 0x4C); $delete = [HK]::Probe(9108, 7, 0x08)
    # Off with the key, so that nothing can be under way.
    Open-Page $h "Timeline"
    Press L @("Ctrl", "Shift", "Alt")
    $paused = [bool](Wait-Shown $h { param($w) [bool](Btn $w "Resume") } "listening paused by the key" 15)
    Open-Page $h "Home"
    Press Back @("Ctrl", "Shift", "Alt")
    $asked = [bool](Wait-Shown $h { param($w) [bool](Find-El $w "Delete the last 10 minutes?" "Group") } "the question" 10)
    $title = Page-Title $h
    # Beside the title bar's Close there is the question's.
    $close = [bool](Wait-Shown $h { param($w) [bool](@(Find-All $w "Button" | Where-Object { $_.Current.Name -eq "Close" }).Count -eq 2 -and (Find-El $w "Nothing to delete. Scribe is not listening." "Text") -and -not (Btn $w "Delete")) } "that there is nothing to delete" 10)
    Shot-Client $h "listening-key-delete-nothing" | ForEach-Object { $_.Dispose() }
    Press Enter
    $gone = [bool](Wait-Shown $h { param($w) [bool](-not (Find-El $w "Delete the last 10 minutes?" "Group")) } "the question to close" 10)
    Check-All "listening-keys-after" "At the next start Scribe has both keys, and they work" ([ordered]@{
      "with no Scribe running Ctrl+Alt+Shift+Backspace was free" = @([bool]($free -eq "free"), $free)
      "Scribe has Ctrl+Alt+Shift+L" = @([bool]($l -like "held*"), $l)
      "Scribe has Ctrl+Alt+Shift+Backspace" = @([bool]($delete -like "held*"), $delete)
      "Ctrl+Alt+Shift+L pauses listening" = $paused
      "Ctrl+Alt+Shift+Backspace opens the Timeline with its question" = @([bool]($asked -and $title -eq "Timeline"), "$title, asked: $asked")
      "nothing was heard, so it says that and has Close, no Delete" = $close
      "Enter closes it" = $gone
    }) "" "R"
  }
  Stop-Shell

  Start-Real "real-hotkeys-off"
  $h = Wait-Window; Start-Sleep -Seconds 4
  [void](Bring-Front $h)
  # Home first: its Hotkeys card on the real engine, in a copy that takes no
  # global hotkeys. It once marked every row as failing and said "5 hotkeys
  # aren't working. Another app may use them.", which nothing else caused.
  Try-Check "R" "home-hotkeys-off" "With hotkeys off Home's Hotkeys card says so and marks no shortcut as failing" {
    [void](Wait-Shown $h { param($w) [bool](Find-El $w "Hotkeys" "Group") } "Home's Hotkeys card" 20)
    [void](Wait-Shown $h { param($w) [bool](@(All-Els $w | Where-Object { try { $_.Current.Name -like "Hold to talk: *" } catch { $false } }).Count) } "Home's hotkey rows" 15)
    Start-Sleep -Milliseconds 800
    Shot-Client $h "home-hotkeys-off" | ForEach-Object { $_.Dispose() }
    $said = @(All-Els $h | ForEach-Object { try { $_.Current.Name } catch {} })
    $offLine = @($said | Where-Object { $_ -eq "Started without --hotkeys: this copy takes no hotkeys." })
    $conflict = @($said | Where-Object { $_ -like "*Another app may*" -or $_ -like "*isn't working*" -or $_ -like "*aren't working*" })
    $rows = @($said | Where-Object { $_ -like "Hold to talk: *" -or $_ -like "Toggle dictation: *" -or $_ -like "Paste last transcript: *" -or $_ -like "Open Scribe: *" -or $_ -like "Discard recording: *" })
    $failing = @($rows | Where-Object { $_ -like "*Not registered*" })
    Check-All "home-hotkeys-off" "With hotkeys off Home's Hotkeys card says so and marks no shortcut as failing" ([ordered]@{
      "the card says: Started without --hotkeys: this copy takes no hotkeys." = @([bool]($offLine.Count -eq 1), "$($offLine.Count) such lines")
      "no line says another app may use a shortcut, or that one is not working" = @([bool]($conflict.Count -eq 0), "$(if ($conflict.Count) { $conflict -join ' | ' } else { 'none' })")
      "Home lists its hotkey rows" = @([bool]($rows.Count -ge 5), "$($rows.Count) rows: $($rows -join ' | ')")
      "no row is marked Not registered" = @([bool]($failing.Count -eq 0), "$($failing.Count) such rows")
    }) "" "R"
  }
  # Tall enough for all ten rows.
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 400, 8, 1120, 1000, 0x0004)
  Open-Page $h "Hotkeys"
  [void](Wait-Shown $h { param($w) [bool](Bind-El $h "Open Scribe") } "the rows with hotkeys off" 20)
  Mouse-Away
  Try-Check "R" "hotkeys-off" "With hotkeys off the page still lists the ten rows, records and ends, and no shortcut fires" {
    Shot-Client $h "hotkeys-off" | ForEach-Object { $_.Dispose() }
    $rows = @($HK_ROWS | Where-Object { Find-El $h $_[0] "Group" })
    Click-El (Bind-El $h "Open Scribe"); $rec = [bool](Is-Recording $h "Open Scribe")
    Press Escape
    $ended = [bool](Wait-Shown $h { param($w) [bool]((Bind-Name $h "Open Scribe") -like "Open Scribe: *") } "Open Scribe's button back" 8)
    # Open Scribe's real default on this build; a copy with hotkeys on
    # would hide the window at once.
    Press F @("Ctrl", "Alt", "Shift")
    Start-Sleep -Milliseconds 1500
    $still = [bool](Window-Shown)
    # Any control type: the card's line and the rows' lines, by name.
    $said = @(All-Els $h | ForEach-Object { try { $_.Current.Name } catch {} })
    $notRegistered = @($said | Where-Object { $_ -like "Not registered*" })
    $offLine = @($said | Where-Object { $_ -eq "Started without --hotkeys: this copy takes no hotkeys." })
    $lines = @($said | Where-Object { $_ -like "Not registered*" -or $_ -like "*hotkeys*" })
    Check-All "hotkeys-off" "With hotkeys off the page still lists the ten rows, records and ends, and no shortcut fires" ([ordered]@{
      "ten rows are listed" = @([bool]($rows.Count -eq 10), "$($rows.Count) rows")
      "a click records" = $rec
      "Escape ends it" = $ended
      "Ctrl+Alt+Shift+F, Open Scribe's default, does not hide the window" = $still
      "the card says: Started without --hotkeys: this copy takes no hotkeys." = @([bool]($offLine.Count -eq 1), "$($offLine.Count) such lines")
      "no row says Not registered" = @([bool]($notRegistered.Count -eq 0), "$($notRegistered.Count) such lines")
    }) "lines the page showed about registration: $(if ($lines.Count) { $lines -join ' | ' } else { 'none read' })" "R"
  }
  Stop-Shell

  Try-Check "R" "clean" "No global hotkey is left registered after the shells ended" {
    $probes = [ordered]@{}
    $id = 9000
    # Modifiers: Alt 1, Ctrl 2, Shift 4. The first four are the Dev build's
    # own defaults (Paste, Open Scribe, Discard, Transform; Toggle is Ctrl+Shift+
    # Backquote; then Paste last audio, Paste last note and the two of all-day
    # listening), the rest what the
    # checks above bound.
    foreach ($p in @(@("Ctrl+Alt+Shift+V", 7, 0x56), @("Ctrl+Alt+Shift+F", 7, 0x46), @("Ctrl+Alt+Shift+X", 7, 0x58), @("Ctrl+Alt+Shift+R", 7, 0x52),
        @("Ctrl+Shift+Backquote", 6, 0xC0), @("Backquote", 0, 0xC0),
        @("Ctrl+Alt+Shift+A", 7, 0x41), @("Ctrl+Alt+Shift+Q", 7, 0x51), @("Ctrl+Alt+Shift+L", 7, 0x4C), @("Ctrl+Alt+Shift+Backspace", 7, 0x08), @("Ctrl+Alt+A", 3, 0x41), @("Ctrl+Alt+Q", 3, 0x51),
        @("Ctrl+Alt+V", 3, 0x56), @("Ctrl+Alt+F", 3, 0x46), @("Ctrl+Alt+X", 3, 0x58), @("Ctrl+Alt+R", 3, 0x52),
        @("Ctrl+Alt+4", 3, 0x34), @("Ctrl+Alt+1", 3, 0x31), @("Ctrl+Alt+K", 3, 0x4B))) {
      $id++; $probes[$p[0]] = [HK]::Probe($id, [uint32]$p[1], [uint32]$p[2])
    }
    $facts = [ordered]@{}
    foreach ($k in $probes.Keys) { $facts["$k is free"] = @([bool]($probes[$k] -eq "free"), $probes[$k]) }
    $tracesAfter = Machine-Traces
    $runNew = @($tracesAfter.run | Where-Object { $tracesBefore.run -notcontains $_ })
    $folderNew = @($tracesAfter.folders | Where-Object { $tracesBefore.folders -notcontains $_ })
    $facts["the shells added nothing to the Run key (start with Windows)"] = @([bool]($runNew.Count -eq 0), $(if ($runNew.Count) { $runNew -join '; ' } else { 'no new value' }))
    $facts["the shells left no data folder of an installed Scribe"] = @([bool]($folderNew.Count -eq 0), $(if ($folderNew.Count) { $folderNew -join '; ' } else { 'no new folder' }))
    Check-All "clean" "No global hotkey is left registered after the shells ended" $facts "each shortcut was registered by this script and released at once" "R"
  }
}

# ---- the run ---------------------------------------------------------------------
try {
  $os = Get-CimInstance Win32_OperatingSystem
  $report.machine.os = "$($os.Caption) $($os.Version)"
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null; Start-Sleep -Seconds 2 } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
  $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $report.machine.screen = "$($screen.Width)x$($screen.Height)"
  Log "machine: $($report.machine.os), screen $($report.machine.screen)"
  Run-Proofs
}
catch {
  Note "the run stopped: $($_.Exception.Message) at $($_.InvocationInfo.PositionMessage)"
  $report.stopped = "$($_.Exception.Message)"
  try { if ($script:proc) { Stop-Shell } } catch {}
}
finally {
  # Whatever happened, no shell of this run is left holding a hotkey.
  try { if ($script:proc) { Stop-Shell } } catch {}
  Save-Report
}

$failed = @($report.checks | Where-Object { $_.result -eq "fail" })
$notRun = @($report.checks | Where-Object { $_.result -eq "not-run" })
Log "$($report.checks.Count) checks: $(@($report.checks | Where-Object { $_.result -eq 'pass' }).Count) passed, $($failed.Count) failed, $($notRun.Count) not run"
foreach ($f in $failed) { Log "FAILED $($f.proof) $($f.id): $($f.evidence)" }
if ($report.stopped) { Log "the run stopped early: $($report.stopped)"; if (-not $ReportOnly) { exit 1 } }
if ($failed.Count -and -not $ReportOnly) { exit 1 }
exit 0
