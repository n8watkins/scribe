# The Stage 4 proofs of the native History page (docs/NATIVE-PHASE3.md,
# "Stage 4, History"), on a hosted Windows runner: the release exe's real
# window on the fixture History engine (`--frame-proof`: invented
# transcripts, a player that plays nothing, every command it hears written to
# history-calls.txt), driven with real keys and mouse (SendInput) and read
# back through UI Automation and the screen.
#
#   H  every behavior of today's page: the list, search, the date filter,
#      sort, See more, the selection and the combine preview, Copy, Open in
#      external editor, Insert, playback, delete and Clear all with their
#      dialogs, the error line, the Notes tab and the Settings button, by
#      keyboard and by mouse;
#   F  fixing a word where it is: a click and a drag on the words, the same
#      with the keyboard alone, a rule's word put back, and a dictation or a
#      change that arrives while the box is open;
#   K  every control reached by Tab in today's order, each one in view when
#      it has the focus, and every control named for a screen reader;
#   P  5,000 entries: opening, paging, scrolling and searching, timed, with
#      the window answering Windows throughout;
#   M  memory: never opened, History with 50 and 5,000 entries, after
#      leaving the page and after closing the window.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\history.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out history-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, the timings and the memory), pictures, accessibility trees and
# the shell's logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "history-out",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 2400
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "history.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-history-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Timeline", "Stats", "Transcribe a file", "Dictation", "Words", "Microphone", "Listening", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
$LOG_NAME = "history.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  timings = [ordered]@{}
  memory = New-Object System.Collections.ArrayList
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
function Calls { $f = Join-Path $script:dataDir "history-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Heard([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the History engine to hear '$call'" { @(Calls | Where-Object { $_ -eq $call }).Count -ge $count } 10); $true } catch { $false }
}
function Heard-Like([string]$pattern) {
  try { [void](Wait-Until "the History engine to hear '$pattern'" { @(Calls | Where-Object { $_ -like $pattern }).Count -ge 1 } 10); $true } catch { $false }
}
function Records($h) { foreach ($e in (Find-All $h "Text")) { try { $n = $e.Current.Name; if ($n -like "* local records") { return $n } } catch {} }; "" }
function Wait-Records($h, [string]$want, [int]$seconds = 20) {
  try { [void](Wait-Until "'$want'" { (Records $h) -eq $want } $seconds); $true } catch { $false }
}
function Rows($h) { @(Find-All $h "ListItem" | Sort-Object { (Rect-Of $_).y }) }
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Btns($h, [string]$name) { @(foreach ($e in (Find-All $h "Button")) { try { if ($e.Current.Name -eq $name) { $e } } catch {} }) | Sort-Object { (Rect-Of $_).y } }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# History opened fresh (another page first, so its state starts over), on
# a fixture scene, and its first page shown.
function Fresh-History($h, [string]$scene = "filled", [string]$want = "1-12 of 12 local records") {
  Open-Page $h "Home"
  Request "history $scene"
  Open-Page $h "History"
  if (-not (Wait-Records $h $want)) { throw "History did not show '$want' (it says '$(Records $h)')" }
  Mouse-Away
}
function Inside($r, $box) { $r.x -ge $box.x - 1 -and $r.y -ge $box.y - 1 -and ($r.x + $r.w) -le ($box.x + $box.w + 1) -and ($r.y + $r.h) -le ($box.y + $box.h + 1) }
function Timed([scriptblock]$body) { $w = [Diagnostics.Stopwatch]::StartNew(); [void](& $body); $w.ElapsedMilliseconds }
# Where a day of a date field's open calendar is drawn, on the screen: the
# kit's month grid (ui/kit/date.slint, MonthView) 4 px under the 132 px
# field at the date filter's right end, its days 28 px apart from 8 px in
# and 52 px down, Sunday first. At 100 percent (the proof's scale).
function Day-Point($fieldEdit, [int]$year, [int]$month, [int]$day) {
  $r = Rect-Of $fieldEdit
  $px = $r.x + $r.w - 132; $py = $r.y + $r.h + 4
  $slot = [int]([DateTime]::new($year, $month, 1).DayOfWeek) + $day - 1
  @(($px + 8 + ($slot % 7) * 28 + 2 + 12), ($py + 52 + [math]::Floor($slot / 7) * 28 + 2 + 12))
}
function Search-Field($h) { Find-El $h "Search transcripts" "Edit" }
function Clear-Search($h) { Click-El (Search-Field $h); Press "A" @("Ctrl"); Press "Back"; Start-Sleep -Milliseconds 400 }

# Fixing a word: the entries' texts, from the top; the open box's field; and
# whether the box went.
function Text-Stops($h) { @(foreach ($e in (Find-All $h "Button")) { try { if ($e.Current.Name -like "Fix * word*: *") { $e } } catch {} }) | Sort-Object { (Rect-Of $_).y } }
function Fix-Field($h) { Wait-Until "the box that fixes a word" { Find-El $h "What should this say?" "Edit" } 5 }
function Fix-Gone($h) { try { [void](Wait-Until "the box to go" { -not (Find-El $h "Fix a word" "Group") } 5); $true } catch { $false } }

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "history"
  $h = Wait-Window; Start-Sleep -Seconds 3
  [void](Bring-Front $h)
  Fresh-History $h
  $client = Client $h

  Try-Check "H" "list" "The list shows the fixtures as today's does" {
    $rows = Rows $h; $list = Find-El $h "Transcript archive" "List"
    Dump-Tree $h "history-filled"
    $first = if ($rows.Count) { $rows[0].Current.Name } else { "" }
    $ok = $list -and $rows.Count -ge 3 -and $first -like "Dec 7, 2026, *Move the tomato seedlings*" -and (Records $h) -eq "1-12 of 12 local records" -and (Btn $h "Select all") -and (Btn $h "Previous")
    Check "H" "list" "The list shows the fixtures as today's does" (Verdict $ok) "records: '$(Records $h)'; the list is named '$(if ($list) { $list.Current.Name })'; $($rows.Count) rows in view, the first said as '$first'"
  }

  Try-Check "K" "names" "Every control and row has a name a screen reader reads" {
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "ListItem", "List", "Tab") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check "K" "names" "Every control and row has a name a screen reader reads" (Verdict ($nameless.Count -eq 0)) "$(if ($nameless.Count) { 'nameless: ' + ($nameless -join '; ') } else { 'none nameless' })"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in today's order, and each one is in view" {
    Click-El (Search-Field $h); Press "Tab" @("Shift")
    $first = Focused
    $listBox = Rect-Of (Find-El $h "Transcript archive" "List")
    $stops = New-Object System.Collections.ArrayList; $outOfView = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt 140; $i++) {
      Press "Tab"; $f = Focused
      if ($f.name -eq "Minimize" -or $f.type -eq "(none)") { [void]$stops.Add((Short $f)); break }
      [void]$stops.Add((Short $f))
      $r = [ordered]@{ x = $f.rect[0]; y = $f.rect[1]; w = $f.rect[2]; h = $f.rect[3] }
      $inRow = $f.name -like "Fix a word: *" -or $f.name -in @("Select transcript for combine", "Make this a note", "Make this a dictation", "Show file", "See more", "Play recording", "Copy audio", "Copy to clipboard", "Open in external editor", "Insert into focused app", "Delete transcript")
      if ($inRow -and -not (Inside $r $listBox)) { [void]$outOfView.Add("$(Short $f) at $($f.rect -join ',')") }
    }
    $want = @("Edit 'Search transcripts'", "Button 'Clear all'", "Button 'Settings'", "Edit 'Filter from date'", "Edit 'Filter to date'", "ComboBox 'Sort transcripts'", "Button 'Select all'", "Button '1.8 GB audio, kept 30 days'")
    $head = @($stops | Select-Object -First $want.Count)
    $boxes = @($stops | Where-Object { $_ -eq "CheckBox 'Select transcript for combine'" }).Count
    $deletes = @($stops | Where-Object { $_ -eq "Button 'Delete transcript'" }).Count
    $plays = @($stops | Where-Object { $_ -eq "Button 'Play recording'" }).Count
    $audios = @($stops | Where-Object { $_ -eq "Button 'Copy audio'" }).Count
    $files = @($stops | Where-Object { $_ -eq "Button 'Show file'" }).Count
    $mores = @($stops | Where-Object { $_ -eq "Button 'See more'" }).Count
    $toNote = @($stops | Where-Object { $_ -eq "Button 'Make this a note'" }).Count
    $toDictation = @($stops | Where-Object { $_ -eq "Button 'Make this a dictation'" }).Count
    $texts = @($stops | Where-Object { $_ -like "Button 'Fix a word: *" }).Count
    $ok = ($first.type -eq "TabItem" -and $first.name -eq "Dictations") -and (($head -join "|") -eq ($want -join "|")) -and $boxes -eq 12 -and $texts -eq 12 -and $deletes -eq 12 -and $plays -eq 4 -and $audios -eq 4 -and $files -eq 4 -and $mores -eq 2 -and $toNote -eq 9 -and $toDictation -eq 3 -and $outOfView.Count -eq 0 -and $stops[-1] -eq "Button 'Minimize'"
    $report.timings.tabStops = $stops.Count
    Check "K" "tab-order" "Tab reaches every control in today's order, and each one is in view" (Verdict $ok) "Shift+Tab from the search reached $(Short $first); then $($stops.Count) Tabs: $($head -join ', '), ...; 12 rows gave $boxes check boxes, $toNote Make this a note, $toDictation Make this a dictation, $texts texts, $plays Play, $audios Copy audio, $files Show file, $mores See more and $deletes Delete buttons; the last Tab left the page for $($stops[-1]); out of view when focused: $(if ($outOfView.Count) { $outOfView -join '; ' } else { 'none' })"
    Set-Content (Join-Path $out "tab-stops.txt") $stops -Encoding utf8
  }

  Try-Check "H" "search" "Typing in the search finds entries, and none says so" {
    Fresh-History $h
    Click-El (Search-Field $h); Type-Keys "rye"
    $ms = Timed { Wait-Records $h "1-1 of 1 local records" }
    $one = (Records $h) -eq "1-1 of 1 local records"; $rows = Rows $h
    Clear-Search $h; $back = Wait-Records $h "1-12 of 12 local records"
    Click-El (Search-Field $h); Type-Keys "nothing like this"
    $none = Wait-Records $h "0-0 of 0 local records"; $said = Has-Text $h "No local transcript records match this view yet."
    Clear-Search $h; [void](Wait-Records $h "1-12 of 12 local records")
    $report.timings.searchTwelveMs = $ms
    Check "H" "search" "Typing in the search finds entries, and none says so" (Verdict ($one -and $rows.Count -eq 1 -and $back -and $none -and $said)) "'rye' left $($rows.Count) row ($ms ms after the last key, with today's 180 ms pause); emptied, 12 again: $back; 'nothing like this' left none: $none and said so: $said"
  }

  Try-Check "H" "date-filter" "The To date by keyboard filters the list, and Delete clears it" {
    Fresh-History $h
    Click-El (Find-El $h "Filter to date" "Edit")
    Press "Right"; Press "Right"; Press "Down"
    $value = (Describe (Find-El $h "Filter to date" "Edit")).value
    $none = Wait-Records $h "0-0 of 0 local records"
    $heard = Heard-Like "search * to=20??-??-??T??:??:?? sort=* offset=0"
    Press "Delete"; $all = Wait-Records $h "1-12 of 12 local records"
    Check "H" "date-filter" "The To date by keyboard filters the list, and Delete clears it" (Verdict ($none -and $heard -and $all -and $value -match '^\d\d/\d\d/\d{4}$')) "Down on the year set To to '$value' (a year back from today): no entries ($none), the engine searched with a 'to' bound ($heard); Delete emptied the field and the 12 came back: $all"
  }

  Try-Check "H" "date-limits" "From's calendar offers no day after To (and To's none before From)" {
    Fresh-History $h
    # To a year back from today, by keyboard.
    Click-El (Find-El $h "Filter to date" "Edit"); Press "Right"; Press "Right"; Press "Down"
    $to = (Describe (Find-El $h "Filter to date" "Edit")).value
    # From's calendar opens on today's month: every day is after To.
    # F4 opens a date field's calendar (Space is the field's own click).
    Click-El (Find-El $h "Filter from date" "Edit"); Press "F4"; Start-Sleep -Milliseconds 600
    $now = Get-Date
    $month = (Get-Culture).DateTimeFormat.GetMonthName($now.Month)
    $todayDay = Find-Anywhere $h "$($now.Day) $month $($now.Year)" "Button"
    $todayOff = $todayDay -and -not $todayDay.Current.IsEnabled
    # UI Automation places the calendar's days as if the pop-up sat at the
    # window's corner (a Slint pop-up's offset is left out), so a day is
    # clicked where it is drawn: the kit's month grid under the field.
    $fromEdit = Find-El $h "Filter from date" "Edit"
    $p0 = Day-Point $fromEdit $now.Year $now.Month $now.Day
    Click-At $p0[0] $p0[1]; Start-Sleep -Milliseconds 400
    $stillEmpty = -not (Describe (Find-El $h "Filter from date" "Edit")).value
    # Twelve months back, To's month: the days up to To are offered, the
    # ones after it are not; a click on the first sets From.
    for ($i = 0; $i -lt 12; $i++) { Click-El (Find-Anywhere $h "Previous month" "Button") }
    $lastMonth = (Get-Culture).DateTimeFormat.GetMonthName($now.Month)
    $y = $now.Year - 1
    $first = Find-Anywhere $h "1 $lastMonth $y" "Button"
    $after = Find-Anywhere $h "$([math]::Min(28, $now.Day + 1)) $lastMonth $y" "Button"
    $firstOn = $first -and $first.Current.IsEnabled
    $afterOff = ($now.Day -ge 28) -or ($after -and -not $after.Current.IsEnabled)
    Shot-Client $h "history-calendar" | ForEach-Object { $_.Dispose() }
    $p1 = Day-Point $fromEdit $y $now.Month 1
    Click-At $p1[0] $p1[1]; Start-Sleep -Milliseconds 400
    $from = (Describe (Find-El $h "Filter from date" "Edit")).value
    # To's calendar (on To's month) now offers nothing before From: the
    # month before shows none.
    Click-El (Find-El $h "Filter to date" "Edit"); Press "F4"; Start-Sleep -Milliseconds 600
    $prevMonth = (Get-Culture).DateTimeFormat.GetMonthName((($now.Month + 10) % 12) + 1)
    Click-El (Find-Anywhere $h "Previous month" "Button")
    $yb = if ($now.Month -eq 1) { $y - 1 } else { $y }
    $beforeFrom = Find-Anywhere $h "15 $prevMonth $yb" "Button"
    $beforeOff = $beforeFrom -and -not $beforeFrom.Current.IsEnabled
    Shot-Client $h "history-calendar-to" | ForEach-Object { $_.Dispose() }
    # A click on that day picks nothing; a click outside closes the calendar.
    $toEdit = Find-El $h "Filter to date" "Edit"
    $p2 = Day-Point $toEdit $yb ((($now.Month + 10) % 12) + 1) 15
    Click-At $p2[0] $p2[1]; Start-Sleep -Milliseconds 400
    $toKept = (Describe $toEdit).value -eq $to
    Click-At ($client.x + 500) ($client.y + 55); Start-Sleep -Milliseconds 300
    $how = "a click"; $firstRect = "($($p1 -join ','))"
    Check "H" "date-limits" "From's calendar offers no day after To (and To's none before From)" (Verdict ($todayOff -and $stillEmpty -and $firstOn -and $afterOff -and $from -match '^\d\d/01/\d{4}$' -and $beforeOff -and $toKept)) "To set to '$to'; in From's calendar today ($($now.Day) $month $($now.Year)) is off: $todayOff, and a click on it left From empty: $stillEmpty; twelve months back the 1st is offered: $firstOn and the day after To is not: $afterOff; $how on the 1st (at $firstRect) set From to '$from'; in To's calendar a day before From (15 $prevMonth $yb) is off: $beforeOff, and a click on it left To at '$to': $toKept"
  }

  Try-Check "H" "sort" "Sort by keyboard: Oldest puts the oldest first" {
    Fresh-History $h
    Click-El (Find-El $h "Filter to date" "Edit"); Press "Tab"
    $f = Focused; Press "Down"
    [void](Heard-Like "search * sort=OldestFirst offset=0"); Start-Sleep -Milliseconds 600
    $firstOld = (Rows $h)[0].Current.Name
    Press "Up"; [void](Heard-Like "search * sort=NewestFirst offset=0"); Start-Sleep -Milliseconds 600
    $firstNew = (Rows $h)[0].Current.Name
    $ok = $f.name -eq "Sort transcripts" -and $firstOld -like "*Practice the opening bars*" -and $firstNew -like "*tomato seedlings*"
    Check "H" "sort" "Sort by keyboard: Oldest puts the oldest first" (Verdict $ok) "Tab from To reached $(Short $f); Down: the first row '$firstOld'; Up: '$firstNew'"
  }

  Try-Check "H" "open" "See more opens an entry, See less closes it, by mouse and by keyboard" {
    # The entry with line breaks, alone in the list: open, its three lines
    # show where the clamp ran them into one.
    Fresh-History $h
    Click-El (Search-Field $h); Type-Keys "Recipe"; [void](Wait-Records $h "1-1 of 1 local records"); Mouse-Away
    # A lone row fills the list (today's grid stretches it), so what moves
    # is its content, centered in it: the details line with See more goes
    # down by half of what the text grew.
    $more = Btn $h "See more"
    $before = (Rect-Of $more).y
    Click-El $more; Start-Sleep -Milliseconds 500
    $less = Btn $h "See less"
    $after = if ($less) { (Rect-Of $less).y } else { 0 }
    Shot-Client $h "history-open" | ForEach-Object { $_.Dispose() }
    Press "Space"; Start-Sleep -Milliseconds 500
    $closed = [bool](Btn $h "See more") -and -not (Btn $h "See less")
    $back = if ($closed) { (Rect-Of (Btn $h "See more")).y } else { 0 }
    Clear-Search $h
    Check "H" "open" "See more opens an entry, See less closes it, by mouse and by keyboard" (Verdict ([bool]$less -and $after -gt ($before + 5) -and $closed -and [math]::Abs($back - $before) -le 1)) "the entry with line breaks, searched for: a click on See more gave See less and its details line moved from y $before to $after (the text opened from one clamped line to its three); Space on it (it kept the focus) closed it again: $closed (back at y $back)"
  }

  Try-Check "H" "combine" "Select two by mouse, Combine, the preview keeps the keyboard, Copy, a click outside closes it" {
    Fresh-History $h
    $boxes = @(Find-All $h "CheckBox" | Where-Object { $_.Current.Name -eq "Select transcript for combine" } | Sort-Object { (Rect-Of $_).y })
    Click-El $boxes[0]; Click-El $boxes[1]
    $combine = Btn $h "Combine (2)"
    Click-El $combine; Start-Sleep -Milliseconds 700
    $panel = Find-El $h "Combined transcript preview" "Group"
    $heard = Heard "combine fx00001,fx00002"
    $seen = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt 6; $i++) { Press "Tab"; [void]$seen.Add((Short (Focused))) }
    $inside = @($seen | Where-Object { $_ -notin @("Edit 'Combined transcript'", "Button 'Save as new entry'", "Button 'Copy'", "Button 'Cancel'") }).Count -eq 0
    Shot-Client $h "history-combine" | ForEach-Object { $_.Dispose() }
    Click-El (Btn $h "Copy"); $copied = [bool](Wait-Until "Copied" { Btn $h "Copied" } 5)
    $heardCopy = Heard-Like "copy-text *"
    Click-At ($client.x + 100) ($client.y + $client.h - 40); Start-Sleep -Milliseconds 500
    $gone = -not (Find-El $h "Combined transcript preview" "Group")
    Check "H" "combine" "Select two by mouse, Combine, the preview keeps the keyboard, Copy, a click outside closes it" (Verdict ([bool]$combine -and [bool]$panel -and $heard -and $inside -and $copied -and $heardCopy -and $gone)) "Combine (2) after two clicks: $([bool]$combine); the preview: $([bool]$panel) (engine heard combine: $heard); six Tabs went $($seen -join ', '); Copy said Copied: $copied (heard: $heardCopy); a click on the scrim closed it: $gone"
  }

  Try-Check "H" "save-combined" "Save as new entry saves the combined text and lists it first" {
    Fresh-History $h
    $boxes = @(Find-All $h "CheckBox" | Where-Object { $_.Current.Name -eq "Select transcript for combine" } | Sort-Object { (Rect-Of $_).y })
    Click-El $boxes[0]; Click-El $boxes[1]; Click-El (Btn $h "Combine (2)"); Start-Sleep -Milliseconds 700
    Click-El (Btn $h "Save as new entry")
    $saved = Heard-Like "save-combined *"; $listed = Wait-Records $h "1-13 of 13 local records"
    $gone = -not (Find-El $h "Combined transcript preview" "Group")
    Check "H" "save-combined" "Save as new entry saves the combined text and lists it first" (Verdict ($saved -and $listed -and $gone)) "saved: $saved; 13 entries now: $listed; the preview closed: $gone"
  }

  Try-Check "H" "row-buttons" "Show file, Copy audio, Copy and Open by mouse, Insert by keyboard, reach the engine" {
    Fresh-History $h
    Click-El (Btns $h "Show file")[0]; $file = Heard "show-file fx00001"
    Click-El (Btns $h "Copy audio")[0]; $audio = Heard "copy-audio fx00001"
    Click-El (Btns $h "Copy to clipboard")[0]; $copy = Heard "copy fx00001"
    Click-El (Btns $h "Open in external editor")[0]; $open = Heard "open fx00001"
    # From the first row's check box: Make this a note, its text, Show file,
    # Play, Copy audio, Copy, Open, Insert.
    $box = @(Find-All $h "CheckBox" | Sort-Object { (Rect-Of $_).y })[0]
    Click-El $box; Press "Tab" @() 8; $f = Focused; Press "Enter"; $paste = Heard "paste fx00001"
    Click-El $box
    Check "H" "row-buttons" "Show file, Copy audio, Copy and Open by mouse, Insert by keyboard, reach the engine" (Verdict ($file -and $audio -and $copy -and $open -and $paste -and $f.name -eq "Insert into focused app")) "Show file: $file; Copy audio: $audio; Copy to clipboard: $copy; Open in external editor: $open; eight Tabs from the check box reached $(Short $f) and Enter inserted: $paste"
  }

  Try-Check "H" "kind" "A dictation is made a note by mouse and a note a dictation by keyboard, and the Notes tab follows" {
    Fresh-History $h
    Click-El (Btns $h "Make this a note")[0]
    $noted = Heard "set-kind fx00001 note"
    $note = [bool](Wait-Until "the first entry to be a note" { @(Btns $h "Make this a dictation").Count -ge 2 } 5)
    $still = (Records $h) -eq "1-12 of 12 local records"
    Shot-Client $h "history-kind" | ForEach-Object { $_.Dispose() }
    Click-El (Find-El $h "Notes" "TabItem"); $four = Wait-Records $h "1-4 of 4 local records"
    # From the first row's check box, the button is the next stop.
    $box = @(Find-All $h "CheckBox" | Sort-Object { (Rect-Of $_).y })[0]
    Click-El $box; Press "Tab"; $f = Focused; Press "Enter"
    $back = Heard "set-kind fx00001 dictation"; $three = Wait-Records $h "1-3 of 3 local records"
    Click-El (Find-El $h "Dictations" "TabItem"); [void](Wait-Records $h "1-12 of 12 local records")
    Check "H" "kind" "A dictation is made a note by mouse and a note a dictation by keyboard, and the Notes tab follows" (Verdict ($noted -and $note -and $still -and $four -and $f.name -eq "Make this a dictation" -and $back -and $three)) "a click on the first Make this a note reached the engine: $noted, the row is a note: $note and stayed in its place: $still; Notes lists 4: $four; Tab from its check box reached $(Short $f) and Enter made it a dictation: $back, which left Notes: $three"
  }

  Try-Check "H" "playback" "Play plays the clip and goes back when it ends; Space plays and stops" {
    Fresh-History $h
    Click-El (Btns $h "Play recording")[0]
    $stopShown = [bool](Wait-Until "Stop playback" { Btn $h "Stop playback" } 5)
    $heard = (Heard "clip fx00001") -and (Heard "play 1.5")
    $ended = [bool](Wait-Until "the clip to end" { -not (Btn $h "Stop playback") } 8)
    # The button kept the focus: Space plays again, and stops.
    Press "Space"; $again = [bool](Wait-Until "Stop playback" { Btn $h "Stop playback" } 5)
    Press "Space"; Start-Sleep -Milliseconds 500; $stopped = -not (Btn $h "Stop playback")
    $stopHeard = @(Calls | Where-Object { $_ -eq "stop" }).Count -ge 1
    Check "H" "playback" "Play plays the clip and goes back when it ends; Space plays and stops" (Verdict ($stopShown -and $heard -and $ended -and $again -and $stopped -and $stopHeard)) "a click showed Stop playback: $stopShown (engine and player heard the clip: $heard); back to Play when the 1.5 s clip ended: $ended; Space played again: $again and stopped it: $stopped ($stopHeard)"
  }

  Try-Check "H" "delete" "Delete asks what goes: Escape keeps the entry, the keyboard deletes text and audio" {
    Fresh-History $h
    Click-El (Btns $h "Delete transcript")[0]; Start-Sleep -Milliseconds 500
    $dialog = Find-El $h "Delete this dictation?" "Group"; $f = Focused
    Shot-Client $h "history-delete" | ForEach-Object { $_.Dispose() }
    Press "Escape"; Start-Sleep -Milliseconds 400
    $kept = -not (Find-El $h "Delete this dictation?" "Group") -and -not (@(Calls | Where-Object { $_ -like "delete*" }).Count)
    Click-El (Btns $h "Delete transcript")[0]; Start-Sleep -Milliseconds 500
    Press "Tab" @("Shift"); $first = Focused; Press "Down"; Start-Sleep -Milliseconds 300; $second = Focused
    Press "Tab" @() 2; $red = Focused; Press "Enter"
    $deleted = Heard "delete fx00001"; $fewer = Wait-Records $h "1-11 of 11 local records"
    $closed = -not (Find-El $h "Delete this dictation?" "Group")
    $keys = $f.name -eq "Cancel" -and $first.name -eq "Audio only" -and $second.name -eq "Text and audio" -and $red.name -eq "Delete dictation"
    Check "H" "delete" "Delete asks what goes: Escape keeps the entry, the keyboard deletes text and audio" (Verdict ([bool]$dialog -and $keys -and $kept -and $deleted -and $fewer -and $closed)) "the question opened with the focus on $(Short $f); Escape closed it and deleted nothing: $kept; Shift+Tab reached $(Short $first), Down $(Short $second), two Tabs $(Short $red), and Enter deleted fx00001: $deleted, 11 left: $fewer, and it closed: $closed"
  }

  # "Audio only" is chosen when the question opens, so none of these clicks it.
  Try-Check "H" "delete-audio-one" "An entry's delete button takes its audio only, by keyboard" {
    Fresh-History $h
    $files = @(Btns $h "Show file").Count; $deletes = @(Calls | Where-Object { $_ -like "delete fx*" }).Count
    Click-El (Btns $h "Delete transcript")[0]; Start-Sleep -Milliseconds 500
    Press "Tab"; $f = Focused; Press "Enter"
    $heard = Heard "delete-audio fx00001"
    $one = [bool](Wait-Until "the row's Show file to go" { @(Btns $h "Show file").Count -eq ($files - 1) } 5)
    $same = (Records $h) -eq "1-12 of 12 local records" -and @(Calls | Where-Object { $_ -like "delete fx*" }).Count -eq $deletes
    Check "H" "delete-audio-one" "An entry's delete button takes its audio only, by keyboard" (Verdict ($f.name -eq "Delete audio" -and $heard -and $one -and $same)) "Tab reached $(Short $f) and Enter reached the engine: $heard; one Show file button of $files went: $one; all 12 entries stayed: $same"
  }

  Try-Check "H" "delete-audio" "Delete (n) with Audio only takes several recordings and keeps the entries" {
    Fresh-History $h
    $files = @(Btns $h "Show file").Count
    Click-El (Btn $h "Select all")
    [void](Wait-Until "Delete (12)" { Btn $h "Delete (12)" } 5)
    Click-El (Btn $h "Delete (12)"); Start-Sleep -Milliseconds 500
    Shot-Client $h "history-delete-several" | ForEach-Object { $_.Dispose() }
    Click-El (Btn $h "Delete audio")
    $heard = Heard-Like "delete-audio *fx00001*fx00004*"
    $gone = [bool](Wait-Until "every Show file to go" { @(Btns $h "Show file").Count -eq 0 } 5)
    $same = (Records $h) -eq "1-12 of 12 local records"
    Check "H" "delete-audio" "Delete (n) with Audio only takes several recordings and keeps the entries" (Verdict ($files -ge 2 -and $heard -and $gone -and $same)) "all 12 selected, the engine heard several: $heard; the $files Show file buttons went: $gone; all 12 entries stayed: $same"
  }

  Try-Check "H" "clear-all-audio" "Clear all with Audio only keeps every entry" {
    Fresh-History $h
    $files = @(Btns $h "Show file").Count; $clears = @(Calls | Where-Object { $_ -eq "clear-history" }).Count
    Click-El (Btn $h "Clear all"); Start-Sleep -Milliseconds 500
    $dialog = [bool](Find-El $h "Clear all dictations?" "Group")
    Shot-Client $h "history-clear-audio" | ForEach-Object { $_.Dispose() }
    Click-El (Btn $h "Delete all audio")
    $heard = Heard "clear-history-audio"
    # Only the rows in view are in the tree. The recordings there are
    # dictations'; the one of a note (fx00010) is further down, so searched for.
    $gone = [bool](Wait-Until "the dictations' Show file to go" { @(Btns $h "Show file").Count -eq 0 } 5)
    $same = (Records $h) -eq "1-12 of 12 local records" -and @(Calls | Where-Object { $_ -eq "clear-history" }).Count -eq $clears
    Click-El (Search-Field $h); Type-Keys "garden shed"
    $found = Wait-Records $h "1-1 of 1 local records"; $note = $found -and @(Btns $h "Show file").Count -eq 1
    Clear-Search $h
    Check "H" "clear-all-audio" "Clear all with Audio only keeps every entry" (Verdict ($dialog -and $files -ge 2 -and $heard -and $gone -and $same -and $note)) "the dialog: $dialog; the engine heard it: $heard; the $files Show file buttons in view went: $gone; all 12 entries stayed: $same; the note further down kept its recording: $note"
  }

  Try-Check "H" "space" "The space button opens its menu by mouse and keyboard, and the menu does what it says" {
    Fresh-History $h
    $name = "1.8 GB audio, kept 30 days"; $menu = "The space your history takes"
    Click-El (Btn $h $name); Start-Sleep -Milliseconds 400
    $opened = [bool](Find-El $h $menu "Group"); $f = Focused
    $audio = Has-Text $h "Audio: 1.8 GB. Deleted after 30 days"; $text = Has-Text $h "Text: 3 MB. Kept forever"
    Shot-Client $h "history-space" | ForEach-Object { $_.Dispose() }
    Press "Escape"; Start-Sleep -Milliseconds 400
    $closed = -not (Find-El $h $menu "Group"); $back = Focused
    Press "Space"; Start-Sleep -Milliseconds 400; Press "Enter"
    $folder = Heard "open-audio-folder"
    Click-El (Btn $h $name); Start-Sleep -Milliseconds 400
    Click-El (Btn $h "Change"); Start-Sleep -Milliseconds 500
    $page = Page-Title $h
    Open-Page $h "History"
    Check "H" "space" "The space button opens its menu by mouse and keyboard, and the menu does what it says" (Verdict ($opened -and $f.name -eq "Open folder" -and $audio -and $text -and $closed -and $back.name -eq $name -and $folder -and $page -eq "Your data")) "a click opened it: $opened, on $(Short $f); it says audio: $audio, text: $text; Escape closed it: $closed, back on $(Short $back); Space and Enter opened the folder: $folder; Change opened '$page'"
  }

  Try-Check "H" "clear-all" "Clear all asks first, then clears the dictations and keeps the notes" {
    Fresh-History $h
    Click-El (Btn $h "Clear all"); Start-Sleep -Milliseconds 500
    $dialog = Find-El $h "Clear all dictations?" "Group"
    Click-El (Find-El $h "Text and audio" "RadioButton"); Start-Sleep -Milliseconds 300
    Click-El (Btn $h "Delete all dictations")
    $heard = Heard "clear-history"; $left = Wait-Records $h "1-3 of 3 local records"
    Check "H" "clear-all" "Clear all asks first, then clears the dictations and keeps the notes" (Verdict ([bool]$dialog -and $heard -and $left)) "the dialog: $([bool]$dialog); a click on Text and audio and one on the red button cleared: $heard; the three notes are listed: $left"
  }

  Try-Check "H" "error" "An engine error shows on the line, and Refresh clears it" {
    Fresh-History $h
    Request "history-fail The database is busy."
    Click-El (Btns $h "Copy to clipboard")[0]; Start-Sleep -Milliseconds 600
    $said = Has-Text $h "The database is busy."
    Click-El (Btn $h "Refresh"); Start-Sleep -Milliseconds 600
    $gone = -not (Has-Text $h "The database is busy.")
    Check "H" "error" "An engine error shows on the line, and Refresh clears it" (Verdict ($said -and $gone)) "the error line said it: $said; Refresh loaded again and cleared it: $gone"
  }

  Try-Check "H" "notes" "The Notes tab: notes only, the hint, Analyze; the arrow keys switch tabs" {
    Fresh-History $h
    Click-El (Find-El $h "Notes" "TabItem")
    $notes = Wait-Records $h "1-3 of 3 local records"
    $hint = Has-Text $h "Dictate notes: tap ~, then Q"; $noClear = -not (Btn $h "Clear all")
    Click-El (Btns $h "Analyze with local LLM")[0]; $analyzed = Heard-Like "analyze fx*"
    Click-El (Find-El $h "Notes" "TabItem"); Press "Left"
    $back = Wait-Records $h "1-12 of 12 local records"
    Check "H" "notes" "The Notes tab: notes only, the hint, Analyze; the arrow keys switch tabs" (Verdict ($notes -and $hint -and $noClear -and $analyzed -and $back)) "Notes listed 3: $notes, with the hint: $hint and no Clear all: $noClear; Analyze reached the engine: $analyzed; Left went back to Dictations: $back"
  }

  Try-Check "H" "settings" "Settings opens Your data; History opens fresh again" {
    Fresh-History $h
    Click-El (Search-Field $h); Type-Keys "rye"; [void](Wait-Records $h "1-1 of 1 local records")
    Click-El (Btn $h "Settings"); Start-Sleep -Milliseconds 500
    $page = Page-Title $h
    Open-Page $h "History"
    $fresh = Wait-Records $h "1-12 of 12 local records"; $value = (Describe (Search-Field $h)).value
    Check "H" "settings" "Settings opens Your data; History opens fresh again" (Verdict ($page -eq "Your data" -and $fresh -and -not $value)) "Settings opened '$page'; History again showed all 12: $fresh, its search '$value'"
  }

  # ---- fixing a word ----
  # The `words` scene: the first entry begins "Send the Fernwick plans", the
  # second "The brass lantern goes to fern wick". Texts are clicked near
  # their left edge, which is their first word in any font.
  Try-Check "F" "fix-mouse" "A click on a word opens the box; what is typed is fixed there, then asked about" {
    Fresh-History $h "words"
    $text = @(Text-Stops $h)[0]; $r = Rect-Of $text
    Click-At ($r.x + 8) ($r.y + 8)
    $field = Fix-Field $h; $said = (Describe $field).value; $f = Focused
    Shot-Client $h "history-fix" | ForEach-Object { $_.Dispose() }
    Dump-Tree $h "history-fix"
    Type-Keys "Bring"; Click-El (Btn $h "Fix")
    $question = "Fixed. Write Bring every time? It would have changed 1 of your last 12 dictations."
    $asked = [bool](Wait-Until "the question" { Find-El $h $question "Text" } 5)
    Shot-Client $h "history-fix-question" | ForEach-Object { $_.Dispose() }
    $fixed = (Heard "fix fx00001 0+4") -and (Rows $h)[0].Current.Name -like "*Bring the Fernwick plans*"
    Click-El (Btn $h "Every time")
    $rule = (Heard "every-time fx00001") -and [bool](Wait-Until "the rule's line" { Find-El $h "Send is now written as Bring." "Text" } 5)
    # The title bar has a Close too, above the box's.
    Click-El (@(Btns $h "Close")[-1]); $gone = Fix-Gone $h
    Check "F" "fix-mouse" "A click on a word opens the box; what is typed is fixed there, then asked about" (Verdict ($said -eq "Send" -and $f.type -eq "Edit" -and $asked -and $fixed -and $rule -and $gone)) "a click on the first word opened the box on '$said' with the focus on $(Short $f); Bring typed over it and a click on Fix changed the entry: $fixed, and asked: $asked; Every time made the rule and said so: $rule; Close closed the box: $gone"
  }

  Try-Check "F" "fix-drag" "A drag chooses several words, and a click beside the box changes nothing" {
    Fresh-History $h "words"
    $r = Rect-Of @(Text-Stops $h)[0]
    Drag-From ($r.x + 8) ($r.y + 8) 90 0
    $said = (Describe (Fix-Field $h)).value
    Start-Sleep -Milliseconds 500
    Click-At ($client.x + $client.w - 40) ($client.y + $client.h - 20); $gone = Fix-Gone $h
    $none = (Rows $h)[0].Current.Name -like "*Send the Fernwick plans*"
    Check "F" "fix-drag" "A drag chooses several words, and a click beside the box changes nothing" (Verdict ($said -like "Send the*" -and $gone -and $none)) "a 90 px drag from the first word opened the box on '$said'; a click beside it closed it: $gone and changed nothing: $none"
  }

  Try-Check "F" "fix-keyboard" "The keyboard alone chooses a word, fixes it and answers" {
    Fresh-History $h "words"
    $box = @(Find-All $h "CheckBox" | Sort-Object { (Rect-Of $_).y })[1]
    Click-El $box; Press "Tab" @() 2; $first = Focused
    Press "Right" @() 5; Press "Right" @("Shift"); $chosen = Focused
    Press "Enter"; $said = (Describe (Fix-Field $h)).value; $f = Focused
    $seen = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt 3; $i++) { Press "Tab"; [void]$seen.Add((Short (Focused))) }
    $round = ($seen -join "|") -eq "Button 'Fix'|Button 'Cancel'|Edit 'What should this say?'"
    # The field's text is chosen as the box opens; after the round, by hand.
    Press "A" @("Ctrl"); Type-Keys "Fernhill"; Press "Enter"
    [void](Wait-Until "the question" { Btn $h "Every time" } 5); $onSafe = Focused
    Press "Escape"; $gone = Fix-Gone $h; $back = Focused
    $fixed = (Rows $h)[1].Current.Name -like "*goes to Fernhill on Monday*"
    $noRule = @(Calls | Where-Object { $_ -like "every-time *" }).Count
    Check "F" "fix-keyboard" "The keyboard alone chooses a word, fixes it and answers" (Verdict ($first.name -eq "Fix a word: The" -and $chosen.name -eq "Fix these words: fern wick" -and $said -eq "fern wick" -and $f.type -eq "Edit" -and $round -and $onSafe.name -eq "Just this once" -and $gone -and $fixed -and $back.name -eq "Fix a word: Fernhill")) "two Tabs from the check box reached $(Short $first); Right five times and Shift+Right: $(Short $chosen); Enter opened the box on '$said' with the focus on $(Short $f); three Tabs went $($seen -join ', '); Fernhill and Enter fixed it: $fixed, and the question had the focus on $(Short $onSafe); Escape closed it: $gone (every-time calls so far: $noRule), and the focus went back to $(Short $back)"
  }

  Try-Check "F" "fix-rule" "A rule's word says which rule wrote it, and can be put back; the second time turns the rule off" {
    Fresh-History $h "words"
    $box = @(Find-All $h "CheckBox" | Sort-Object { (Rect-Of $_).y })[0]
    Click-El $box; Press "Tab" @() 2; Press "Right" @() 2; Press "Enter"
    [void](Fix-Field $h)
    $two = (Has-Text $h "Written by your rule: fern wick -> Fernwick") -and (Has-Text $h "Written by your rule: burn wick -> Fernwick")
    Shot-Client $h "history-fix-rules" | ForEach-Object { $_.Dispose() }
    Click-El (Btn $h "Put back burn wick"); $first = (Heard "put-back fx00001 rule2") -and (Fix-Gone $h) -and (Rows $h)[0].Current.Name -like "*Send the burn wick plans*"
    $box = @(Find-All $h "CheckBox" | Sort-Object { (Rect-Of $_).y })[1]
    Click-El $box; Press "Tab" @() 2; Press "Right" @() 2; Press "Enter"
    [void](Fix-Field $h); Click-El (Btn $h "Put back lan turn")
    $off = [bool](Wait-Until "the rule turned off" { Find-El $h "You put this back twice, so the rule is off." "Text" } 5)
    Click-El (Btn $h "Turn it back on")
    $on = (Heard "turn-on rule3") -and [bool](Wait-Until "the rule turned on" { Find-El $h "lan turn is now written as lantern." "Text" } 5)
    Press "Escape"; $gone = Fix-Gone $h
    Check "F" "fix-rule" "A rule's word says which rule wrote it, and can be put back; the second time turns the rule off" (Verdict ($two -and $first -and $off -and $on -and $gone)) "Fernwick named both rules that write it: $two; Put back burn wick put it back in this entry: $first; lantern, put back once before, turned its rule off and said so: $off; Turn it back on did: $on; Escape closed the box: $gone"
  }

  Try-Check "F" "fix-races" "A dictation that arrives leaves the box and the list alone, and a changed entry is not touched" {
    Fresh-History $h "words"
    $r = Rect-Of @(Text-Stops $h)[1]
    Click-At ($r.x + 8) ($r.y + 8); $field = Fix-Field $h; $at = Rect-Of $field
    Type-Keys "A"
    Request "history-dictated"; Start-Sleep -Milliseconds 800
    $now = Fix-Field $h; $still = (Records $h) -eq "1-12 of 12 local records" -and (Describe $now).value -eq "A" -and ((Rect-Of $now) | ConvertTo-Json) -eq ($at | ConvertTo-Json)
    Press "Enter"; [void](Wait-Until "the question" { Btn $h "Every time" } 5)
    $right = Heard "fix fx00002 0+3"
    Press "Escape"; $came = Wait-Records $h "1-13 of 13 local records"
    $order = @(Rows $h | Select-Object -First 3 | ForEach-Object { $_.Current.Name })
    $listed = $order[0] -like "*Buy more birdseed*" -and $order[2] -like "*A brass lantern goes*"
    # An entry that changes elsewhere while its box is open.
    # Its first word is "A" by now, under 8 px wide.
    $r = Rect-Of @(Text-Stops $h)[2]
    Click-At ($r.x + 4) ($r.y + 8); [void](Fix-Field $h)
    Request "history-change fx00002 Somebody wrote this instead."
    Type-Keys "The"; Press "Enter"
    $said = [bool](Wait-Until "the change to be said" { Find-El $h "This entry has changed. Choose the word again." "Text" } 5)
    Press "Escape"; Start-Sleep -Milliseconds 600
    $kept = (Rows $h)[2].Current.Name -like "*Somebody wrote this instead.*"
    Check "F" "fix-races" "A dictation that arrives leaves the box and the list alone, and a changed entry is not touched" (Verdict ($still -and $right -and $came -and $listed -and $said -and $kept)) "a dictation saved while the box was open moved nothing: $still; the fix went to the chosen word: $right; with the box closed the new entry was listed: $came, above the fixed one: $listed; an entry changed meanwhile said so: $said and was left as it is: $kept"
  }

  # ---- 5,000 entries ----
  Try-Check "P" "long" "5,000 entries open, page, scroll and search without the window stalling" {
    Open-Page $h "Home"; Request "history long"
    $slow = New-Object System.Collections.ArrayList
    $openMs = Timed { Open-Page $h "History"; [void](Wait-Records $h "1-25 of 5000 local records") }
    $pages = @()
    for ($i = 1; $i -le 5; $i++) {
      $want = "$($i * 25 + 1)-$(($i + 1) * 25) of 5000 local records"
      $pages += Timed { Click-El (Btn $h "Next"); [void](Wait-Records $h $want) }
      $a = [W]::Answers($h, 2000); [void]$slow.Add($a)
    }
    $onPage6 = (Records $h) -eq "126-150 of 5000 local records"
    # Scroll the list to its end with the wheel, the window answering after
    # every notch.
    $list = Find-El $h "Transcript archive" "List"; $lc = Center $list
    $firstBefore = (Rows $h)[0].Current.Name
    [K]::MouseTo($lc[0], $lc[1]); Start-Sleep -Milliseconds 200
    $wheel = Timed { for ($i = 0; $i -lt 30; $i++) { [K]::Wheel(-120); [void]$slow.Add([W]::Answers($h, 2000)); Start-Sleep -Milliseconds 30 } }
    Start-Sleep -Milliseconds 500
    $rowsNow = Rows $h; $firstAfter = $rowsNow[0].Current.Name; $lastAfter = $rowsNow[-1].Current.Name
    $scrolled = $firstAfter -ne $firstBefore
    # Type a search over all 5,000, the window answering after every key.
    Click-El (Search-Field $h)
    $keys = Timed { foreach ($ch in "kite workshop".ToCharArray()) { Type-Keys ([string]$ch); [void]$slow.Add([W]::Answers($h, 2000)) } }
    $searchMs = Timed { Wait-Until "the search's answer" { $r = Records $h; if ($r -like "1-25 of * local records" -and $r -ne "1-25 of 5000 local records") { $r } } 20 }
    $found = Records $h; if ($found -eq "1-25 of 5000 local records") { $found = "" }
    $logs = Join-Path $script:dataDir "logs"
    $engineMs = @(Get-ChildItem $logs -Filter *.log | Get-Content | Select-String "History: \d+ found, the page from \d+ shown, searched in (\d+) ms" | ForEach-Object { [int]$_.Matches[0].Groups[1].Value })
    $worst = ($slow | Measure-Object -Maximum).Maximum; $hung = @($slow | Where-Object { $_ -lt 0 }).Count
    $report.timings.long = [ordered]@{
      openMs = $openMs; nextPageMs = $pages; wheelThirtyNotchesMs = $wheel; typingThirteenKeysMs = $keys; searchAnswerAfterLastKeyMs = $searchMs
      windowAnswerMs = [ordered]@{ worst = $worst; samples = $slow.Count; unanswered = $hung }
      engineSearchMs = [ordered]@{ count = $engineMs.Count; worst = ($engineMs | Measure-Object -Maximum).Maximum; median = if ($engineMs.Count) { ($engineMs | Sort-Object)[[int][math]::Floor(($engineMs.Count - 1) / 2)] } else { $null } }
    }
    $ok = $onPage6 -and $scrolled -and $hung -eq 0 -and $worst -lt 500 -and $openMs -lt 5000 -and ($pages | Measure-Object -Maximum).Maximum -lt 3000 -and $found
    Check "P" "long" "5,000 entries open, page, scroll and search without the window stalling" (Verdict $ok) "opened on 1-25 of 5000 in $openMs ms; Next five times: $($pages -join ', ') ms (now '$(Records $h)'); 30 wheel notches in $wheel ms moved the list from '$firstBefore' to '$firstAfter' (last in view '$lastAfter'); 'kite workshop' typed in $keys ms and answered '$found' $searchMs ms after the last key; the window answered every one of $($slow.Count) messages, the slowest in $worst ms ($hung unanswered); the engine's searches took at most $($report.timings.long.engineSearchMs.worst) ms"
  }
  Stop-Shell

  # ---- memory ----
  Try-Check "M" "memory" "Memory: never opened, History with 50 and 5,000 entries, after leaving it, after closing" {
    Start-Shell "memory" "" @("--minimized")
    Start-Sleep -Seconds 12
    $m0 = Sample "window never opened (12 s after a sign-in start)"
    Second-Launch
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    $m1 = Sample "window open on Home"
    # The fixture engine keeps its invented transcripts in this process (a
    # real history stays in the database file): each is sampled loaded,
    # with History closed, so the page's own cost is the step after it.
    Request "history fifty"; Start-Sleep -Seconds 2
    $m2 = Sample "Home, the 50-entry fixture loaded"
    Open-Page $hm "History"; [void](Wait-Records $hm "1-25 of 50 local records"); Mouse-Away; Start-Sleep -Seconds 2
    $m3 = Sample "History open, 50 entries"
    Open-Page $hm "Home"; Request "history long"; Mouse-Away; Start-Sleep -Seconds 2
    $m4 = Sample "Home, the 5,000-entry fixture loaded (History left)"
    Open-Page $hm "History"; [void](Wait-Records $hm "1-25 of 5000 local records"); Mouse-Away; Start-Sleep -Seconds 2
    $m5 = Sample "History open, 5,000 entries"
    Open-Page $hm "Home"; Mouse-Away; Start-Sleep -Seconds 3
    $m6 = Sample "after leaving History again (Home open)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m7 = Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4, $m5, $m6, $m7)) { [void]$report.memory.Add($m) }
    $ok = $m0.privateWorkingSetMb -ne $null -and $m0.privateWorkingSetMb -le 2.6 -and -not $m7.windowExists -and $m5.windowExists
    Check "M" "memory" "Memory: never opened, History with 50 and 5,000 entries, after leaving it, after closing" (Verdict $ok) (($report.memory | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB (commit $($_.privateBytesMb) MB)" }) -join "; ")
    Stop-Shell
  }
}

# ---- the run ---------------------------------------------------------------------
try {
  $os = Get-CimInstance Win32_OperatingSystem
  $report.machine.os = "$($os.Caption) $($os.Version)"
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null; Start-Sleep -Seconds 2 } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
  $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $report.machine.screen = "$($screen.Width)x$($screen.Height)"
  $report.machine.timeZone = (Get-TimeZone).Id
  Log "machine: $($report.machine.os), screen $($report.machine.screen), time zone $($report.machine.timeZone)"
  Run-Proofs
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
