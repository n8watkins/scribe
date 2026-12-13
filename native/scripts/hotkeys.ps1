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
#     it fires again once recording ends) and once without (the page with
#     hotkeys off). It runs on this throwaway runner only, is killed when its
#     checks end, and `clean` then proves, by registering each shortcut
#     itself, that no hotkey is left registered.
#
#   H  every behavior of today's page: a new shortcut recorded for each
#      action, Escape and a press elsewhere ending a recording, a shortcut
#      Windows refuses shown on its row, Press and Release, Reset to
#      defaults, Refresh after a failed read, the hold-to-talk note;
#   K  every control named for a screen reader, Tab order and Shift+Tab back;
#   R  the real engine: recording does not fire the bound key, hotkeys off
#      (on this page and on Home's Hotkeys card);
#   M  memory: the window open on Home, the page open, left, and the window
#      closed.
#
# Not provable here: a shortcut another program holds, on the real engine.
# Windows gives such a key to the program that registered it, so the page
# never sees it pressed; the refusal and its words are proved on the fixture
# (`refused`), and the engine's own refusal in crates/scribe-core.
#
# With -Look it draws the page beside today's (-Today\hotkeys, from
# native/gallery/web/frame-capture.mjs --hotkeys) in Midnight and Daylight
# instead, and measures every box of the table below against today's, edge
# by edge in device pixels (the native boxes from -NativeGeometry:
# tests/hotkeys_pictures.rs with SCRIBE_HOTKEYS_PICTURES and
# SCRIBE_HOTKEYS_FONT=system).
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
  [switch]$Look,
  [string]$Today = "",
  [string]$Scale = "1",
  [int]$Width = 1120,
  [int]$Height = 760,
  [string]$NativeGeometry = "",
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
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "hotkeys.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# The keys the kit does not know: digits, and the letters of today's
# defaults (a virtual-key code is the key's ASCII for these).
foreach ($d in 1..9) { $KEYS["D$d"] = 0x30 + $d }
foreach ($c in @("F", "V", "X", "R")) { $KEYS[$c] = [int][char]$c }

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
}
"@

# ---- the page ------------------------------------------------------------------
# The rows in today's order: name, the engine's name for the action, and the
# shortcut as the page shows it on Windows (`formatHotkey`).
$HK_ROWS = @(
  , @("Hold to talk", "hold_to_talk", "Ctrl + Win")
  , @("Toggle dictation", "toggle_dictation", "~ (tilde)")
  , @("Paste last transcript", "paste_last_transcript", "Ctrl + Alt + V")
  , @("Open Scribe", "open_dashboard", "Ctrl + Alt + F")
  , @("Discard recording", "discard_dictation", "Ctrl + Alt + X")
  , @("Transform selection", "transform_selection", "Ctrl + Alt + R")
)
$REFUSED = "Could not register the hotkey. Another app may be using it; choose a different shortcut."
$HOLD_NOTE = "Hold-to-talk release is tracked by a native key watcher, so modifier-only chords like Ctrl+Shift work for holding."
$STATUS_FAILED = "The hotkey registration status could not be read."
function Calls { $f = Join-Path $script:dataDir "hotkeys-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Times([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
function Heard([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the Hotkeys engine to hear '$call'" { (Times $call) -ge $count } 10); $true } catch { $false }
}
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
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
function Chosen($e) { if ($e) { [bool](Describe $e).selected } else { $false } }
# The page opened fresh (another page first, so its state starts over), the
# fixture on Local AI on so Transform selection registers, and, with -Reset,
# on today's defaults.
function Fresh-Page($h, [switch]$Reset) {
  Open-Page $h "Home"
  Request "hotkeys-local-ai on"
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
  Fresh-Page $h

  Try-Check "H" "rows" "The six rows in today's order with today's shortcuts, Press and Release, the toolbar and the hold note" {
    Dump-Tree $h "hotkeys-default"
    Shot-Client $h "hotkeys-default" | ForEach-Object { $_.Dispose() }
    $facts = [ordered]@{}
    $facts["the engine was asked for the hotkeys and their status"] = [bool]((Heard "stored") -and (Heard "status"))
    foreach ($row in $HK_ROWS) {
      $facts["row '$($row[0])' is a group"] = [bool](Find-El $h $row[0] "Group")
      $facts["'$($row[0])' shows $($row[2])"] = @([bool]((Bind-Name $h $row[0]) -eq (Bound-Name $row[0] $row[2])), "the button is named '$(Bind-Name $h $row[0])'")
    }
    $facts["Reset to defaults and Refresh are there"] = [bool]((Btn $h "Reset to defaults") -and (Btn $h "Refresh"))
    foreach ($row in $HK_ROWS[1..5]) {
      $press = Trigger-El $h $row[0] "Press"; $release = Trigger-El $h $row[0] "Release"
      $wantRelease = ($row[0] -eq "Toggle dictation")
      $facts["'$($row[0])' has Press and Release, $(if ($wantRelease) { 'Release' } else { 'Press' }) chosen"] = [bool]($press -and $release -and (Chosen $release) -eq $wantRelease -and (Chosen $press) -eq (-not $wantRelease))
    }
    $facts["Hold to talk has no Press and Release"] = [bool](-not (Trigger-El $h "Hold to talk" "Press"))
    $facts["the hold-to-talk note is on the page"] = [bool](Has-Text $h $HOLD_NOTE)
    Check-All "rows" "The six rows in today's order with today's shortcuts, Press and Release, the toolbar and the hold note" $facts "the lines under the names are accessible descriptions, which UI Automation's HelpText does not carry; tests/hotkeys.rs checks them headless" "H"
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "TabItem", "TabList", "Group", "CheckBox", "ComboBox") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    # Slint's tab list reaches UI Automation as some control type; it is
    # found by its name, whatever the type, and the types are recorded.
    $lists = @(All-Els $h | Where-Object { try { $_.Current.Name -eq "Act on key press or release" } catch { $false } })
    $listTypes = @($lists | ForEach-Object { Type-Name $_ } | Sort-Object -Unique)
    Check-All "names" "Every control has a name a screen reader reads" ([ordered]@{
      "no control is nameless" = @([bool]($nameless.Count -eq 0), $(if ($nameless.Count) { 'nameless: ' + ($nameless -join '; ') } else { 'none nameless' }))
      "five Press and Release choices are named 'Act on key press or release'" = @([bool]($lists.Count -eq 5), "found $($lists.Count), control type $($listTypes -join ', ')")
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in today's order, each in view, and Shift+Tab walks it back" {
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
      "the six shortcut buttons follow in today's order" = [bool]$inOrder
      "the five rows with a choice give Press and Release a stop each" = @([bool]($choices -eq 5), "$choices stops named Press or Release")
      "the page is left for the title bar after the last shortcut" = [bool]($stops[$stops.Count - 1] -eq "Minimize" -and $page[$page.Count - 1] -eq (Bound-Name "Transform selection" "Ctrl + Alt + R"))
      "every stop is in view" = @([bool]($outOfView.Count -eq 0), $(if ($outOfView.Count) { $outOfView -join '; ' } else { 'none out of view' }))
      "Shift+Tab walks the same stops back" = @([bool](($back -join "|") -eq ($forward -join "|")), "back: $($back -join ' > ')")
    }) "forward: $($stops -join ' > ')" "K"
  }

  Try-Check "H" "record-mouse" "A click on each shortcut records the keys pressed and saves them for that action" {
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
      $digit++
    }
    Mouse-Away
    Shot-Client $h "hotkeys-recorded" | ForEach-Object { $_.Dispose() }
    Check-All "record-mouse" "A click on each shortcut records the keys pressed and saves them for that action" $facts "" "H"
  }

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
# folder of its own. Started by this script only for the checks below.
function Start-Real([string]$name, [string[]]$more = @()) {
  $script:runIndex++
  $script:dataDir = Join-Path $work ("data-{0}-{1}" -f $script:runIndex, $name)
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
  Open-Page $h "Hotkeys"
  [void](Wait-Shown $h { param($w) [bool](Bind-El $h "Open Scribe") } "the rows with hotkeys off" 20)
  Mouse-Away
  Try-Check "R" "hotkeys-off" "With hotkeys off the page still lists the six rows, records and ends, and no shortcut fires" {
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
    Check-All "hotkeys-off" "With hotkeys off the page still lists the six rows, records and ends, and no shortcut fires" ([ordered]@{
      "six rows are listed" = @([bool]($rows.Count -eq 6), "$($rows.Count) rows")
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
    # Backquote), the rest what the checks above bound.
    foreach ($p in @(@("Ctrl+Alt+Shift+V", 7, 0x56), @("Ctrl+Alt+Shift+F", 7, 0x46), @("Ctrl+Alt+Shift+X", 7, 0x58), @("Ctrl+Alt+Shift+R", 7, 0x52),
        @("Ctrl+Shift+Backquote", 6, 0xC0), @("Backquote", 0, 0xC0),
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

# ---- the look ------------------------------------------------------------------
# The boxes compared, from ONE table: each entry is the box's name, the
# native box's name (tests/hotkeys_pictures.rs) and where today's box is in
# gallery/web/hotkeys-scenes.mjs's geometry. The expected count is the
# table's own length, so a box cannot be dropped from one side only, and a
# box that is missing on either side is unmeasured and fails.
function Hk-Table {
  $t = New-Object System.Collections.ArrayList
  [void]$t.Add(@("toolbar Reset to defaults", "Reset to defaults (Button) 0", { param($g) $g.toolbarButtons[0] }))
  [void]$t.Add(@("toolbar Refresh", "Refresh (Button) 0", { param($g) $g.toolbarButtons[1] }))
  for ($i = 0; $i -lt $HK_ROWS.Count; $i++) {
    $name = $HK_ROWS[$i][0]; $index = $i
    [void]$t.Add(@("row $name", "$name (Groupbox) 0", { param($g) $g.rows[$index].box }.GetNewClosure()))
    [void]$t.Add(@("shortcut $name", "$name (shortcut)", { param($g) $g.rows[$index].bind }.GetNewClosure()))
    if ($i -ge 1) {
      $slot = $i - 1
      [void]$t.Add(@("choice $name", "Act on key press or release (TabList) $slot", { param($g) $g.rows[$index].triggers }.GetNewClosure()))
    }
  }
  , $t
}
$HK_TABLE = Hk-Table
$HK_BOX_COUNT = $HK_TABLE.Count
# Every box of today's page that is not in the table, with why.
$HK_LEFT_OUT = @(
  "row names and lines: text boxes the width of their words, which Chromium's hinted text and Slint's differ in by design; the row box above them and the shortcut beside them are compared",
  "the 'Global shortcuts' label and the hold note: text boxes of the same kind",
  "the card: the page's own padding is the rows' and toolbar's edges"
)
function Wait-Still($h, [string]$what, [int]$seconds = 5) {
  $c = Client $h
  $until = (Get-Date).AddSeconds($seconds)
  $last = [Px]::Grab($c.x, $c.y, $c.w, $c.h)
  try {
    while ($true) {
      Start-Sleep -Milliseconds 150
      $now = [Px]::Grab($c.x, $c.y, $c.w, $c.h)
      $same = [int]([Px]::Diff($last, $now, 0, 0, $c.w, $c.h, 0).Split(",")[0]) -eq 0
      $last.Dispose(); $last = $now
      if ($same) { return $true }
      if ((Get-Date) -gt $until) { Note "$what was still changing after $seconds s"; return $false }
    }
  } finally { $last.Dispose() }
}
function Look-Scene($h) {
  Request "page Home"
  # Local AI on: today's capture shows Transform selection's own hint (its
  # mock has Local AI on), not the "Off while Local AI is off" line.
  Request "hotkeys-local-ai on"
  Request "page Hotkeys"
  [void](Wait-Shown $h { param($w) [bool]((Page-Title $h) -eq "Hotkeys" -and (Bind-El $h "Open Scribe")) } "the Hotkeys page's rows" 15)
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int]($fac * 100)
  $lookCheck = @("hotkeys-look-$pct", "The Hotkeys page beside today's, at $pct%")
  $boxesCheck = @("hotkeys-boxes-$pct", "Every box of the page within one device pixel of today's, at $pct%")
  # today-baseline.ps1 captures the page at every scale, 125 percent too.
  $todayDir = Today-Pictures "hotkeys" $pct $lookCheck $boxesCheck -pkAllScales
  if (-not $todayDir) { return }
  $tg = Get-Content -Raw (Join-Path $todayDir "geometry.json") | ConvertFrom-Json
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
  $script:logicalW = $Width
  Request "size $Width $Height"
  Request "badge off"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 600
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $toPx = { param($b) if (-not $b) { return $null }; @([int][math]::Floor($b[0] * $fac), [int][math]::Floor($b[1] * $fac), [int][math]::Ceiling($b[2] * $fac), [int][math]::Ceiling($b[3] * $fac)) }
  $pairs = New-Object System.Collections.ArrayList
  $scene = "default"
  foreach ($theme in @("midnight", "daylight")) {
    Request "theme $theme"
    Look-Scene $h
    [void](Bring-Front $h); Mouse-Away; $settled = Wait-Still $h "the $scene scene in $theme"
    $nb = Shot-Client $h "look-$pct\native-$scene-$theme"
    $tf = Join-Path $todayDir "$scene-$theme.png"
    $pair = [ordered]@{ scene = $scene; theme = $theme; scale = $pct; settled = $settled; native = @($nb.Width, $nb.Height) }
    $g = $tg.$scene
    if (Test-Path $tf) {
      $tb = [Drawing.Bitmap]::FromFile($tf)
      $pair.today = @($tb.Width, $tb.Height)
      $tw = $tb.Width; $th = $tb.Height
      $regions = [ordered]@{
        whole = @(0, 0, $tw, $th)
        page = @([int][math]::Round(190 * $fac), [int][math]::Round(32 * $fac), ($tw - [int][math]::Round(190 * $fac)), ($th - [int][math]::Round(32 * $fac)))
      }
      if ($g) {
        if ($g.toolbar) { $regions.toolbar = & $toPx $g.toolbar }
        if ($g.rows -and $g.rows.Count) { $regions.firstRow = & $toPx $g.rows[0].box; $regions.lastRow = & $toPx $g.rows[$g.rows.Count - 1].box }
      }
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
    # Box by box (Midnight), in device pixels: the native boxes as Slint lays
    # them out in the shell's own font at this scale and window size
    # (tests/hotkeys_pictures.rs, SCRIBE_HOTKEYS_FONT=system), today's from
    # its CSS boxes, both through the one table.
    if ($theme -eq "midnight") {
      $ngFile = Join-Path $NativeGeometry "default-geometry-$pct.json"
      if ($g -and $NativeGeometry -and (Test-Path $ngFile)) {
        $ng = Get-Content -Raw $ngFile | ConvertFrom-Json
        $nativeBoxes = [ordered]@{}; $todayBoxes = [ordered]@{}
        foreach ($entry in $HK_TABLE) {
          $nativeBoxes[$entry[0]] = $ng.($entry[1])
          $todayBoxes[$entry[0]] = & ($entry[2]) $g
        }
        # Every box on all four edges, at every scale: the button's
        # 32 px floor (today's .hotkeys-bind min-height) makes the rows as
        # tall as Chromium's at 150% too.
        $report.look["boxes$pct"] = Compare-Boxes $nativeBoxes $todayBoxes $fac $Height
        $heights = [ordered]@{}
        foreach ($row in $HK_ROWS) {
          $nbx = ProofKit-Box $nativeBoxes["row $($row[0])"]; $tbx = ProofKit-Box $todayBoxes["row $($row[0])"]
          if ($nbx -is [double[]] -and $tbx -is [double[]]) { $heights[$row[0]] = [math]::Round(($nbx[3] - $tbx[3]) * $fac, 2) } else { $heights[$row[0]] = $null }
        }
        $report.look["rowHeights$pct"] = $heights
      }
    }
    $nb.Dispose()
    [void]$pairs.Add($pair)
    Log ("look $pct% $scene ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 6))
  }
  $report.look["hotkeys$pct"] = $pairs
  $missing = @($pairs | Where-Object { $_.missing })
  $unsettled = @($pairs | Where-Object { -not $_.settled })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  Check-All $lookCheck[0] $lookCheck[1] ([ordered]@{
    "every picture of today's page is there" = @([bool]($missing.Count -eq 0), "$($missing.Count) missing")
    "both themes pictured" = @([bool]($pairs.Count -eq 2), "$($pairs.Count) pairs")
    "each picture was taken once the window had settled" = @([bool]($unsettled.Count -eq 0), $(if ($unsettled.Count) { 'not settled: ' + (($unsettled | ForEach-Object { "$($_.scene) $($_.theme)" }) -join ', ') } else { 'all settled' }))
  }) "share of pixels more than 24 of 255 apart in a channel, per region (report-only, no pass line: Chromium's and Slint's text antialiasing differ on every glyph): $said" "L"
  Box-Check $boxesCheck[0] $boxesCheck[1] $report.look["boxes$pct"] $HK_BOX_COUNT
  $rh = $report.look["rowHeights$pct"]
  $rhFacts = [ordered]@{}
  if ($rh) {
    foreach ($k in $rh.Keys) { $rhFacts["row '$k' is $($rh[$k]) device px taller than today's, at most 1.05"] = [bool]($null -ne $rh[$k] -and [math]::Abs([double]$rh[$k]) -le 1.05) }
  } else { $rhFacts["row heights were measured"] = $false }
  Check-All "hotkeys-row-heights-$pct" "Every row's own height within one device pixel of today's, at $pct%" $rhFacts "every box is compared on all four edges at $pct%, with no excuse" "L"
  Note "boxes of today's page not compared at $pct%: $($HK_LEFT_OUT -join '; ')"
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
