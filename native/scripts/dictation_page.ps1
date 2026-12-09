# The Stage 4 proofs of the native Dictation page (docs/NATIVE-PHASE3.md,
# Stage 4; docs/PARITY.md, "Dictation, behavior by behavior"), on a hosted
# Windows runner: the release exe's real window on the fixture Dictation
# engine (`--frame-proof`: settings kept in memory, every command it hears
# written to dictation-page-calls.txt), driven with real keys and mouse
# (SendInput) and read back through UI Automation and the screen.
#
# The page's files are named `dictation_page` (scripts/dictation.ps1 is
# Stage 2's real dictation through the pill and the tray, not this page).
#
#   D  every behavior of today's page: "After dictation" by mouse and by the
#      arrow keys (the Insert method row comes and goes with it), the insert
#      method's list by mouse and by keyboard, the pill's switch and its
#      style, a refused save with the error line and Refresh, each reaching
#      the engine with today's settings patch;
#   K  every control reached by Tab in today's order, and every control
#      named for a screen reader;
#   M  memory: the page open, after leaving it and after closing the window.
#
# With -Look it draws the page in each pictured state beside today's
# (-Today\dictation_page, from native/gallery/web/frame-capture.mjs) in
# Midnight and Daylight instead, and measures every box against today's.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\dictation_page.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out dictation_page-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "dictation_page-out",
  [switch]$Look,
  [string]$Today = "",
  [string]$Scale = "1",
  [int]$Width = 1120,
  [int]$Height = 760,
  # With -Look: the native page's exact boxes (tests/dictation_page_pictures.rs
  # with SCRIBE_DICTATION_PAGE_PICTURES and SCRIBE_DICTATION_PAGE_FONT=system).
  [string]$NativeGeometry = "",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "dictation_page.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-dictation-page-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "dictation_page.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
# The words under each setting are its group's description, which a screen
# reader reads and Windows reports as FullDescription. The managed UI
# Automation client this script uses has no FullDescription (it predates it),
# so the words are checked headless (tests/dictation_page.rs) and seen in the
# pictures here, not read back.
function Calls { $f = Join-Path $script:dataDir "dictation-page-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
# How many commands the fixture engine has heard so far: take it before an
# action and hand it to `Heard`. The journal only grows, and earlier checks
# wrote the same calls, so only a line after the mark proves the action.
function Mark { @(Calls).Count }
function Heard([string]$call, [int]$since) {
  try { [void](Wait-Until "the Dictation engine to hear '$call'" { @(Calls | Select-Object -Skip $since) -contains $call } 10); $true } catch { $false }
}
# The focused element, once it is the one named (or whatever has the focus
# after a few seconds, for the evidence).
function Focus-On([string]$name) {
  [void](Shows { (Focused).name -eq $name } 3)
  Focused
}
# Whether the page comes to show what $test asks within a few seconds: every
# read after an action waits for it, never a fixed pause and one read.
function Shows([scriptblock]$test, [int]$seconds = 5) {
  try { [void](Wait-Until "the page to show it" $test $seconds); $true } catch { $false }
}
# Waits until the save the fixture just heard has finished on screen: the
# page disables every control while a save runs, and `Heard` returns when
# the fixture wrote its line, before the page hears back. A key sent
# before then goes to a disabled control.
function Settled($h) {
  [void](Shows { $pillSwitch = Switch-El $h; $pillSwitch -and $pillSwitch.Current.IsEnabled })
}
function Last-Call { $c = @(Calls); if ($c.Count) { $c[-1] } else { "" } }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# The page opened fresh on a fixture scene (another page first, so its
# state starts over).
function Fresh-Page($h, [string]$scene = "default") {
  Open-Page $h "Home"
  Request "dictation-page $scene"
  Open-Page $h "Dictation"
  [void](Wait-Until "the page's controls" { Find-El $h "After you dictate" "Group" } 10)
  Mouse-Away
}
# A control by name, whatever UI Automation calls its type (a switch may be
# a button or a check box).
function Control($h, [string]$name, [string[]]$types) {
  foreach ($t in $types) { $e = Find-El $h $name $t; if ($e) { return $e } }
  $null
}
function Option($h, [string]$name) { Find-El $h $name "TabItem" }
function Combo($h, [string]$name) { Find-El $h $name "ComboBox" }
function Switch-El($h) { Control $h "Show floating pill" @("Button", "CheckBox") }
function Chosen($h, [string]$name) {
  $e = Option $h $name; if (-not $e) { return $false }
  $p = $null
  if ($e.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref]$p)) { return $p.Current.IsSelected }
  if ($e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { return $p.Current.ToggleState -eq "On" }
  $false
}
function Toggled($e) {
  if (-not $e) { return $null }
  $p = $null
  if ($e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { return $p.Current.ToggleState -eq "On" }
  $null
}
function Value-Of($e) { if ($e) { (Describe $e).value } else { "" } }
# Picks a row of the open list of a drop-down with the mouse, where it is
# drawn: under the field (UI Automation places a Slint pop-up's rows as if
# it sat at the window's corner, as history.ps1 found for the calendar).
function Pick-Row($h, $combo, [int]$index, [string]$name) {
  $item = Find-Anywhere $h $name "ListItem"
  if (-not $item) { throw "the list has no row '$name'" }
  $rh = (Rect-Of $item).h
  $r = Rect-Of $combo
  Click-At ($r.x + [int]($r.w / 2)) ($r.y + $r.h + 2 + [int]($index * $rh + $rh / 2))
}

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "dictation-page"
  $h = Wait-Window; Start-Sleep -Seconds 3
  [void](Bring-Front $h)
  Fresh-Page $h

  Try-Check "D" "page" "The two cards and four settings show today's words and the stored values" {
    Dump-Tree $h "dictation-page"
    Shot-Client $h "dictation-page" | ForEach-Object { $_.Dispose() }
    $cards = @("After you dictate", "Floating pill" | Where-Object { Find-El $h $_ "Group" })
    $rows = @("After dictation", "Insert method", "Show floating pill", "Pill style" | Where-Object { Find-El $h $_ "Group" })
    $ok = $cards.Count -eq 2 -and $rows.Count -eq 4 -and (Chosen $h "Insert at cursor") -and (Value-Of (Combo $h "Insert method")) -eq "Paste, keeps your clipboard" -and (Toggled (Switch-El $h)) -eq $true -and (Value-Of (Combo $h "Pill style")) -eq "Waveform and text"
    Check "D" "page" "The two cards and four settings show the stored values" (Verdict $ok) "cards: $($cards -join ', '); rows: $($rows -join ', '); Insert at cursor chosen: $(Chosen $h 'Insert at cursor'); Insert method '$(Value-Of (Combo $h 'Insert method'))'; the pill's switch on: $(Toggled (Switch-El $h)); Pill style '$(Value-Of (Combo $h 'Pill style'))'"
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $all = @(All-Els $h)
    $nameless = @(foreach ($e in $all) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "ListItem", "List") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check "K" "names" "Every control has a name a screen reader reads" (Verdict ($all.Count -gt 0 -and $nameless.Count -eq 0)) "$($all.Count) elements read; $(if ($nameless.Count) { 'nameless: ' + ($nameless -join '; ') } else { 'none nameless' })"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in today's order, then leaves the page" {
    Fresh-Page $h
    # A click on the chosen option gives it the focus and changes nothing.
    $m = Mark
    Click-El (Option $h "Insert at cursor")
    $first = Focus-On "Insert at cursor"
    $stops = New-Object System.Collections.ArrayList
    $want = @("Insert method", "Show floating pill", "Pill style")
    foreach ($name in $want) { Press "Tab"; [void]$stops.Add((Focus-On $name).name) }
    # Past the page: wait until the focus has left Pill style.
    Press "Tab"; [void](Shows { (Focused).name -ne "Pill style" } 3); [void]$stops.Add((Focused).name)
    $saved = @(Calls | Select-Object -Skip $m | Where-Object { $_ -like "set *" })
    $ok = $first.name -eq "Insert at cursor" -and ((@($stops | Select-Object -First 3) -join "|") -eq ($want -join "|")) -and $stops.Count -eq 4 -and $stops[3] -and $stops[3] -notin @("Insert at cursor", "Copy only", "Save only", "Insert method", "Show floating pill", "Pill style") -and $saved.Count -eq 0
    Check "K" "tab-order" "Tab reaches every control in today's order, then leaves the page" (Verdict $ok) "a click on Insert at cursor focused $(Short $first) and saved $(if ($saved.Count) { $saved -join ', ' } else { 'nothing' }); then Tab reached $($stops -join ', ')"
  }

  Try-Check "D" "after-mouse" "After dictation by mouse: Copy only and Save only hide the Insert method row, Insert at cursor brings it back" {
    Fresh-Page $h
    $m = Mark; Click-El (Option $h "Copy only"); $copy = Heard "set outputMode=copy_clipboard" $m; Settled $h
    $gone = Shows { -not (Combo $h "Insert method") }
    Shot-Client $h "dictation-page-copy" | ForEach-Object { $_.Dispose() }
    $m = Mark; Click-El (Option $h "Save only"); $save = Heard "set outputMode=save_only" $m; Settled $h
    $m = Mark; Click-El (Option $h "Insert at cursor"); $insert = Heard "set outputMode=auto_paste" $m; Settled $h
    $back = Shows { [bool](Combo $h "Insert method") }
    $ok = $copy -and $gone -and $save -and $insert -and $back
    Check "D" "after-mouse" "After dictation by mouse: Copy only and Save only hide the Insert method row, Insert at cursor brings it back" (Verdict $ok) "Copy only saved: $copy, the Insert method row went: $gone; Save only saved: $save; Insert at cursor saved: $insert and the row came back: $back"
  }

  Try-Check "D" "after-keys" "After dictation by keyboard: the arrow keys move the choice and save it" {
    Fresh-Page $h
    Click-El (Option $h "Insert at cursor")
    $start = Focus-On "Insert at cursor"
    $m = Mark; Press "Right"; $copy = Heard "set outputMode=copy_clipboard" $m; Settled $h
    $chosen = Shows { Chosen $h "Copy only" }
    # The focus went with the choice: Tab leaves the control for the pill's
    # switch (the Insert method row is gone), Shift+Tab comes back to it.
    Press "Tab"; $f = Focus-On "Show floating pill"
    Press "Tab" @("Shift"); $g = Focus-On "Copy only"
    $m = Mark; Press "Right"; $save = Heard "set outputMode=save_only" $m; Settled $h
    $m = Mark; Press "Left"; $copyAgain = Heard "set outputMode=copy_clipboard" $m; Settled $h
    $m = Mark; Press "Left"; $insert = Heard "set outputMode=auto_paste" $m; Settled $h
    $back = Shows { Chosen $h "Insert at cursor" }
    $ok = $start.name -eq "Insert at cursor" -and $copy -and $chosen -and $f.name -eq "Show floating pill" -and $g.name -eq "Copy only" -and $save -and $copyAgain -and $insert -and $back
    Check "D" "after-keys" "After dictation by keyboard: the arrow keys move the choice and the focus, and save it" (Verdict $ok) "a click focused $(Short $start); Right saved Copy only: $copy (chosen: $chosen); Tab went to $(Short $f); Shift+Tab came back to $(Short $g); Right saved Save only: $save; Left saved Copy only: $copyAgain; Left again Insert at cursor: $insert (chosen: $back)"
  }

  Try-Check "D" "method-mouse" "The insert method's list by mouse: a click opens it, a click on a row picks it" {
    Fresh-Page $h
    $combo = Combo $h "Insert method"
    Click-El $combo; [void](Shows { Find-Anywhere $h "Type it out" "ListItem" })
    Shot-Client $h "dictation-page-method-open" | ForEach-Object { $_.Dispose() }
    $m = Mark; Pick-Row $h $combo 2 "Type it out"
    $typed = Heard "set pasteMethod=direct_insert" $m; Settled $h
    [void](Shows { (Value-Of (Combo $h "Insert method")) -eq "Type it out" })
    $value = Value-Of (Combo $h "Insert method")
    $closed = Shows { -not (Find-Anywhere $h "Type it out" "ListItem") }
    Check "D" "method-mouse" "The insert method's list by mouse: a click opens it, a click on a row picks it" (Verdict ($typed -and $value -eq "Type it out" -and $closed)) "a click on the third row saved it: $typed; the field says '$value'; the list closed: $closed"
  }

  Try-Check "D" "method-keys" "The insert method by keyboard: the arrow keys on the field, and Alt+Down, the arrows and Enter in its list" {
    Fresh-Page $h
    Click-El (Option $h "Insert at cursor"); $start = Focus-On "Insert at cursor"
    Press "Tab"; $f = Focus-On "Insert method"
    # Paste and keep differs from the default in the output mode only:
    # today's sends only what changed.
    $m = Mark; Press "Down"; $keep = Heard "set outputMode=copy_and_paste" $m; Settled $h
    Press "Down" @("Alt")
    $open = Shows { [bool](Find-Anywhere $h "Type it out" "ListItem") }
    $m = Mark; Press "Down"; Press "Enter"; $typed = Heard "set outputMode=auto_paste pasteMethod=direct_insert" $m; Settled $h
    [void](Shows { (Value-Of (Combo $h "Insert method")) -eq "Type it out" })
    $value = Value-Of (Combo $h "Insert method")
    Check "D" "method-keys" "The insert method by keyboard: the arrow keys on the field, and Alt+Down, the arrows and Enter in its list" (Verdict ($start.name -eq "Insert at cursor" -and $f.name -eq "Insert method" -and $keep -and $open -and $typed -and $value -eq "Type it out")) "a click focused $(Short $start); Tab from it reached $(Short $f); Down saved paste and keep: $keep; Alt+Down opened the list: $open; Down and Enter saved Type it out: $typed; the field says '$value'"
  }

  Try-Check "D" "pill" "The pill's switch by mouse and by Space, and its style by the arrow keys and by mouse" {
    Fresh-Page $h
    $m = Mark; Click-El (Switch-El $h); $off = Heard "set showFloatingPill=false" $m; Settled $h
    $offShown = Shows { (Toggled (Switch-El $h)) -eq $false }
    Shot-Client $h "dictation-page-pill-off" | ForEach-Object { $_.Dispose() }
    $styleOn = (Combo $h "Pill style").Current.IsEnabled
    $onSwitch = Focus-On "Show floating pill"
    $m = Mark; Press "Space"; $on = Heard "set showFloatingPill=true" $m; Settled $h
    Press "Tab"; $f = Focus-On "Pill style"
    $m = Mark; Press "Up"; $wave = Heard "set pillDisplayMode=visualizer" $m; Settled $h
    $combo = Combo $h "Pill style"
    Click-El $combo; [void](Shows { Find-Anywhere $h "Dot" "ListItem" })
    $m = Mark; Pick-Row $h $combo 0 "Dot"; $dot = Heard "set pillDisplayMode=dot" $m; Settled $h
    [void](Shows { (Value-Of (Combo $h "Pill style")) -eq "Dot" })
    $value = Value-Of (Combo $h "Pill style")
    Check "D" "pill" "The pill's switch by mouse and by Space, and its style by the arrow keys and by mouse" (Verdict ($off -and $offShown -and $styleOn -and $onSwitch.name -eq "Show floating pill" -and $on -and $f.name -eq "Pill style" -and $wave -and $dot -and $value -eq "Dot")) "a click turned the pill off: $off (the switch says off: $offShown; its style stays usable, as today's: $styleOn); with the focus on $(Short $onSwitch), Space turned it on: $on; Tab reached $(Short $f), Up saved Waveform: $wave; a click on the list's first row saved Dot: $dot; the field says '$value'"
  }

  Try-Check "D" "error" "A refused save puts the choice back and says why; Refresh reads the settings again and keeps the line" {
    Fresh-Page $h
    Request "dictation-page-fail The settings could not be saved."
    $m = Mark; Click-El (Option $h "Save only"); $tried = Heard "set outputMode=save_only" $m
    $said = Shows { Has-Text $h "The settings could not be saved." }
    $back = Shows { Chosen $h "Insert at cursor" }; Settled $h
    Shot-Client $h "dictation-page-error" | ForEach-Object { $_.Dispose() }
    # Stored settings that differ from what the page shows (Type it out), so
    # the line is read once Refresh's answer is drawn, not before.
    Request "dictation-page-store type"
    $m = Mark; Click-El (Find-El $h "Refresh" "Button"); $read = Heard "settings" $m; Settled $h
    $drawn = Shows { (Value-Of (Combo $h "Insert method")) -eq "Type it out" }
    $kept = $drawn -and (Has-Text $h "The settings could not be saved.")
    $m = Mark; Click-El (Option $h "Copy only"); $next = Heard "set outputMode=copy_clipboard" $m; Settled $h
    $cleared = Shows { -not (Has-Text $h "The settings could not be saved.") }
    Check "D" "error" "A refused save puts the choice back and says why; Refresh reads the settings again and keeps the line" (Verdict ($tried -and $said -and $back -and $read -and $kept -and $next -and $cleared)) "Save only was tried: $tried and refused; the error line said it: $said; Insert at cursor chosen again: $back; Refresh read the settings: $read, drew them (Type it out): $drawn, and kept the line: $kept; the next save ($next) cleared it: $cleared"
  }
  Stop-Shell

  # ---- memory ----
  Try-Check "M" "memory" "Memory: the page open, after leaving it, after closing the window" {
    Start-Shell "memory" "" @("--minimized")
    Start-Sleep -Seconds 12
    $m0 = Sample "window never opened (12 s after a sign-in start)"
    Second-Launch
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    $m1 = Sample "window open on Home"
    Open-Page $hm "Dictation"; Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "Dictation open"
    Open-Page $hm "Home"; Mouse-Away; Start-Sleep -Seconds 3
    $m3 = Sample "after leaving Dictation (Home open)"
    Click-El (Find-El $hm "Close" "Button"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    $ok = $m2.windowExists -and -not $m4.windowExists
    Check "M" "memory" "Memory: the page open, after leaving it, after closing the window" (Verdict $ok) (($report.memory | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB (commit $($_.privateBytesMb) MB)" }) -join "; ")
    Stop-Shell
  }
}

# ---- the look ------------------------------------------------------------------
# The states today's capture pictures (gallery/web/dictation_page-scenes.mjs).
$LOOK_SCENES = @("default", "type", "copy", "pill-off")
# The boxes compared, by the names both sides write, in every scene but those
# a scene leaves out ($LEFT_OUT); $BOX_COUNT is what that comes to. (Not
# named $BOXES: PowerShell's names have no case, and Run-Look keeps $boxes.)
$BOX_NAMES = @("After you dictate (Groupbox)", "Floating pill (Groupbox)", "After dictation (Groupbox)", "Insert method (Groupbox)",
  "Show floating pill (Groupbox)", "Pill style (Groupbox)", "Segmented 0", "Insert at cursor (Tab)", "Copy only (Tab)", "Save only (Tab)",
  "Insert method (Combobox)", "Pill style (Combobox)", "Show floating pill (Switch)")
# The boxes a scene does not draw on either side: Copy only has no Insert
# method row.
$LEFT_OUT = @{ copy = @("Insert method (Groupbox)", "Insert method (Combobox)") }
$LEFT_OUT_COUNT = (@($LEFT_OUT.Values | ForEach-Object { @($_).Count }) | Measure-Object -Sum).Sum
$BOX_COUNT = $LOOK_SCENES.Count * $BOX_NAMES.Count - $LEFT_OUT_COUNT
# Whether the page shows the look scene `$scene` (fixtures.rs `scene`): the
# Dictation page open, its choice, method and switch as the scene sets them.
function Scene-Shown($h, [string]$scene) {
  if ((Page-Title $h) -ne "Dictation") { return $false }
  $pill = Toggled (Switch-El $h)
  switch ($scene) {
    "default" { (Chosen $h "Insert at cursor") -and (Value-Of (Combo $h "Insert method")) -eq "Paste, keeps your clipboard" -and $pill -eq $true }
    "type" { (Chosen $h "Insert at cursor") -and (Value-Of (Combo $h "Insert method")) -eq "Type it out" -and $pill -eq $true }
    "copy" { (Chosen $h "Copy only") -and -not (Combo $h "Insert method") -and $pill -eq $true }
    "pill-off" { (Chosen $h "Insert at cursor") -and $pill -eq $false }
    default { $false }
  }
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int]($fac * 100)
  # Today's app pictures this page at 100, 125 and 150 percent
  # (today-baseline.ps1 passes --dictation-page at each), so at every scale
  # a missing capture or its capture-failed.txt fails both look checks and
  # says why (-pkAllScales).
  $todayDir = Today-Pictures "dictation_page" $pct @("dictation_page-look-$pct", "The Dictation page beside today's, at $pct%") @("dictation_page-boxes-$pct", "Every box of the page within one device pixel of today's, at $pct%") -pkAllScales
  if (-not $todayDir) { return }
  $tg = Get-Content -Raw (Join-Path $todayDir "geometry.json") | ConvertFrom-Json
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
  Request "size $Width $Height"
  Request "badge off"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 600
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $toPx = { param($b) if (-not $b) { return $null }; @([int][math]::Floor($b[0] * $fac), [int][math]::Floor($b[1] * $fac), [int][math]::Ceiling($b[2] * $fac), [int][math]::Ceiling($b[3] * $fac)) }
  $pairs = New-Object System.Collections.ArrayList
  $boxes = [ordered]@{}; $worst = 0.0; $unmeasured = @(); $worstAt = ""; $leftOut = @(); $unshown = @()
  foreach ($theme in @("midnight", "daylight")) {
    Request "theme $theme"
    foreach ($scene in $LOOK_SCENES) {
      Request "page Home"; Request "dictation-page $scene"; Request "page Dictation"
      [void](Bring-Front $h); Mouse-Away
      $shown = Shows { Scene-Shown $h $scene } 10
      if (-not $shown) { $unshown += "$scene $theme"; Note "the $scene scene did not show in $theme within 10 s; pictured as it was, and the look fails" }
      # The tree is read before the frame is painted: one frame's margin.
      Start-Sleep -Milliseconds 200
      $nb = Shot-Client $h "look-$pct\native-$scene-$theme"
      $tf = Join-Path $todayDir "$scene-$theme.png"
      $pair = [ordered]@{ scene = $scene; theme = $theme; scale = $pct; shown = $shown; native = @($nb.Width, $nb.Height) }
      $g = if ($tg) { $tg.$scene } else { $null }
      if (Test-Path $tf) {
        $tb = [Drawing.Bitmap]::FromFile($tf)
        $pair.today = @($tb.Width, $tb.Height)
        $tw = $tb.Width; $th = $tb.Height
        $regions = [ordered]@{
          whole = @(0, 0, $tw, $th)
          page = @([int][math]::Round(190 * $fac), [int][math]::Round(32 * $fac), ($tw - [int][math]::Round(190 * $fac)), ($th - [int][math]::Round(32 * $fac)))
        }
        if ($g) {
          foreach ($k in @("After you dictate (Groupbox)", "Floating pill (Groupbox)")) { if ($g.$k) { $regions[$k] = & $toPx $g.$k } }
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
      # Box by box (Midnight), in device pixels: the native page's boxes as
      # Slint lays them out in the shell's own font at this scale and size
      # (tests/dictation_page_pictures.rs), today's from its CSS boxes, both
      # times the scale, and how far each edge is apart.
      if ($theme -eq "midnight") {
        $ngFile = Join-Path $NativeGeometry "$scene-geometry-$pct.json"
        $ng = if ($NativeGeometry -and (Test-Path $ngFile)) { Get-Content -Raw $ngFile | ConvertFrom-Json } else { $null }
        $sb = [ordered]@{}
        foreach ($k in $BOX_NAMES) {
          $n0 = if ($ng) { $ng.$k } else { $null }; $t = if ($g) { $g.$k } else { $null }
          # A box the scene leaves out ($LEFT_OUT), which neither side has, is
          # not a miss; any other box missing is.
          if ($LEFT_OUT.ContainsKey($scene) -and $k -in $LEFT_OUT[$scene] -and -not $n0 -and -not $t -and $ng -and $g) {
            $leftOut += "$scene $k (neither side draws it in this scene)"; continue
          }
          if (-not $n0 -or -not $t) { $unmeasured += "$scene $k"; continue }
          $n = @(($n0[0] * $fac), ($n0[1] * $fac), (($n0[0] + $n0[2]) * $fac), (($n0[1] + $n0[3]) * $fac))
          $d = @(($t[0] * $fac), ($t[1] * $fac), (($t[0] + $t[2]) * $fac), (($t[1] + $t[3]) * $fac))
          $apart = @(0..3 | ForEach-Object { [math]::Round($n[$_] - $d[$_], 2) })
          foreach ($a in $apart) { if ([math]::Abs($a) -gt $worst) { $worst = [math]::Abs($a); $worstAt = "$scene $k" } }
          $sb[$k] = [ordered]@{ native = @($n | ForEach-Object { [math]::Round($_, 2) }); today = @($d | ForEach-Object { [math]::Round($_, 2) }); apart = $apart }
        }
        $boxes[$scene] = $sb
      }
      $nb.Dispose()
      [void]$pairs.Add($pair)
      Log ("look $pct% $scene ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 6))
    }
  }
  $report.look["dictation_page$pct"] = $pairs
  $report.look["boxes$pct"] = [ordered]@{ worstDevicePx = $worst; worstBox = $worstAt; unmeasured = $unmeasured; leftOut = $leftOut; unshown = $unshown; scenes = $boxes }
  $missing = @($pairs | Where-Object { $_.missing })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  Check "L" "dictation_page-look-$pct" "The Dictation page beside today's, at $pct%" (Verdict ($unshown.Count -eq 0 -and $missing.Count -eq 0 -and $pairs.Count -eq 2 * $LOOK_SCENES.Count)) "$(if ($unshown.Count) { "scenes that did not show: $($unshown -join ', '); " })$($pairs.Count) of $(2 * $LOOK_SCENES.Count) pairs pictured; the shares below are for the eye and not judged, since hinted Segoe UI in WebView2 and Slint's unhinted text differ at every glyph edge (the boxes are the measured check): share of pixels more than 24 of 255 apart in a channel, per region: $said"
  $boxSaid = (@($boxes.Keys) | ForEach-Object { $s = $_; "$s`: " + ((@($boxes[$s].Keys) | ForEach-Object { "$_ $($boxes[$s][$_].apart -join '/')" }) -join "; ") }) -join " | "
  $compared = (@($boxes.Keys) | ForEach-Object { $boxes[$_].Count } | Measure-Object -Sum).Sum
  Check "L" "dictation_page-boxes-$pct" "Every box of the page within one device pixel of today's, at $pct%" (Verdict ($boxes.Count -eq $LOOK_SCENES.Count -and $compared -eq $BOX_COUNT -and $leftOut.Count -eq $LEFT_OUT_COUNT -and $unmeasured.Count -eq 0 -and $worst -le 1.05)) "$compared of $BOX_COUNT boxes compared; worst edge $worst device px ($worstAt); per box, left/top/right/bottom apart in device px: $boxSaid$(if ($unmeasured.Count) { '; not measured: ' + ($unmeasured -join ', ') }); left out: $(if ($leftOut.Count) { $leftOut -join ', ' } else { 'none' })"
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
  Save-Report
}

$failed = @($report.checks | Where-Object { $_.result -eq "fail" })
$notRun = @($report.checks | Where-Object { $_.result -eq "not-run" })
Log "$($report.checks.Count) checks: $(@($report.checks | Where-Object { $_.result -eq 'pass' }).Count) passed, $($failed.Count) failed, $($notRun.Count) not run"
foreach ($f in $failed) { Log "FAILED $($f.proof) $($f.id): $($f.evidence)" }
if ($report.stopped) { Log "the run stopped early: $($report.stopped)"; if (-not $ReportOnly) { exit 1 } }
if ($failed.Count -and -not $ReportOnly) { exit 1 }
exit 0
