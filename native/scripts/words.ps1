# The Stage 4 proofs of the native Words page (docs/PARITY.md, "Words,
# behavior by behavior"), on a hosted Windows runner: the release exe's real
# window on the fixture Words engine (`--frame-proof`: invented settings and
# replacements.txt, a clipboard and a file picker that are only written
# down, every command it hears written to words-calls.txt), driven with real
# keys and mouse (SendInput) and read back through UI Automation and the
# screen.
#
#   W  every behavior of today's page: custom words typed and saved when
#      left, the counter and the warning, Write it as a sentence and Keep what
#      fits; Remove filler words, More, the filler words, Advanced and the
#      pause; a refused save and Refresh; adding a replacement by keyboard and
#      by mouse, Find, remove, Copy all, Open file, the format guide, Paste a
#      list, Import file, replacements.txt edited elsewhere, Parakeet's note
#      and Change model; by keyboard and by mouse;
#   K  every control reached by Tab in today's order, each one in view when
#      it has the focus, and every control named for a screen reader;
#   M  memory: Words open, left, and the window closed.
#
# With -Look it draws the page in each pictured state beside today's
# (-Today\words, from native/gallery/web/frame-capture.mjs --words) in
# Midnight and Daylight instead, and measures how far they differ: the share
# of differing pixels per region, and every box of the default scene against
# today's (-NativeGeometry, from tests/words_pictures.rs with
# SCRIBE_WORDS_PICTURES and SCRIBE_WORDS_FONT=system), which must be within
# one device pixel.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\words.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out words-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, the memory), pictures, accessibility trees and the shell's logs.
# Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "words-out",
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
if ($env:GITHUB_ACTIONS -ne "true") { throw "words.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-words-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "words.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
function Calls { $f = Join-Path $script:dataDir "words-calls.txt"; if (Test-Path $f) { @(Get-Content $f -Encoding utf8) } else { @() } }
# How many commands the fixture engine has heard so far: take it before an
# action and hand it to `Heard`. The journal only grows and earlier checks
# wrote the same calls, so only lines after the mark prove the action, and
# exactly one of them: `Heard` waits for the first, then looks again a
# moment later for a second (as Dictation's `Mark` and `Heard` do, with the
# count added).
function Mark { @(Calls).Count }
function Calls-Since([int]$since, [scriptblock]$match) { @(Calls | Select-Object -Skip $since | Where-Object $match) }
function Heard-Once([int]$since, [scriptblock]$match, [string]$what) {
  try { [void](Wait-Until "the Words engine to hear $what" { (Calls-Since $since $match).Count -ge 1 } 10) } catch { return $false }
  Start-Sleep -Milliseconds 400
  (Calls-Since $since $match).Count -eq 1
}
function Heard([string]$call, [int]$since) { Heard-Once $since { $_ -eq $call } "'$call'" }
function Heard-Like([string]$pattern, [int]$since) { Heard-Once $since { $_ -like $pattern } "'$pattern'" }
# An element by its name, whatever UI Automation calls its type.
function Named($h, [string]$name) { foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -eq $name) { return $e } } catch {} }; $null }
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Edit-Of($h, [string]$name) { Find-El $h $name "Edit" }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Says($h, [string]$text) { [bool](Named $h $text) }
function Wait-Says($h, [string]$text, [int]$seconds = 10) { try { [void](Wait-Until "'$text'" { Says $h $text } $seconds); $true } catch { $false } }
function Value-Of($e) { (Describe $e).value }
# True once `test` holds, false when it does not within `seconds`: what a
# step waits for instead of a fixed sleep.
function Waited([string]$what, [scriptblock]$test, [int]$seconds = 5) { try { [void](Wait-Until $what $test $seconds); $true } catch { $false } }
# The rows' "More" links, named as today's: "More about <setting>".
function Mores($h) { @(All-Els $h | Where-Object { $_.Current.Name -like "More about *" }) }
# The Remove filler words switch (not its row, a Group of the same name),
# and its state as UI Automation's Toggle pattern says it: On or Off.
function Filler-Switch($h) { @(All-Els $h | Where-Object { $_.Current.Name -eq "Remove filler words" -and (Type-Name $_) -ne "Group" })[0] }
function Toggle-State($e) { $p = $null; if ($e -and $e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { "$($p.Current.ToggleState)" } else { "(no toggle)" } }
function Settings-Reads { @(Calls | Where-Object { $_ -eq "settings" }).Count }
# Clicks into a field, selects what it holds and types `text`.
function Retype($h, [string]$name, [string]$text) {
  Click-El (Edit-Of $h $name); Press "A" @("Ctrl"); Press "Back"
  if ($text) { Type-Keys $text }
}
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# What shows once a fixture scene is on screen (fixtures::scene): its
# settings and file read, and its own part staged, with nothing of another
# scene's left.
$PARAKEET_NOTE = "Not used by Parakeet. Kept for Whisper models. Replacements work with every model."
function Scene-Shown($h, [string]$scene) {
  $paste = [bool](Edit-Of $h "Replacements to add, one per line")
  $format = [bool](Find-El $h "How to write replacements" "Group")
  $keep = [bool](Btn $h "Keep what fits")
  $parakeet = Says $h $PARAKEET_NOTE
  $count = switch ($scene) { "busy" { 9 } "parakeet" { 0 } default { 6 } }
  $read = Says $h "$count replacements in replacements.txt"
  switch ($scene) {
    "default" { $read -and -not ($paste -or $format -or $keep -or $parakeet) -and [bool](Btn $h "Write it as a sentence") }
    "busy" { $read -and $keep -and -not ($paste -or $format -or $parakeet) -and [bool](Edit-Of $h "Pause length before removing a filler, in milliseconds") }
    "parakeet" { $read -and $parakeet -and -not ($paste -or $format -or $keep) }
    "paste" { $read -and $paste -and -not ($format -or $keep -or $parakeet) }
    "format" { $format -and -not ($paste -or $keep -or $parakeet) }
    default { throw "no scene $scene" }
  }
}
# Words opened fresh on a fixture scene, its file read.
function Fresh-Words($h, [string]$scene = "default") {
  Open-Page $h "Words"
  Request "words scene $scene"
  if (-not (Waited "the $scene scene" { Scene-Shown $h $scene } 10)) { throw "Words did not show the $scene scene" }
  Mouse-Away
}
function Inside($r, $box) { $r.x -ge $box.x - 1 -and $r.y -ge $box.y - 1 -and ($r.x + $r.w) -le ($box.x + $box.w + 1) -and ($r.y + $r.h) -le ($box.y + $box.h + 1) }

# ---- the proofs ------------------------------------------------------------------
# What Keep what fits saves from the busy scene's words: the same text as
# `fixtures::LONG_HINT_KEPT`, which a unit test holds to the engine's trim
# and to this line.
$LONG_HINT_KEPT = "Scribe, Tauri, whisper.cpp, Vulkan, n8builds, Appturnity, Supabase, Cloudflare, wrangler, Durable Objects, Slint, Traybay, Pulse, Parakeet, Kubernetes, PostgreSQL, Playwright, TypeScript, Cargo, Clippy, rustfmt, WebView2, winit, Segoe UI, Lucide, Vite, Vitest, React, Tailwind, shadcn, Drizzle, Turbopack, Next.js, Vercel, GitHub Actions, Dependabot, release-kit, devguard, pass-env, PowerShell, WSL, Ubuntu, Claude Code, Codex, ChatGPT, Gemini"
# The Tab order's first stops, as today's page has them; the names check
# also requires each of them among the controls it read.
$WANT_STOPS = @("Edit 'Custom words'", "Button 'Write it as a sentence'", "Button 'More about Remove filler words'", "Button 'Remove filler words'", "Button 'More about Filler words'",
  "Edit 'Filler words, comma-separated'", "Button 'Advanced'", "Button 'Open file'", "Button 'Copy all'", "Button 'Format'",
  "Edit 'Heard'", "Edit 'Written'", "Edit 'Find a replacement'", "Button 'Remove nate builds'")
function Run-Proofs {
  Start-Shell "words"
  $h = Wait-Window; Start-Sleep -Seconds 3
  [void](Bring-Front $h)
  Request "size 1120 760"
  Fresh-Words $h
  $client = Client $h

  Try-Check "W" "cards" "The three cards with today's words, count and counter" {
    Dump-Tree $h "words-default"
    $cards = @("Custom words", "Filler words", "Replacements" | Where-Object { Find-El $h $_ "Group" })
    $ok = $cards.Count -eq 3 -and (Says $h "56 / 450") -and (Says $h "6 replacements in replacements.txt") -and (Find-El $h "Replacements" "List")
    Check "W" "cards" "The three cards with today's words, count and counter" (Verdict $ok) "cards: $($cards -join ', '); '56 / 450': $(Says $h '56 / 450'); '6 replacements in replacements.txt': $(Says $h '6 replacements in replacements.txt')"
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    # None nameless proves nothing unless the controls were read at all:
    # every control the Tab order names must be among them, so a tree UI
    # Automation could not read fails instead of passing empty.
    $controls = New-Object System.Collections.ArrayList
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ListItem", "List")) { [void]$controls.Add($e.Current.Name); if (-not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } } catch {} })
    $wantNames = @($WANT_STOPS | ForEach-Object { ($_ -split " ", 2)[1].Trim("'") })
    $missing = @($wantNames | Where-Object { $controls -notcontains $_ })
    $read = $controls.Count -ge $WANT_STOPS.Count -and $missing.Count -eq 0
    Check "K" "names" "Every control has a name a screen reader reads" (Verdict ($read -and $nameless.Count -eq 0)) "controls read: $($controls.Count) (at least $($WANT_STOPS.Count)); of the Tab order's $($wantNames.Count) not read: $(if ($missing.Count) { $missing -join ', ' } else { 'none' }); $(if ($nameless.Count) { 'nameless: ' + ($nameless -join '; ') } else { 'none nameless' })"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in today's order, and each one is in view" {
    Fresh-Words $h
    Click-El (Edit-Of $h "Custom words"); Press "Tab" @("Shift")
    $stops = New-Object System.Collections.ArrayList; $outOfView = New-Object System.Collections.ArrayList
    $page = [ordered]@{ x = $client.x + 190; y = $client.y + 32; w = $client.w - 190; h = $client.h - 32 }
    for ($i = 0; $i -lt 60; $i++) {
      Press "Tab"; $f = Focused
      [void]$stops.Add((Short $f))
      if ($f.name -eq "Minimize" -or $f.type -eq "(none)") { break }
      $r = [ordered]@{ x = $f.rect[0]; y = $f.rect[1]; w = $f.rect[2]; h = $f.rect[3] }
      if (-not (Inside $r $page)) { [void]$outOfView.Add("$(Short $f) at $($f.rect -join ',')") }
    }
    $want = $WANT_STOPS
    $head = @($stops | Select-Object -First $want.Count)
    $removes = @($stops | Where-Object { $_ -like "Button 'Remove *'" -and $_ -ne "Button 'Remove filler words'" }).Count
    # The switch may be a check box to UI Automation: compare by name.
    $names = { param($list) @($list | ForEach-Object { ($_ -split " ", 2)[1] }) }
    $ok = ((& $names $head) -join "|") -eq ((& $names $want) -join "|") -and $removes -eq 6 -and ($stops -contains "Button 'Paste a list'") -and ($stops -contains "Button 'Import file'") -and $outOfView.Count -eq 0
    Check "K" "tab-order" "Tab reaches every control in today's order, and each one is in view" (Verdict $ok) "$($stops.Count) Tabs: $($stops -join ', '); out of view when focused: $(if ($outOfView.Count) { $outOfView -join '; ' } else { 'none' })"
    Set-Content (Join-Path $out "tab-stops.txt") $stops -Encoding utf8
  }

  Try-Check "W" "custom-words" "Custom words typed by keyboard: the counter follows, saved when left" {
    Fresh-Words $h
    $m = Mark
    Retype $h "Custom words" "Tauri, Claude"
    $count = Wait-Says $h "13 / 450"
    $early = (Calls-Since $m { $_ -like "set vocabularyPrompt=*" }).Count
    Press "Tab"
    $saved = Heard 'set vocabularyPrompt="Tauri, Claude"' $m
    Check "W" "custom-words" "Custom words typed by keyboard: the counter follows, saved when left" (Verdict ($count -and $early -eq 0 -and $saved)) "the counter said 13 / 450: $count; saves while typing: $early; Tab left it and it saved: $saved"
  }

  Try-Check "W" "sentence" "Write it as a sentence by mouse, Keep what fits by keyboard" {
    $m = Mark
    Click-El (Btn $h "Write it as a sentence")
    $sentence = Heard 'set vocabularyPrompt="My notes mention Tauri and Claude."' $m
    Fresh-Words $h "busy"
    $over = Wait-Says $h "Keep what fits"
    $warned = [bool](@(Find-All $h "Text" | Where-Object { $_.Current.Name -like "Over by * characters.*" }).Count)
    $keep = Btn $h "Keep what fits"
    # From the words, two Tabs: Write it as a sentence, then Keep what fits.
    Click-El (Edit-Of $h "Custom words"); Press "Tab"; Press "Tab"; $f = Focused; $m = Mark; Press "Enter"
    # Exactly the trimmed words (fixtures::LONG_HINT_KEPT), not any save.
    $kept = Heard ('set vocabularyPrompt="' + $LONG_HINT_KEPT + '"') $m
    Check "W" "sentence" "Write it as a sentence by mouse, Keep what fits by keyboard" (Verdict ($sentence -and [bool]$keep -and $warned -and $kept -and $f.name -eq "Keep what fits")) "the sentence saved: $sentence; over the limit the warning shows: $warned and Keep what fits: $([bool]$keep); keyboard reached $(Short $f) and Enter saved: $kept"
  }

  Try-Check "W" "filler" "Remove filler words by mouse and Space, More, the words saved when left" {
    Fresh-Words $h
    $switch = Named $h "Remove filler words" | Where-Object { (Type-Name $_) -ne "Group" }
    if (-not $switch) { $switch = @(All-Els $h | Where-Object { $_.Current.Name -eq "Remove filler words" -and (Type-Name $_) -ne "Group" })[0] }
    $m = Mark; Click-El $switch; $on = Heard "set fillerSuppressionEnabled=true" $m
    $m = Mark; Press "Space"; $off = Heard "set fillerSuppressionEnabled=false" $m
    $mores = @(Mores $h | Sort-Object { (Rect-Of $_).y })
    $named = @($mores | ForEach-Object { $_.Current.Name })
    Click-El $mores[0]
    # The row's words are its description, which UI Automation does not
    # report: the link that showed the rest is gone, the other one stays.
    [void](Waited "the clicked More to go" { (Mores $h).Count -lt $mores.Count })
    $left = @(Mores $h | ForEach-Object { $_.Current.Name })
    $more = ($named -join "|") -eq "More about Remove filler words|More about Filler words" -and ($left -join "|") -eq "More about Filler words"
    Shot-Client $h "words-more" | ForEach-Object { $_.Dispose() }
    $m = Mark; Retype $h "Filler words, comma-separated" "um uh Like"; Press "Tab"
    $words = Heard 'set fillerWords=["um","uh","like"]' $m
    $shown = (Value-Of (Edit-Of $h "Filler words, comma-separated")) -eq "um, uh, like"
    Check "W" "filler" "Remove filler words by mouse and Space, More, the words saved when left" (Verdict ($on -and $off -and $more -and $words -and $shown)) "a click turned it on: $on; Space off: $off; the links before: $($named -join ', '); after the first was clicked: $($left -join ', '); More showed the rest: $more; the words saved: $words and show as stored: $shown"
  }

  Try-Check "W" "pause" "Advanced opens the pause; it keeps digits, holds the range and saves on Enter" {
    Fresh-Words $h
    $hidden = -not (Edit-Of $h "Pause length before removing a filler, in milliseconds")
    Click-El (Btn $h "Advanced")
    $opened = Waited "the pause field" { Edit-Of $h "Pause length before removing a filler, in milliseconds" }
    # Off (and said so under the row) while removal is off.
    $blocked = $opened -and -not (Edit-Of $h "Pause length before removing a filler, in milliseconds").Current.IsEnabled
    $switch = Filler-Switch $h
    $m = Mark; Click-El $switch; $on = Heard "set fillerSuppressionEnabled=true" $m
    $enabled = Waited "the pause field on" { (Edit-Of $h "Pause length before removing a filler, in milliseconds").Current.IsEnabled }
    $m = Mark; Retype $h "Pause length before removing a filler, in milliseconds" "2000"; Press "Enter"
    $saved = Heard "set fillerPauseThresholdMs=1500" $m
    $value = Value-Of (Edit-Of $h "Pause length before removing a filler, in milliseconds")
    Check "W" "pause" "Advanced opens the pause; it keeps digits, holds the range and saves on Enter" (Verdict ($hidden -and $blocked -and $on -and $enabled -and $saved -and $value -eq "1500")) "hidden while closed: $hidden; off while removal was off: $blocked; the switch turned removal on: $on and the field on: $enabled; 2000 and Enter saved 1500: $saved, the field shows '$value'"
  }

  Try-Check "W" "error" "A refused save puts the value back and says why; Refresh reads again" {
    Fresh-Words $h
    Request "words fail The settings could not be saved."
    $switch = Filler-Switch $h
    $before = Toggle-State $switch
    $m = Mark
    Click-El $switch
    $tried = Heard "set fillerSuppressionEnabled=true" $m
    $said = Wait-Says $h "The settings could not be saved."
    $after = Toggle-State (Filler-Switch $h)
    Shot-Client $h "words-error" | ForEach-Object { $_.Dispose() }
    $reads = Settings-Reads
    Click-El (Btn $h "Refresh")
    $again = Waited "the settings read again" { (Settings-Reads) -gt $reads }
    Check "W" "error" "A refused save puts the value back and says why; Refresh reads again" (Verdict ($before -eq "Off" -and $tried -and $said -and $after -eq "Off" -and $again)) "the switch was $before; the click asked to turn it on: $tried; the error line said it: $said; the switch reads $after after the refusal; Refresh read the settings again: $again"
  }

  Try-Check "W" "add" "Add by keyboard and by mouse: added, then a duplicate" {
    Fresh-Words $h
    $m = Mark
    Retype $h "Heard" "get hub"; Retype $h "Written" "GitHub"; Press "Enter"
    $added = (Heard "add get hub -> GitHub" $m) -and (Wait-Says $h "Added 1.") -and (Wait-Says $h "7 replacements in replacements.txt")
    $cleared = -not (Value-Of (Edit-Of $h "Heard"))
    Retype $h "Heard" "Get Hub"; Retype $h "Written" "GitHub"; Click-El (Btn $h "Add")
    $dup = Wait-Says $h "Added 0; 1 you already had."
    Check "W" "add" "Add by keyboard and by mouse: added, then a duplicate" (Verdict ($added -and $cleared -and $dup)) "Enter added it and said so: $added; the form emptied: $cleared; the same heard phrase by mouse: $dup"
  }

  Try-Check "W" "find-remove" "Find filters the list, none says so; remove by mouse" {
    Fresh-Words $h
    Retype $h "Find a replacement" "claude"
    $one = Waited "one row left" { @(Find-All $h "ListItem").Count -eq 1 }
    Retype $h "Find a replacement" "nothing like this"
    $none = Wait-Says $h "No match." 5
    Retype $h "Find a replacement" ""
    [void](Waited "the six rows back" { @(Find-All $h "ListItem").Count -eq 6 })
    $m = Mark
    Click-El (Btn $h "Remove clawed")
    $removed = (Heard "remove clawed -> Claude" $m) -and (Wait-Says $h "5 replacements in replacements.txt")
    Check "W" "find-remove" "Find filters the list, none says so; remove by mouse" (Verdict ($one -and $none -and $removed)) "'claude' left one row: $one; no match said: $none; the remove button removed it: $removed"
  }

  Try-Check "W" "copy-open" "Copy all says Copied; Open file goes to the engine's opener" {
    Fresh-Words $h
    $m = Mark
    Click-El (Btn $h "Copy all")
    $copied = [bool](Wait-Until "Copied" { Btn $h "Copied" } 5) -and (Heard-Like "copy nate builds -> n8builds | *" $m)
    $back = [bool](Wait-Until "Copy all again" { Btn $h "Copy all" } 5)
    $m = Mark; Click-El (Btn $h "Open file"); $open = Heard "open-file" $m
    Check "W" "copy-open" "Copy all says Copied; Open file goes to the engine's opener" (Verdict ($copied -and $back -and $open)) "Copied: $copied, then Copy all again: $back; Open file: $open"
  }

  Try-Check "W" "format" "The format guide: Close has the focus, Tab stays inside, Full guide, Escape closes" {
    Fresh-Words $h
    Click-El (Btn $h "Format")
    $dialog = Waited "the format guide" { Find-El $h "How to write replacements" "Group" }
    [void](Waited "Close to have the focus" { (Focused).name -eq "Close" })
    $f = Focused
    Shot-Client $h "words-format" | ForEach-Object { $_.Dispose() }
    $seen = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt 3; $i++) { Press "Tab"; [void]$seen.Add((Short (Focused))) }
    $inside = @($seen | Where-Object { $_ -notin @("Button 'Close'", "Button 'Full guide'") }).Count -eq 0
    $m = Mark; Click-El (Btn $h "Full guide"); $guide = Heard "open https://github.com/n8watkins/scribe/blob/main/docs/REPLACEMENTS.md" $m
    Press "Escape"
    $closed = Waited "the format guide to close" { -not (Find-El $h "How to write replacements" "Group") }
    Check "W" "format" "The format guide: Close has the focus, Tab stays inside, Full guide, Escape closes" (Verdict ([bool]$dialog -and $f.name -eq "Close" -and $inside -and $guide -and $closed)) "the dialog: $([bool]$dialog), focus on $(Short $f); Tabs went $($seen -join ', '); Full guide: $guide; Escape closed it: $closed"
  }

  Try-Check "W" "paste" "Paste a list: the preview, Add n, Cancel; Import file fills the box" {
    Fresh-Words $h
    Click-El (Btn $h "Paste a list")
    [void](Waited "the paste box" { Edit-Of $h "Replacements to add, one per line" })
    Click-El (Edit-Of $h "Replacements to add, one per line")
    Type-Keys "get hub -> GitHub"; Press "Enter"; Type-Keys "not a pair"
    $preview = Wait-Says $h "1 new, 1 not understood"
    Shot-Client $h "words-paste" | ForEach-Object { $_.Dispose() }
    $m = Mark; Click-El (Btn $h "Add 1"); $added = Heard "add get hub -> GitHub" $m
    $closed = [bool](Wait-Until "the box to close" { Btn $h "Paste a list" } 5)
    $m = Mark
    Click-El (Btn $h "Import file")
    $picked = (Heard "pick-file" $m) -and [bool](Wait-Until "the picked file" { Edit-Of $h "Replacements to add, one per line" } 5)
    $value = Value-Of (Edit-Of $h "Replacements to add, one per line")
    Click-El (Btn $h "Cancel")
    $gone = Waited "the paste box to close" { -not (Edit-Of $h "Replacements to add, one per line") }
    Check "W" "paste" "Paste a list: the preview, Add n, Cancel; Import file fills the box" (Verdict ($preview -and $added -and $closed -and $picked -and $value -like "# a list from a file*" -and $gone)) "the preview said '1 new, 1 not understood': $preview; Add 1: $added and the box closed: $closed; Import file put the picked text in the box: $picked ('$value'); Cancel closed it: $gone"
  }

  Try-Check "W" "outside" "replacements.txt edited elsewhere shows at once, with the skipped line" {
    Fresh-Words $h
    Request "words outside"
    $count = Wait-Says $h "7 replacements in replacements.txt"
    $skipped = Wait-Says $h "1 line skipped: 3. Each needs `"heard -> written`"."
    Check "W" "outside" "replacements.txt edited elsewhere shows at once, with the skipped line" (Verdict ($count -and $skipped)) "the count followed: $count; the skipped line said: $skipped"
  }

  Try-Check "W" "parakeet" "With Parakeet the note shows and Change model opens Models & language" {
    Fresh-Words $h
    Request "words parakeet on"
    $note = Wait-Says $h "Not used by Parakeet. Kept for Whisper models. Replacements work with every model."
    $noButtons = -not (Btn $h "Write it as a sentence")
    Shot-Client $h "words-parakeet" | ForEach-Object { $_.Dispose() }
    Click-El (Btn $h "Change model")
    [void](Waited "Models & language" { (Page-Title $h) -eq "Models & language" })
    $page = Page-Title $h
    Request "words parakeet off"
    Check "W" "parakeet" "With Parakeet the note shows and Change model opens Models & language" (Verdict ($note -and $noButtons -and $page -eq "Models & language")) "the note: $note; no helpers: $noButtons; Change model opened '$page'"
  }

  Try-Check "W" "leave" "What was typed is saved when the page is left" {
    Fresh-Words $h
    $m = Mark
    Retype $h "Custom words" "typed and left"
    Click-El (Entry $h "Home")
    $saved = Heard 'set vocabularyPrompt="typed and left"' $m
    Check "W" "leave" "What was typed is saved when the page is left" (Verdict $saved) "leaving for Home saved it: $saved"
  }
  Stop-Shell

  Try-Check "M" "memory" "Memory: Words open, left, and the window closed" {
    Start-Shell "memory"
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    $m1 = Sample "window open on Home"
    Open-Page $hm "Words"; Start-Sleep -Seconds 2
    $m2 = Sample "Words open"
    Open-Page $hm "Home"; Start-Sleep -Seconds 2
    $m3 = Sample "after leaving Words (Home open)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    # Judged: the window was open on Words and gone once closed. The
    # megabytes are reported for the memory budget and not judged here.
    $ok = $m2.windowExists -and -not $m4.windowExists
    Check "M" "memory" "Memory: Words open, left, and the window closed" (Verdict $ok) ("the window open on Words: $($m2.windowExists); gone 5 s after closing: $(-not $m4.windowExists); report only, not judged: " + (($report.memory | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB (commit $($_.privateBytesMb) MB)" }) -join "; "))
    Stop-Shell
  }
}

# ---- the look ------------------------------------------------------------------
$LOOK_SCENES = @("default", "busy", "parakeet", "paste", "format")
# The boxes compared: today's geometry names, which the native geometry
# uses too (gallery/web/words-scenes.mjs, tests/words_pictures.rs).
$BOX_NAMES = @("customCard", "fillerCard", "replacementsCard", "customHint", "customWords", "counter", "sentence",
  "removeRow", "removeToggle", "fillerRow", "fillerWords", "advanced", "advancedSummary", "replacementsHint",
  "summary", "openFile", "copyAll", "format", "heard", "written", "add", "search", "list", "pasteList", "importFile")
# The scenes measured box by box, with their boxes: the default page, the
# over-limit warning with Advanced open (busy), and the paste box with its
# preview (paste).
$MEASURED = [ordered]@{
  default = $BOX_NAMES
  busy = $BOX_NAMES + @("customWarning", "keepFits", "skipped", "pauseRow", "pauseInput")
  paste = @($BOX_NAMES | Where-Object { $_ -notin @("pasteList", "importFile") }) + @("pasteBox", "preview")
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int]($fac * 100)
  # Today's pictures (proof-kit's Today-Pictures), taken at 100, 125 and
  # 150 percent (today-baseline.ps1 passes --words at every scale): a
  # missing folder or geometry, or a capture-failed.txt, fails the look
  # check and every box check with the reason, at every scale.
  $boxChecks = @(foreach ($scene in $MEASURED.Keys) { , @("words-boxes-$scene-$pct", "Every measured box of the $scene scene within one device pixel of today's, at $pct%") })
  $todayDir = Today-Pictures "words" $pct @("words-look-$pct", "The Words page beside today's, at $pct%") $boxChecks -pkAllScales
  if (-not $todayDir) { return }
  $geoFile = Join-Path $todayDir "geometry.json"
  $tg = if (Test-Path $geoFile) { Get-Content -Raw $geoFile | ConvertFrom-Json } else { $null }
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
  Request "size $Width $Height"
  Request "badge off"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 600
  Request "page Words"
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $toPx = { param($b) if (-not $b) { return $null }; @([int][math]::Floor($b[0] * $fac), [int][math]::Floor($b[1] * $fac), [int][math]::Ceiling($b[2] * $fac), [int][math]::Ceiling($b[3] * $fac)) }
  $pairs = New-Object System.Collections.ArrayList
  $boxResults = [ordered]@{}
  foreach ($theme in @("midnight", "daylight")) {
    Request "theme $theme"
    foreach ($scene in $LOOK_SCENES) {
      Request "words scene $scene"
      [void](Bring-Front $h)
      # Pictured once the scene is on screen (a scene not shown in time is
      # a failed look), with the pointer away from everything.
      $shown = Waited "the $scene scene" { Scene-Shown $h $scene } 10
      Mouse-Away
      $nb = Shot-Client $h "look-$pct\native-$scene-$theme"
      $tf = Join-Path $todayDir "$scene-$theme.png"
      $pair = [ordered]@{ scene = $scene; theme = $theme; scale = $pct; shown = $shown; native = @($nb.Width, $nb.Height) }
      if (Test-Path $tf) {
        $tb = [Drawing.Bitmap]::FromFile($tf)
        $pair.today = @($tb.Width, $tb.Height)
        $tw = $tb.Width; $th = $tb.Height
        $regions = [ordered]@{
          whole = @(0, 0, $tw, $th)
          page = @([int][math]::Round(190 * $fac), [int][math]::Round(32 * $fac), ($tw - [int][math]::Round(190 * $fac)), ($th - [int][math]::Round(32 * $fac)))
        }
        $g = if ($tg) { $tg.$scene } else { $null }
        if ($g) { foreach ($k in @("customCard", "fillerCard", "replacementsCard", "list", "preview", "dialog")) { if ($g.$k) { $regions[$k] = & $toPx $g.$k } } }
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
      # Box by box (Midnight, the measured scenes): the native page's exact
      # boxes as Slint lays them out in the shell's own font at this scale
      # and size, beside today's CSS boxes, in device pixels.
      if ($theme -eq "midnight" -and $MEASURED.Contains($scene) -and $g) {
        $nf = Join-Path $NativeGeometry "$scene-geometry-$pct.json"
        if ($NativeGeometry -and (Test-Path $nf)) {
          $ng = Get-Content -Raw $nf | ConvertFrom-Json
          $eb = [ordered]@{}; $eworst = 0.0; $ewhich = ""; $emissing = @()
          $pairsOf = [ordered]@{}
          foreach ($k in $MEASURED[$scene]) { $pairsOf[$k] = @($ng.$k, $g.$k) }
          $pairsOf.firstRow = @($(if ($ng.rows) { $ng.rows[0] }), $(if ($g.rows) { $g.rows[0] }))
          foreach ($k in $pairsOf.Keys) {
            $n0 = $pairsOf[$k][0]; $t = $pairsOf[$k][1]
            if (-not $n0 -or -not $t) { $emissing += $k; continue }
            $n = @(($n0[0] * $fac), ($n0[1] * $fac), (($n0[0] + $n0[2]) * $fac), (($n0[1] + $n0[3]) * $fac))
            $d = @(($t[0] * $fac), ($t[1] * $fac), (($t[0] + $t[2]) * $fac), (($t[1] + $t[3]) * $fac))
            $apart = @(0..3 | ForEach-Object { [math]::Round($n[$_] - $d[$_], 2) })
            # The Advanced summary is as wide as its 650-weight text
            # (`width: fit-content`), which today's draws narrower as the
            # scale grows (75.2, 74.1, 73.5 CSS px at 100, 125, 150 percent;
            # the native text keeps one width): its right edge is the text's
            # measure, reported and not compared, as History's search input.
            $edges = if ($k -eq "advancedSummary") { @(0, 1, 3) } else { @(0, 1, 2, 3) }
            foreach ($i in $edges) { if ([math]::Abs($apart[$i]) -gt $eworst) { $eworst = [math]::Abs($apart[$i]); $ewhich = $k } }
            $eb[$k] = [ordered]@{ native = @($n | ForEach-Object { [math]::Round($_, 2) }); today = @($d | ForEach-Object { [math]::Round($_, 2) }); apart = $apart; compared = $edges }
          }
          $boxResults[$scene] = [ordered]@{ worstDevicePx = $eworst; worstBox = $ewhich; unmeasured = $emissing; parts = $eb }
        } else { Note "no native geometry at $nf" }
      }
      $nb.Dispose()
      [void]$pairs.Add($pair)
      Log ("look $pct% $scene ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 6))
    }
  }
  $report.look["words$pct"] = $pairs
  $missing = @($pairs | Where-Object { $_.missing })
  $unshown = @($pairs | Where-Object { -not $_.shown } | ForEach-Object { "$($_.scene) $($_.theme)" })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  # The verdict is that all ten pairs were pictured, each native scene on
  # screen; the shares of differing pixels are reported for review and not
  # judged (fonts are hinted differently, so no share is a fault by itself:
  # the box checks below judge the layout).
  Check "L" "words-look-$pct" "The Words page beside today's, at $pct%" (Verdict ($missing.Count -eq 0 -and $unshown.Count -eq 0 -and $pairs.Count -eq 10)) "$($pairs.Count) of 10 pairs pictured; scenes not shown in time: $(if ($unshown.Count) { $unshown -join ', ' } else { 'none' }); report only, not judged: share of pixels more than 24 of 255 apart in a channel, per region: $said"
  $report.look["boxes$pct"] = $boxResults
  # One check per measured scene; a scene with no boxes fails.
  foreach ($scene in $MEASURED.Keys) {
    $sceneBoxes = $boxResults[$scene]
    # The scene's named boxes and its first replacement row.
    $expected = $MEASURED[$scene].Count + 1
    $compared = if ($sceneBoxes) { @($sceneBoxes.parts.Keys).Count } else { 0 }
    $boxSaid = if ($sceneBoxes) { (@($sceneBoxes.parts.Keys) | ForEach-Object { "$_ $($sceneBoxes.parts[$_].apart -join '/')" }) -join "; " } else { "no boxes measured" }
    Check "L" "words-boxes-$scene-$pct" "Every measured box of the $scene scene within one device pixel of today's, at $pct%" (Verdict ($sceneBoxes -and $compared -eq $expected -and $sceneBoxes.unmeasured.Count -eq 0 -and $sceneBoxes.worstDevicePx -le 1.05)) "compared $compared of $expected boxes; worst edge $(if ($sceneBoxes) { "$($sceneBoxes.worstDevicePx) device px ($($sceneBoxes.worstBox))" }); per box, left/top/right/bottom apart in device px: $boxSaid$(if ($sceneBoxes -and $sceneBoxes.unmeasured.Count) { '; not measured: ' + ($sceneBoxes.unmeasured -join ', ') })"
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
