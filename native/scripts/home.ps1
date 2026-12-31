# The Stage 4 proofs of the native Home page (docs/NATIVE-PHASE3.md,
# docs/PARITY.md "Home, behavior by behavior"), on a hosted Windows runner:
# the release exe's real window driven with real keys and mouse (SendInput)
# and read back through UI Automation and the screen.
#
#   H  the page as today's on the fixture Home engine (`--frame-proof`:
#      invented answers kept in memory, every command it hears written to
#      home-calls.txt, never a transcript's words): its cards, cells, stats
#      and hotkey rows; a card and a cell opening their pages by mouse and
#      by keyboard; Insert, Copy and Clear by mouse and by keyboard, the
#      clipboard untouched; a fix link pressed by keyboard after a read
#      changed the page around it (the focus kept); a refused fix putting
#      the cell back with the error line, and Refresh by keyboard;
#   A  what a screen reader is told: the "Download a model" banner and the
#      error line are assertive live regions, a card's detail a polite one;
#   K  every control reached by Tab in today's order, each in view, and
#      every control named;
#   R  the page on the REAL engine (no `--frame-proof`: the shell starts the
#      engine as at sign-in, in a fresh data folder with no model): it
#      answers and the window keeps answering Windows while it reads (the
#      first read once took the database lock twice and hung), the banner,
#      the empty transcript card with its buttons waiting, and "Get a
#      model" by keyboard;
#   M  memory with Home open, after reopening it five times, on another
#      page and with the window closed;
#   P  no transcript's words in any evidence, tree or log of the run.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse, the
# clipboard and the foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\home.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out home-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence), pictures, accessibility trees (a transcript's words replaced by
# their length) and the shell's logs. Exits 1 when a check failed, unless
# -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "home-out",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "home.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-home-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Timeline", "Stats", "Transcribe a file", "Dictation", "Words", "Microphone", "Listening", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
$LOG_NAME = "home.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
# What the fixture engine's default scene shows (pages::home::fixtures),
# named as a screen reader names it (tests/home.rs checks the same names).
$HM_CARDS = @("Status: Ready for dictation", "Microphone: Realtek(R) Audio", "Model: Small English Q5_1", "After dictation: Insert at cursor")
$HM_CELLS = @("GPU: On", "Custom words: 56 / 450", "Replacements: 0", "Model kept loaded: Off", "Live transcription: On")
$HM_BUTTONS = @("Insert into focused app", "Copy to clipboard", "Clear")
$HM_STATS = @("Words today: 412", "Dictations today: 9", "Speaking speed: 148 wpm", "Transcribe time: 412 ms", "Recording time: 11.8 s", "Total words: 48,213")
$HM_HOTKEYS = @("Hold to talk: Ctrl + Win", "Toggle dictation: ~ (tilde)", "In Toggle dictation, while you talk: Q saves a note, A pastes the audio. Press again for text.",
  "Paste last transcript: Ctrl + Alt + V", "Open Scribe: Ctrl + Alt + F", "Discard recording: Ctrl + Alt + X", "Transform selection: Ctrl + Alt + R")
# Today's Tab order through the page: the cards, the cells (a cell's fix
# after it, when it has one), the transcript's buttons, the last six months'
# All stats and map, All hotkeys.
$HM_TAB_ORDER = $HM_CARDS + $HM_CELLS + $HM_BUTTONS + @("All stats", "Words by day", "All hotkeys")
$HM_BANNER = "Download a model to start dictating"
$HM_PLACEHOLDER = "Your last dictation shows up here, ready to paste again."
$HM_SAVE_REFUSED = "The settings could not be saved."
# Pieces of the fixture's invented last transcript and dictation words
# (fixtures::LAST_TEXT, LIVE_TEXT): used only to find them on screen and to
# prove no file of the run holds them, never written anywhere.
$HM_PRIVATE = @("retry logic in the sync worker", "water the ferns on the balcony")
# The memory ceilings, in MB of private working set, as Your data's proof
# sets them for the same shell with one page open and the window closed,
# with room for the Home page's cards; the reopening may add at most
# $HM_MEMORY_GROWTH_MB.
$HM_MEMORY_OPEN_MB = 20
$HM_MEMORY_CLOSED_MB = 8
$HM_MEMORY_GROWTH_MB = 2

function Calls { $f = Join-Path $script:dataDir "home-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Call-Count([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
# Whether the engine heard `$call` at least `$count` times within 10 s.
function Heard([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the Home engine to hear '$call'" { (Call-Count $call) -ge $count } 10); $true } catch { $false }
}
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
function Enabled($e) { [bool]($e -and $e.Current.IsEnabled) }
# The page's first card, named whatever the engine says.
function Status-Card($h) {
  foreach ($e in (Find-All $h "Button")) { try { if ($e.Current.Name -like "Status: *") { return $e } } catch {} }
  $null
}
# Home in a fixture scene (`home <scene>`: the open page reads it afresh),
# once the page shows what the scene is about.
function Home-Scene($h, [string]$scene) {
  if ((Page-Title $h) -ne "Home") { Open-Page $h "Home" }
  Request "home $scene"
  [void](Wait-Until "the Home page's cards" { Status-Card $h } 15)
  switch ($scene) {
    "no-model" { [void](Wait-Until "the banner" { Find-El $h $HM_BANNER "Group" } 10) }
    "fallback" { [void](Wait-Until "Make this my microphone" { Btn $h "Make this my microphone" } 10) }
    # The GPU cell's fix comes once the probe answered.
    "warnings" { [void](Wait-Until "Turn on GPU" { Btn $h "Turn on GPU" } 10) }
    "empty" { [void](Wait-Until "the placeholder" { Has-Text $h $HM_PLACEHOLDER } 10) }
    "default" { [void](Wait-Until "the transcript's buttons" { Enabled (Btn $h "Clear") } 10) }
  }
  Mouse-Away
}
# Whether a name holds a transcript's words.
function Is-Private([string]$text) { foreach ($bit in $HM_PRIVATE) { if ($text -and $text.Contains($bit)) { return $true } }; $false }
# The accessibility tree, as Dump-Tree writes it, with a transcript's words
# replaced by their length.
function Home-Tree($h, $name) {
  $lines = foreach ($e in (All-Els $h)) {
    $d = Describe $e
    $n = if (Is-Private $d.name) { "(a transcript's words, $($d.name.Length) characters)" } else { $d.name }
    "{0} | '{1}' | said as: {2} | focusable: {3} | control view: {4} | {5}" -f $d.type, $n, $d.said, $d.focusable, $d.control, ($d.rect -join ",")
  }
  Set-Content (Join-Path $out "tree-$name.txt") $lines -Encoding utf8
}
# Live-Named (an element's UI Automation LiveSetting, read through the COM
# client) is proof-kit's.
function In-Client($rect, $client) { $rect[0] -ge $client.x - 1 -and $rect[1] -ge $client.y - 1 -and ($rect[0] + $rect[2]) -le ($client.x + $client.w + 1) -and ($rect[1] + $rect[3]) -le ($client.y + $client.h + 1) }
# The shell on the real engine: as Start-Shell starts it, without
# `--frame-proof`, so every page runs on the engine it starts (no proof
# requests are read).
function Start-RealShell([string]$name) {
  $script:runIndex++
  $script:dataDir = Join-Path $work ("data-{0}-{1}" -f $script:runIndex, $name)
  $psi = New-Object Diagnostics.ProcessStartInfo $exePath
  $psi.UseShellExecute = $false
  $psi.Arguments = (@("--no-dialog", "--data-dir", $script:dataDir, "--exit-after-ms", "1500000") | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join " "
  $psi.EnvironmentVariables.Remove("SLINT_SCALE_FACTOR")
  $script:proc = [Diagnostics.Process]::Start($psi)
  Log "started the shell on the real engine ($name, pid $($script:proc.Id)): $($psi.Arguments)"
}
# The clipboard's text (Windows PowerShell runs in a single-threaded
# apartment, as the clipboard needs).
function Clip-Get { try { [Windows.Forms.Clipboard]::GetText() } catch { "(unreadable: $($_.Exception.Message))" } }
function Clip-Set([string]$text) { [Windows.Forms.Clipboard]::SetText($text) }

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "home"
  $h = Wait-Window; Start-Sleep -Seconds 3
  Request "size 1120 760"
  [void](Bring-Front $h)
  Home-Scene $h "default"

  Try-Check "H" "page" "The cards, cells, stats, transcript card and hotkey rows with today's names and the fixture's values" {
    Home-Tree $h "home-default"
    Shot-Client $h "home-default" | ForEach-Object { $_.Dispose() }
    $missing = @()
    foreach ($n in ($HM_CARDS + $HM_CELLS + $HM_BUTTONS + @("All stats", "All hotkeys"))) { if (-not (Btn $h $n)) { $missing += "button $n" } }
    foreach ($n in ($HM_STATS + $HM_HOTKEYS)) { if (-not (Has-Text $h $n)) { $missing += "text $n" } }
    foreach ($n in @("Last transcript", "Your last 6 months", "Hotkeys", "Dictation setup", "Your stats")) { if (-not (Find-El $h $n "Group")) { $missing += "group $n" } }
    $text = $false; foreach ($e in (Find-All $h "Text")) { try { if (Is-Private $e.Current.Name) { $text = $true } } catch {} }
    $reads = @("dashboard", "models", "microphones", "engine-status", "hotkeys", "replacements") | Where-Object { (Call-Count $_) -lt 1 }
    Check-All "page" "The cards, cells, stats, transcript card and hotkey rows with today's names and the fixture's values" ([ordered]@{
      "every card, cell, button, stat, hotkey row and group named as today's" = @(($missing.Count -eq 0), $(if ($missing.Count) { "missing: " + ($missing -join "; ") } else { "$($HM_CARDS.Count) cards, $($HM_CELLS.Count) cells, $($HM_STATS.Count) stats, $($HM_HOTKEYS.Count) hotkey rows" }))
      "the last transcript's words are shown (read, not written here)" = $text
      "the page asked the engine for the dashboard, models, microphones, engine status, hotkeys and replacements" = @(($reads.Count -eq 0), $(if ($reads.Count) { "not asked: " + ($reads -join ", ") } else { "all asked" }))
    })
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "Group") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check-All "names" "Every control has a name a screen reader reads" ([ordered]@{
      "no control without a name" = @(($nameless.Count -eq 0), $(if ($nameless.Count) { $nameless -join "; " } else { "none nameless" }))
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in today's order after the top bar, each in view, then leaves the page" {
    Home-Scene $h "default"
    $client = Client $h
    Press K @("Ctrl"); Press Escape
    [void](Tab-To $h $HM_TAB_ORDER[0])
    Press Tab @("Shift"); $before = Focused; Press Tab
    # Forward from the first card, one key at a time with the focus read
    # between (lesson 13), each stop's place checked; one Tab past the page.
    $names = New-Object System.Collections.ArrayList; $stops = New-Object System.Collections.ArrayList
    $outOfView = New-Object System.Collections.ArrayList
    $f = Focused
    for ($i = 0; $i -le $HM_TAB_ORDER.Count; $i++) {
      if ($i -gt 0) { Press Tab; $f = Focused }
      [void]$names.Add($f.name); [void]$stops.Add((Short $f))
      if ($i -lt $HM_TAB_ORDER.Count -and -not (In-Client $f.rect $client)) { [void]$outOfView.Add("$(Short $f) at $($f.rect -join ',')") }
    }
    # And back with Shift+Tab from the stop past the page.
    $back = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt $HM_TAB_ORDER.Count; $i++) { Press Tab @("Shift"); [void]$back.Add((Focused).name) }
    $want = $HM_TAB_ORDER + @("Minimize")
    $backWant = @($HM_TAB_ORDER); [array]::Reverse($backWant)
    Set-Content (Join-Path $out "tab-stops.txt") (@("before: $(Short $before)") + @($stops) + @("back:") + @($back)) -Encoding utf8
    Check-All "tab-order" "Tab reaches every control in today's order after the top bar, each in view, then leaves the page" ([ordered]@{
      "the stop before the page is the top bar's Start" = @(($before.name -eq "Start"), (Short $before))
      "Tab goes through the page in today's order, then to the title bar's Minimize" = @(((@($names) -join "|") -eq ($want -join "|")), (@($stops) -join " > "))
      "Shift+Tab goes back through the same stops" = @(((@($back) -join "|") -eq ($backWant -join "|")), (@($back) -join " > "))
      "every stop in view when focused" = @(($outOfView.Count -eq 0), $(if ($outOfView.Count) { $outOfView -join "; " } else { "all in view" }))
    }) "" "K"
  }

  Try-Check "H" "open-pages" "A card and a cell open their pages by mouse and by keyboard (Enter and Space); All hotkeys and All stats by keyboard" {
    $rows = [ordered]@{}
    Home-Scene $h "default"
    Click-El (Btn $h "Microphone: Realtek(R) Audio"); Mouse-Away
    $p1 = Within-Page $h "Microphone"
    Home-Scene $h "default"
    Click-El (Btn $h "Replacements: 0"); Mouse-Away
    $p2 = Within-Page $h "Words"
    Home-Scene $h "default"
    $f3 = Tab-To $h "Status: Ready for dictation"; Press Enter
    $p3 = Within-Page $h "Dictation"
    Home-Scene $h "default"
    $f4 = Tab-To $h "Live transcription: On"; Press Space
    $p4 = Within-Page $h "Microphone"
    Home-Scene $h "default"
    $f5 = Tab-To $h "All hotkeys"; Press Enter
    $p5 = Within-Page $h "Hotkeys"
    Home-Scene $h "default"
    $f6 = Tab-To $h "All stats"; Press Enter
    $p6 = Within-Page $h "Stats"
    Open-Page $h "Home"
    Check-All "open-pages" "A card and a cell open their pages by mouse and by keyboard (Enter and Space); All hotkeys and All stats by keyboard" ([ordered]@{
      "a click on the Microphone card opened Microphone" = $p1
      "a click on the Replacements cell opened Words" = $p2
      "Enter on the Status card, reached by Tab, opened Dictation" = $p3
      "Space on the Live transcription cell, reached by Tab, opened Microphone" = $p4
      "Enter on All hotkeys, reached by Tab, opened Hotkeys" = $p5
      "Enter on All stats, reached by Tab, opened Stats" = $p6
    })
  }

  Try-Check "H" "transcript-buttons" "Insert by mouse, Copy by Space and Clear by Enter reach the engine; the clipboard is untouched; after Clear the card is empty and its buttons wait" {
    Home-Scene $h "default"
    $marker = "home proof marker " + [guid]::NewGuid().ToString("N").Substring(0, 8)
    Clip-Set $marker
    $n = Call-Count "paste-last"
    Click-El (Btn $h "Insert into focused app"); Mouse-Away
    $insert = Heard "paste-last" ($n + 1)
    $back1 = Wait-Shown $h { param($w) [bool](Enabled (Btn $w "Copy to clipboard")) } "Copy to wait no longer after Insert"
    $n = Call-Count "copy-last"
    $f2 = Tab-To $h "Copy to clipboard"; Press Space
    $copy = Heard "copy-last" ($n + 1)
    $back2 = Wait-Shown $h { param($w) [bool](Enabled (Btn $w "Clear")) } "Clear to wait no longer after Copy"
    $n = Call-Count "clear-last"
    $f3 = Tab-To $h "Clear"; Press Enter
    $clear = Heard "clear-last" ($n + 1)
    $empty = Wait-Shown $h { param($w) [bool](Has-Text $w $HM_PLACEHOLDER) } "the placeholder after Clear"
    $waiting = Wait-Shown $h { param($w) [bool](-not (Enabled (Btn $w "Insert into focused app")) -and -not (Enabled (Btn $w "Copy to clipboard")) -and -not (Enabled (Btn $w "Clear"))) } "the three buttons to wait with nothing to insert"
    $clip = Clip-Get
    Home-Tree $h "home-cleared"
    Check-All "transcript-buttons" "Insert by mouse, Copy by Space and Clear by Enter reach the engine; the clipboard is untouched; after Clear the card is empty and its buttons wait" ([ordered]@{
      "a click on Insert into focused app: the engine heard paste-last" = $insert
      "Copy was ready again after Insert's read" = $back1
      "Space on Copy to clipboard (reached by Tab, $(Short $f2[-1])): the engine heard copy-last" = $copy
      "Clear was ready again after Copy's read" = $back2
      "Enter on Clear (reached by Tab): the engine heard clear-last" = $clear
      "the card then shows the placeholder" = $empty
      "Insert, Copy and Clear then wait" = $waiting
      "the clipboard still holds what the proof put there (the fixture engine writes nothing to it)" = [bool]($clip -eq $marker)
    })
  }

  Try-Check "H" "fix-focus" "A fix link reached by Tab keeps the focus while a read changes the page, and Enter on it saves the setting" {
    Home-Scene $h "warnings"
    $f1 = Tab-To $h "Turn on Live transcription"
    $was = Btn $h "Custom words: 489 / 450"
    # Another window changes the custom words; the event after it makes the
    # page read again, and the Custom words cell changes.
    Request "home-words 10"
    $changed = Wait-Shown $h { param($w) [bool](Btn $w "Custom words: 69 / 450") } "the Custom words cell after the read"
    $kept = Focused
    $n = Call-Count "set incrementalTranscriptionEnabled"
    Press Enter
    $saved = Heard "set incrementalTranscriptionEnabled" ($n + 1)
    $on = Wait-Shown $h { param($w) [bool](Btn $w "Live transcription: On") } "the Live transcription cell to say On"
    Check-All "fix-focus" "A fix link reached by Tab keeps the focus while a read changes the page, and Enter on it saves the setting" ([ordered]@{
      "Tab reached Turn on Live transcription" = @(($f1[-1] -eq "Button 'Turn on Live transcription'"), ($f1 -join " > "))
      "the Custom words cell said 489 / 450 before" = [bool]$was
      "after the read it says 69 / 450" = $changed
      "the focus is still on Turn on Live transcription" = @(($kept.name -eq "Turn on Live transcription"), (Short $kept))
      "Enter saved the setting (the engine heard set incrementalTranscriptionEnabled)" = $saved
      "the cell then says Live transcription: On" = $on
    })
  }

  Try-Check "H" "six-months" "The map of the last six months says its days to the arrow keys; turned off, Turn on by keyboard saves the setting and brings it back" {
    Home-Scene $h "default"
    [void](Tab-To $h "Words by day")
    $today = (Focused).value
    Press Up; Start-Sleep -Milliseconds 300
    $yesterday = (Focused).value
    Shot-Client $h "home-day" | ForEach-Object { $_.Dispose() }
    Request "home stats-off"
    $off = Wait-Shown $h { param($w) [bool](Has-Text $w "Usage stats are off.") } "the line that says they are off"
    $n = Call-Count "set keepUsageStats"
    $f1 = Tab-To $h "Turn on"; Press Enter
    $saved = Heard "set keepUsageStats" ($n + 1)
    $back = Wait-Shown $h { param($w) [bool](Btn $w "All stats") } "the map again"
    Check-All "six-months" "The map of the last six months says its days to the arrow keys; turned off, Turn on by keyboard saves the setting and brings it back" ([ordered]@{
      "it stands on today" = @(($today -like "Tue, Dec 29: *"), $today)
      "Up goes a day back" = @(($yesterday -like "Mon, Dec 28: *"), $yesterday)
      "turned off, the card says so" = $off
      "Enter on Turn on (reached by Tab) saved the setting" = @($saved, ($f1 -join " > "))
      "and the map is back" = $back
    })
  }

  Try-Check "H" "refused-fix" "A refused fix by keyboard puts the cell back and shows the error line; Refresh by keyboard reads again" {
    Home-Scene $h "warnings"
    Request "home-fail set $HM_SAVE_REFUSED"
    $f1 = Tab-To $h "Turn on GPU"; Press Space
    $asked = Heard "set gpuAcceleration"
    $said = Wait-Shown $h { param($w) [bool](Has-Text $w $HM_SAVE_REFUSED) } "the error line"
    $off = [bool](Btn $h "GPU: Off")
    Shot-Client $h "home-refused" | ForEach-Object { $_.Dispose() }
    Home-Tree $h "home-refused"
    $reads = Call-Count "dashboard"
    $f2 = ShiftTab-To $h "Refresh"; Press Enter
    $again = Heard "dashboard" ($reads + 1)
    Check-All "refused-fix" "A refused fix by keyboard puts the cell back and shows the error line; Refresh by keyboard reads again" ([ordered]@{
      "Space on Turn on GPU (reached by Tab) asked for the save" = @($asked, ($f1 -join " > "))
      "refused, the line says '$HM_SAVE_REFUSED'" = $said
      "the cell still says GPU: Off" = $off
      "Enter on Refresh (reached by Shift+Tab) read the dashboard again" = @($again, ($f2 -join " > "))
    })
  }

  Try-Check "A" "live-regions" "The banner and the error line are assertive live regions, a card's detail a polite one" {
    Home-Scene $h "no-model"
    $banner = Live-Named $h $HM_BANNER
    Home-Scene $h "fallback"
    $detail = Live-Named $h "Saved mic not connected"
    Home-Scene $h "default"
    $model = Live-Named $h "Whisper"
    Home-Scene $h "warnings"
    Request "home-fail set $HM_SAVE_REFUSED"
    Click-El (Btn $h "Turn on Live transcription"); Mouse-Away
    [void](Wait-Shown $h { param($w) [bool](Has-Text $w $HM_SAVE_REFUSED) } "the error line")
    $errorLine = Live-Named $h $HM_SAVE_REFUSED
    Check-All "live-regions" "The banner and the error line are assertive live regions, a card's detail a polite one" ([ordered]@{
      "the '$HM_BANNER' banner is assertive" = @(($banner -eq "assertive"), $banner)
      "the error line is assertive" = @(($errorLine -eq "assertive"), $errorLine)
      "the Microphone card's detail 'Saved mic not connected' is polite" = @(($detail -eq "polite"), $detail)
      "the Model card's detail 'Whisper' is polite" = @(($model -eq "polite"), $model)
    }) "" "A"
  }
  Stop-Shell

  Try-Check "M" "memory" "Memory: Home open, after reopening it five times, on another page, the window closed" {
    Start-Shell "memory"
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    [void](Wait-Until "the Home page's cards" { Status-Card $hm } 15)
    $m0 = Sample "Home open (fixture engine), first"
    # One round to About and back before the first measure, so the growth
    # counts Home's reopenings, not About's first drawing.
    Open-Page $hm "About"; Open-Page $hm "Home"; [void](Wait-Until "the Home page's cards" { Status-Card $hm } 15)
    Mouse-Away; Start-Sleep -Seconds 2
    $m1 = Sample "Home open (fixture engine), after About once"
    for ($i = 0; $i -lt 5; $i++) { Open-Page $hm "About"; Open-Page $hm "Home"; [void](Wait-Until "the Home page's cards" { Status-Card $hm } 15) }
    Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "Home open after five reopenings"
    Open-Page $hm "About"; Mouse-Away; Start-Sleep -Seconds 2
    $m3 = Sample "About open (Home left)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    $over = @($m0, $m1, $m2, $m3 | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $HM_MEMORY_OPEN_MB })
    $growth = if ($null -ne $m1.privateWorkingSetMb -and $null -ne $m2.privateWorkingSetMb) { [math]::Round($m2.privateWorkingSetMb - $m1.privateWorkingSetMb, 2) } else { $null }
    Check-All "memory" "Memory: Home open, after reopening it five times, on another page, the window closed" ([ordered]@{
      "at most $HM_MEMORY_OPEN_MB MB private working set with the window open" = @(($over.Count -eq 0), (($m0, $m1, $m2, $m3 | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB" }) -join "; "))
      "five reopenings added at most $HM_MEMORY_GROWTH_MB MB" = @(($null -ne $growth -and $growth -le $HM_MEMORY_GROWTH_MB), "$growth MB")
      "at most $HM_MEMORY_CLOSED_MB MB with the window closed" = @(($null -ne $m4.privateWorkingSetMb -and $m4.privateWorkingSetMb -le $HM_MEMORY_CLOSED_MB), "$($m4.privateWorkingSetMb) MB")
      "the window was gone after Close" = (-not $m4.windowExists)
    }) (($report.memory | ForEach-Object { "$($_.point): commit $($_.privateBytesMb) MB" }) -join "; ") "M"
  }
  Stop-Shell

  Try-Check "R" "real-engine" "On the real engine: the page answers while the window keeps answering Windows, the banner, the empty card with its buttons waiting, Get a model by keyboard" {
    Start-RealShell "real"
    $hr = Wait-Window
    [void](Bring-Front $hr)
    # The window is asked every 250 ms whether it answers (WM_NULL, 2 s at
    # most) while the page makes its first read, until the cards are there.
    $slowest = 0; $hung = 0; $asks = 0
    $deadline = (Get-Date).AddSeconds(60); $card = $null
    while ((Get-Date) -lt $deadline) {
      $ms = [W]::Answers($hr, 2000); $asks++
      if ($ms -lt 0) { $hung++ } elseif ($ms -gt $slowest) { $slowest = $ms }
      try { $card = Status-Card $hr } catch { $card = $null }
      if ($card) { break }
      Start-Sleep -Milliseconds 250
    }
    $cardName = if ($card) { $card.Current.Name } else { "" }
    # Then for five seconds more, the page's other reads coming in.
    $until = (Get-Date).AddSeconds(5)
    while ((Get-Date) -lt $until) { $ms = [W]::Answers($hr, 2000); $asks++; if ($ms -lt 0) { $hung++ } elseif ($ms -gt $slowest) { $slowest = $ms }; Start-Sleep -Milliseconds 250 }
    $bannerLive = Live-Named $hr $HM_BANNER
    $placeholder = Has-Text $hr $HM_PLACEHOLDER
    $waiting = @($HM_BUTTONS | Where-Object { $e = Btn $hr $_; $e -and -not $e.Current.IsEnabled }).Count
    Mouse-Away
    Shot-Client $hr "home-real" | ForEach-Object { $_.Dispose() }
    Home-Tree $hr "home-real"
    $m = Sample "Home open on the real engine (no model)"
    [void]$report.memory.Add($m)
    $f = Tab-To $hr "Get a model"; Press Enter
    $models = Within-Page $hr "Models & language"
    Open-Page $hr "Home"
    $again = Within "the cards on the second opening" { Status-Card $hr } 30
    $answers = [W]::Answers($hr, 2000)
    Check-All "real-engine" "On the real engine: the page answers while the window keeps answering Windows, the banner, the empty card with its buttons waiting, Get a model by keyboard" ([ordered]@{
      "the page showed its cards within 60 s" = @([bool]$card, $(if ($card) { "'$cardName'" } else { "no Status card" }))
      "the window answered Windows every time it was asked" = @(($hung -eq 0), "$asks asks, $hung not answered within 2 s, the slowest $slowest ms")
      "the '$HM_BANNER' banner, assertive (a fresh data folder has no model)" = @(($bannerLive -eq "assertive"), $bannerLive)
      "the transcript card shows its placeholder" = $placeholder
      "Insert, Copy and Clear wait with nothing to insert" = @(($waiting -eq 3), "$waiting of 3 disabled")
      "Enter on Get a model (reached by Tab) opened Models & language" = @($models, ($f -join " > "))
      "Home opened again and read again" = $again
      "the window still answers" = @(($answers -ge 0), "$answers ms")
    }) "memory on the real engine with Home open: $($m.privateWorkingSetMb) MB private working set, commit $($m.privateBytesMb) MB" "R"
  }
  Stop-Shell
}
function Within-Page($h, [string]$name) { try { [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10); $true } catch { $false } }
function Within([string]$what, [scriptblock]$test, [int]$seconds) { try { [void](Wait-Until $what $test $seconds); $true } catch { $false } }

# No file the run wrote (its log, trees, the shell's logs, the engine's
# journal) nor the report holds a transcript's words.
function Privacy-Check {
  Try-Check "P" "no-words" "No transcript's words in any evidence, tree or log of the run" {
    $files = @(Get-ChildItem -Recurse -File $out -Include *.txt, *.log, *.json -ErrorAction SilentlyContinue)
    $journals = @(Get-ChildItem -Recurse -File $work -Include home-calls.txt, *.log -ErrorAction SilentlyContinue)
    $holding = @(foreach ($file in ($files + $journals)) { $t = [IO.File]::ReadAllText($file.FullName); if (Is-Private $t) { $file.FullName.Replace($out, "<out>").Replace($work, "<work>") } })
    $inReport = Is-Private ($report | ConvertTo-Json -Depth 12)
    Check-All "no-words" "No transcript's words in any evidence, tree or log of the run" ([ordered]@{
      "no file of the run holds them" = @(($holding.Count -eq 0), "$(($files + $journals).Count) files read$(if ($holding.Count) { '; holding them: ' + ($holding -join ', ') })")
      "the report does not hold them" = (-not $inReport)
    }) "" "P"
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
  try { Privacy-Check } catch { Note "the privacy check could not run: $($_.Exception.Message)" }
  Save-Report
}

$failed = @($report.checks | Where-Object { $_.result -eq "fail" })
$notRun = @($report.checks | Where-Object { $_.result -eq "not-run" })
Log "$($report.checks.Count) checks: $(@($report.checks | Where-Object { $_.result -eq 'pass' }).Count) passed, $($failed.Count) failed, $($notRun.Count) not run"
foreach ($f in $failed) { Log "FAILED $($f.proof) $($f.id): $($f.evidence)" }
if ($report.stopped) { Log "the run stopped early: $($report.stopped)"; if (-not $ReportOnly) { exit 1 } }
if ($failed.Count -and -not $ReportOnly) { exit 1 }
exit 0
