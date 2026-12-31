# The proofs of the native Stats page, on a hosted Windows runner: the
# release exe's real window on the fixture engine (`--frame-proof`: invented
# numbers, nothing counted or read for real, every command it hears written
# to stats-calls.txt). Driven with real keys and mouse (SendInput) and read
# back through UI Automation and the screen.
#
#   H  a year of numbers; the days chosen in the top bar by keyboard and by
#      mouse; a day of the map by pointer; a new user; the stats turned off,
#      with and without days from before, and on again; days from History;
#      a failed read and Refresh; and the settings search opening the page;
#   K  every control named, the Tab order there and back, and the map's days
#      by the arrow keys, as a screen reader hears them;
#   M  memory: the page open, reopened five times, left, and the window
#      closed.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\stats.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out stats-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "stats-out",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "stats.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-stats-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Timeline", "Stats", "Transcribe a file", "Dictation", "Words", "Microphone", "Listening", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
$LOG_NAME = "stats.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
# Named as a screen reader names them (tests/stats.rs checks the same).
$ST_MAP = "Words by day"
$ST_CARDS = @($ST_MAP, "Where you paste", "What you send", "When you talk", "Words Scribe fixes for you", "Your records")
$ST_RANGES = @("7 days", "30 days", "Year", "All")
$ST_OFF = "Usage stats are off. These are the days from before."
# The memory ceilings, in MB of private working set, as Local AI's.
$ST_MEMORY_OPEN_MB = 20
$ST_MEMORY_CLOSED_MB = 8
$ST_MEMORY_GROWTH_MB = 2

function Calls { $f = Join-Path $script:dataDir "stats-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Call-Count([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Says($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Has-Group($h, [string]$name) { [bool](Find-El $h $name "Group") }
function Map-El($h) { Find-El $h $ST_MAP "Slider" }
function Map-Day($h) { "$((Describe (Map-El $h)).value)" }
# "Words: 1,204", as the first number says it.
function Words-Said($h) { "$(Find-All $h "Text" | Where-Object { $_.Current.Name -match '^Words: [\d,]+$' } | Select-Object -First 1 | ForEach-Object { $_.Current.Name })" }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# The page opened fresh on `$scene`, so its state starts over.
function Fresh-Page($h, [string]$scene) {
  Open-Page $h "Home"
  Request "stats scene $scene"
  Open-Page $h "Stats"
  Mouse-Away
}
function Fresh-Numbers($h, [string]$scene) {
  Fresh-Page $h $scene
  [void](Wait-Shown $h { param($w) [bool](Map-El $w) } "the map" 15)
}
function In-Client($rect, $client) { $rect[0] -ge $client.x - 1 -and $rect[1] -ge $client.y - 1 -and ($rect[0] + $rect[2]) -le ($client.x + $client.w + 1) -and ($rect[1] + $rect[3]) -le ($client.y + $client.h + 1) }
function Picture($h, [string]$name) { Shot-Client $h $name | ForEach-Object { $_.Dispose() } }

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "stats"
  $h = Wait-Window; Start-Sleep -Seconds 3
  Request "size 1120 760"
  [void](Bring-Front $h)

  Try-Check "H" "year" "A year of numbers: five of them, the map and the five cards" {
    $before = @(Calls).Count
    Fresh-Numbers $h "year"
    Dump-Tree $h "year"
    Picture $h "year"
    $cards = @($ST_CARDS | Where-Object { Has-Group $h $_ })
    $tiles = @(foreach ($label in @("Words", "Dictations", "Time saved", "Speaking speed", "Longest streak")) { $t = @(Find-All $h "Text" | Where-Object { $_.Current.Name -like "$label`: *" }); if ($t.Count) { $t[0].Current.Name } })
    Check-All "year" "A year of numbers: five of them, the map and the five cards" ([ordered]@{
      "nothing was read before the page opened" = @(($before -eq 0), "$before")
      "every card" = @(($cards.Count -eq $ST_CARDS.Count), ($cards -join ", "))
      "five numbers, each with its name" = @(($tiles.Count -eq 5), ($tiles -join "; "))
      "one read" = @(((Call-Count "read") -eq 1), "$(Call-Count 'read')")
    })
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "ListItem", "List", "Slider", "Group") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    $ranges = @($ST_RANGES | Where-Object { Find-El $h $_ "TabItem" })
    $day = Map-Day $h
    Check-All "names" "Every control has a name a screen reader reads" ([ordered]@{
      "no control without a name" = @(($nameless.Count -eq 0), $(if ($nameless.Count) { $nameless -join "; " } else { "none nameless" }))
      "the four ranges" = @(($ranges.Count -eq 4), ($ranges -join ", "))
      "the map's value is today, with its numbers" = @([bool]($day -match "^Tue, Dec 29: [\d,]+ words, \d+ dictations?, "), $day)
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab goes from the range to Start to the map, then leaves the page; Shift+Tab goes back; each in view" {
    Fresh-Numbers $h "year"
    $client = Client $h
    [void](Tab-To $h "Year")
    $names = New-Object System.Collections.ArrayList; $outOfView = New-Object System.Collections.ArrayList
    $f = Focused; [void]$names.Add($f.name)
    for ($i = 0; $i -lt 3; $i++) {
      Press Tab; $f = Focused; [void]$names.Add($f.name)
      if (-not (In-Client $f.rect $client)) { [void]$outOfView.Add("$(Short $f) at $($f.rect -join ',')") }
    }
    $back = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt 3; $i++) { Press Tab @("Shift"); [void]$back.Add((Focused).name) }
    Set-Content (Join-Path $out "tab-stops.txt") (@($names) + @("back:") + @($back)) -Encoding utf8
    $mapAt = @($names).IndexOf($ST_MAP)
    Check-All "tab-order" "Tab goes from the range to Start to the map, then leaves the page; Shift+Tab goes back; each in view" ([ordered]@{
      "the range is one stop, the map another, the title bar's Minimize after it" = @([bool]($mapAt -eq 2 -and $names[3] -eq "Minimize"), (@($names) -join " > "))
      "Shift+Tab goes back through the same stops" = @([bool]($back[0] -eq $ST_MAP -and $back[1] -eq $names[1] -and $back[2] -eq "Year"), (@($back) -join " > "))
      "every stop in view when focused" = @(($outOfView.Count -eq 0), $(if ($outOfView.Count) { $outOfView -join "; " } else { "all in view" }))
    }) "" "K"
  }

  Try-Check "K" "map-keys" "The arrow keys walk the map's days and each is said, as the pointer would show it" {
    Fresh-Numbers $h "year"
    [void](Tab-To $h $ST_MAP)
    $seen = [ordered]@{}
    foreach ($step in @(@("Up", "Mon, Dec 28"), @("Left", "Mon, Dec 21"), @("Down", "Tue, Dec 22"), @("Right", "Tue, Dec 29"), @("Right", "Tue, Dec 29"), @("Home", "Sun, Dec 28, 2025"), @("End", "Tue, Dec 29"))) {
      Press $step[0]; $value = "$((Focused).value)"
      $seen["$($seen.Count + 1). $($step[0]): $($step[1])"] = @($value.StartsWith("$($step[1]): "), $value)
      if ($seen.Count -eq 2) { Picture $h "map-keys" }
    }
    Check-All "map-keys" "The arrow keys walk the map's days and each is said, as the pointer would show it" $seen "" "K"
  }

  Try-Check "H" "ranges" "The days are chosen in the top bar, by the arrow keys and by a click, without another read" {
    Fresh-Numbers $h "year"
    $reads = Call-Count "read"
    $year = Words-Said $h
    [void](Tab-To $h "Year")
    Press Left; Start-Sleep -Milliseconds 400; $month = Words-Said $h; $f = Focused
    Press Left; Start-Sleep -Milliseconds 400; $week = Words-Said $h
    Picture $h "week"
    Click-El (Find-El $h "All" "TabItem"); Mouse-Away; Start-Sleep -Milliseconds 400
    $all = Words-Said $h
    Check-All "ranges" "The days are chosen in the top bar, by the arrow keys and by a click, without another read" ([ordered]@{
      "Left chose 30 days" = @(($f.name -eq "30 days"), (Short $f))
      "each has its own words" = @([bool]($year -and $month -and $week -and $year -ne $month -and $month -ne $week), "$year; $month; $week")
      "All, clicked, is the year here" = @(($all -eq $year), $all)
      "nothing was read again" = @(((Call-Count "read") -eq $reads), "$reads, then $(Call-Count 'read')")
    })
  }

  Try-Check "H" "pointer" "The pointer on a day shows its numbers, and takes them away when it leaves" {
    Fresh-Numbers $h "year"
    $rest = Shot-Client $h "pointer-before"
    $r = Rect-Of (Map-El $h)
    $x = [int]($r.x + $r.w * 0.6); $y = [int]($r.y + $r.h * 0.5)
    [K]::MouseTo($x, $y); Start-Sleep -Milliseconds 700
    $on = Shot-Client $h "pointer"
    Mouse-Away; Start-Sleep -Milliseconds 700
    $after = Shot-Client $h "pointer-after"
    # The tooltip stands over the day: the pixels above the pointer.
    $client = Client $h
    $differ = { param($a, $b) $n = 0; for ($dx = -60; $dx -le 60; $dx += 2) { for ($dy = -44; $dy -le -8; $dy += 2) { $px = $x - $client.x + $dx; $py = $y - $client.y + $dy; if ($a.GetPixel($px, $py).ToArgb() -ne $b.GetPixel($px, $py).ToArgb()) { $n++ } } }; $n }
    $shown = & $differ $rest $on
    $left = & $differ $rest $after
    foreach ($s in @($rest, $on, $after)) { $s.Dispose() }
    Check-All "pointer" "The pointer on a day shows its numbers, and takes them away when it leaves" ([ordered]@{
      "something stands over the map there" = @(($shown -gt 300), "$shown of 1159 points differ")
      "and is gone after" = @(($left -eq 0), "$left points differ")
    })
  }

  Try-Check "H" "new" "A new user sees what will be here" {
    Fresh-Page $h "new"
    $said = Wait-Shown $h { param($w) [bool](Has-Group $w "Your numbers start with your first dictation") } "the card for a new user"
    Picture $h "new"
    Check-All "new" "A new user sees what will be here" ([ordered]@{
      "the card says when the numbers start" = $said
      "no map and nothing to turn on" = [bool](-not (Map-El $h) -and -not (Btn $h "Turn on"))
    })
  }

  Try-Check "H" "off" "Turned off, the page says so, keeps the days before and is turned on by keyboard" {
    $turned = Call-Count "turn-on"
    Fresh-Page $h "off"
    $line = Wait-Shown $h { param($w) [bool](Says $w $ST_OFF) } "the line that says they are off"
    $kept = [bool](Map-El $h)
    Picture $h "off"
    $f1 = Tab-To $h "Turn on"; Press Enter
    $on = Wait-Shown $h { param($w) [bool](-not (Says $w $ST_OFF)) } "the line to go"
    $once = (Call-Count "turn-on") -eq ($turned + 1)
    Fresh-Page $h "off-empty"
    $empty = Wait-Shown $h { param($w) [bool](Has-Group $w "Usage stats are off") } "the card that says they are off"
    Picture $h "off-empty"
    Click-El (Btn $h "Turn on"); Mouse-Away
    $new = Wait-Shown $h { param($w) [bool](Has-Group $w "Your numbers start with your first dictation") } "the card for a new user"
    $twice = (Call-Count "turn-on") -eq ($turned + 2)
    Check-All "off" "Turned off, the page says so, keeps the days before and is turned on by keyboard" ([ordered]@{
      "a line says they are off" = $line
      "the days from before are there" = $kept
      "Enter on Turn on turned them on, once" = @([bool]($on -and $once), ($f1 -join " > "))
      "with nothing kept a card says it" = $empty
      "a click on its Turn on, once, and it waits for the first dictation" = [bool]($new -and $twice)
    })
  }

  Try-Check "H" "before" "Days from History say from when the apps are known" {
    Fresh-Numbers $h "before"
    Picture $h "before"
    Check "H" "before" "Days from History say from when the apps are known" (Verdict (Says $h "from Dec 24")) "'from Dec 24' beside a card's title: $(Says $h 'from Dec 24')"
  }

  Try-Check "H" "error" "A failed read is said, the numbers stay, and Refresh reads again" {
    Fresh-Numbers $h "year"
    Request "stats fail The database is locked."
    $said = Wait-Shown $h { param($w) [bool](Btn $w "Refresh") } "the error line"
    $kept = [bool](Map-El $h)
    Picture $h "error"
    $f = Tab-To $h "Refresh"; Press Enter
    $gone = Wait-Shown $h { param($w) [bool](-not (Btn $w "Refresh")) } "the line to go"
    Check-All "error" "A failed read is said, the numbers stay, and Refresh reads again" ([ordered]@{
      "the line is there, with Refresh" = $said
      "the numbers stay" = $kept
      "Enter on Refresh (reached by Tab) took it away" = @($gone, ($f -join " > "))
    })
  }

  Try-Check "H" "search" "The settings search finds the page by what it shows" {
    $ways = [ordered]@{}
    foreach ($word in @("stats", "where you paste", "streak")) {
      Open-Page $h "Home"
      Press K @("Ctrl"); Type-Keys $word; Start-Sleep -Milliseconds 800
      $first = "$(Find-All $h "ListItem" | Select-Object -First 1 | ForEach-Object { $_.Current.Name })"
      Press Enter; Start-Sleep -Milliseconds 500
      $title = Page-Title $h
      $ways["'$word' and Enter open it"] = @(($title -eq "Stats"), "the first result: '$first'; the page: '$title'")
    }
    Check-All "search" "The settings search finds the page by what it shows" $ways
  }
  Stop-Shell

  Try-Check "M" "memory" "Memory: Stats open, after reopening it five times, on another page, the window closed" {
    Start-Shell "memory"
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    Request "stats scene years"
    Open-Page $hm "Stats"
    $m0 = Sample "Stats open (fixture engine), first"
    Open-Page $hm "About"; Open-Page $hm "Stats"
    Mouse-Away; Start-Sleep -Seconds 2
    $m1 = Sample "Stats open (fixture engine), after About once"
    for ($i = 0; $i -lt 5; $i++) { Open-Page $hm "About"; Open-Page $hm "Stats" }
    Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "Stats open after five reopenings"
    Open-Page $hm "About"; Mouse-Away; Start-Sleep -Seconds 2
    $m3 = Sample "About open (Stats left)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    $over = @($m0, $m1, $m2, $m3 | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $ST_MEMORY_OPEN_MB })
    $growth = if ($null -ne $m1.privateWorkingSetMb -and $null -ne $m2.privateWorkingSetMb) { [math]::Round($m2.privateWorkingSetMb - $m1.privateWorkingSetMb, 2) } else { $null }
    Check-All "memory" "Memory: Stats open, after reopening it five times, on another page, the window closed" ([ordered]@{
      "at most $ST_MEMORY_OPEN_MB MB private working set with the window open" = @(($over.Count -eq 0), (($m0, $m1, $m2, $m3 | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB" }) -join "; "))
      "five reopenings added at most $ST_MEMORY_GROWTH_MB MB" = @(($null -ne $growth -and $growth -le $ST_MEMORY_GROWTH_MB), "$growth MB")
      "at most $ST_MEMORY_CLOSED_MB MB with the window closed" = @(($null -ne $m4.privateWorkingSetMb -and $m4.privateWorkingSetMb -le $ST_MEMORY_CLOSED_MB), "$($m4.privateWorkingSetMb) MB")
      "the window was gone after Close" = (-not $m4.windowExists)
    }) (($report.memory | ForEach-Object { "$($_.point): commit $($_.privateBytesMb) MB" }) -join "; ") "M"
  }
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
