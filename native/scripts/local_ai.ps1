# The Stage 4 proofs of the native Local AI page (docs/PARITY.md "Local AI,
# behavior by behavior"), on a hosted Windows runner: the release exe's real
# window driven with real keys and mouse (SendInput) and read back through
# UI Automation and the screen.
#
# Every proof runs on the fixture Local AI engine (`--frame-proof`,
# pages::local_ai::fixtures): invented settings kept in memory, an invented
# model server, every call it hears written to local-ai-calls.txt with an
# address by its scheme, host and length and a prompt or an instruction by
# its length only. Nothing reaches a real local AI server or the network.
#
#   H  the page as today's: its cards, rows, fields and buttons with
#      today's names and the fixture's values; the switch by Space and the
#      amber notes while off; a field saved when Tab leaves it, never while
#      typing; Test connection by Enter (Connected, the models) and with
#      the server down (Not running); a slow server (Checking..., the window
#      answering, a save going through meanwhile); Transform selection by
#      Ctrl+Enter and its refusal; a refused save putting the old value
#      back with the error line, and Refresh by keyboard; each More link,
#      by mouse and by keyboard, giving way and leaving the other;
#   K  every control named, and Tab and Shift+Tab through the page in
#      today's order, each stop in view;
#   M  memory with Local AI open, after reopening it five times, on another
#      page and with the window closed;
#   P  an address with a user name and an invented password, a prompt and
#      an instruction typed: none of them in any file, tree or log of the
#      run, and the shell opened no connection to a model server.
#
# What a screen reader is told when the error line or a transform's refusal
# appears (live regions) is proven headless (tests/local_ai.rs).
#
# With -Look it draws the page in each scene today's page is pictured in
# (-Today\local_ai, from native/gallery/web/frame-capture.mjs --local-ai)
# in Midnight and Daylight instead, beside today's, and compares every box
# named in gallery/web/local_ai-scenes.mjs (BOXES) with the native page's
# (tests/local_ai_pictures.rs with SCRIBE_LOCAL_AI_PICTURES and
# SCRIBE_LOCAL_AI_FONT=system): each within one device pixel, as many as
# the table counts for the scene, a missing or zero count failing; a
# picture taken while the window was still changing fails.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\local_ai.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out local_ai-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence), pictures, accessibility trees and the shell's logs. Exits 1
# when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "local_ai-out",
  [switch]$Look,
  [string]$Today = "",
  [string]$Scale = "1",
  [int]$Width = 1120,
  [int]$Height = 760,
  # With -Look: the native page's exact boxes (tests/local_ai_pictures.rs
  # with SCRIBE_LOCAL_AI_PICTURES and SCRIBE_LOCAL_AI_FONT=system).
  [string]$NativeGeometry = "",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "local_ai.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-local-ai-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "local_ai.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
# Named as a screen reader names them (tests/local_ai.rs checks the same).
$LA_CARDS = @("Local AI server", "What it powers", "Transform selection")
$LA_SWITCH = "Use local AI"
$LA_ADDRESS = "Local AI server address"
$LA_MODEL = "Local AI model"
$LA_PROMPT = "Notes analysis prompt"
$LA_INSTRUCTION = "Transform instruction"
$LA_TEST = "Test connection"
$LA_TRANSFORM = "Transform selection"
$LA_MORE_ON = "More about Use local AI"
$LA_MORE_ADDRESS = "More about Server address"
$LA_BLOCKED = "Not used while Use local AI is off."
# The fixture's stored settings and server (fixtures::app_settings, MODELS).
$LA_FIXTURE_ADDRESS = "http://127.0.0.1:1234/v1"
$LA_FIXTURE_MODEL = "gemma-3-4b-it"
$LA_MODELS = @("gemma-3-4b-it", "qwen2.5-7b-instruct")
$LA_REFUSAL = "notesAnalysisEndpoint must be an http(s) URL when notes analysis is enabled."
$LA_TRANSFORM_REFUSAL = "No text was selected. Highlight some text in the other app first, then transform it."
# Today's Tab order through the page: each More link before its control
# (it is in the row's words), the switch, the fields, Test connection and
# the instruction; its button is off (and passed by) while the instruction
# is empty, as today's disabled button is.
$LA_TAB_ORDER = @($LA_MORE_ON, $LA_SWITCH, $LA_MORE_ADDRESS, $LA_ADDRESS, $LA_MODEL, $LA_PROMPT, $LA_TEST, $LA_INSTRUCTION)
# Invented private words, typed into the page and never to be written to
# a file: a password in the address, a prompt's and an instruction's words.
$LA_SECRET = "invented-secret-" + [guid]::NewGuid().ToString("N").Substring(0, 8)
$LA_SECRET_ADDRESS = "http://ada:$LA_SECRET@127.0.0.1:1234/v1"
$LA_PROMPT_MARK = "proof prompt " + [guid]::NewGuid().ToString("N").Substring(0, 8)
$LA_INSTRUCTION_MARK = "proof instruction " + [guid]::NewGuid().ToString("N").Substring(0, 8)
$LA_PRIVATE = @($LA_SECRET, $LA_PROMPT_MARK, $LA_INSTRUCTION_MARK)
# The memory ceilings, in MB of private working set, as Home's.
$LA_MEMORY_OPEN_MB = 20
$LA_MEMORY_CLOSED_MB = 8
$LA_MEMORY_GROWTH_MB = 2

function Calls { $f = Join-Path $script:dataDir "local-ai-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Call-Count([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
function Like-Count([string]$pattern) { @(Calls | Where-Object { $_ -like $pattern }).Count }
# Whether the calls like `$pattern` reach `$count` within 10 s, then stay
# there exactly (one more second, no more come).
function Heard-Exactly([string]$pattern, [int]$count) {
  try { [void](Wait-Until "the engine to hear '$pattern' $count times" { (Like-Count $pattern) -ge $count } 10) } catch { return $false }
  Start-Sleep -Seconds 1
  (Like-Count $pattern) -eq $count
}
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Field($h, [string]$name) { Find-El $h $name "Edit" }
function Value-Of($e) { "$((Describe $e).value)" }
function Enabled($e) { [bool]($e -and $e.Current.IsEnabled) }
# Anything so named but a group (a row and its control share a name).
function Named($h, [string]$name) {
  foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -eq $name -and (Type-Name $e) -ne "Group") { return $e } } catch {} }
  $null
}
function Shows($h, [string]$name) { [bool](Named $h $name) }
function Switch-El($h) {
  foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -eq $LA_SWITCH -and (Type-Name $e) -in @("Button", "CheckBox")) { return $e } } catch {} }
  $null
}
function Is-On($e) {
  $p = $null
  if ($e -and $e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { return $p.Current.ToggleState -eq [Windows.Automation.ToggleState]::On }
  $null
}
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
function Within-Page($h, [string]$name) { try { [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10); $true } catch { $false } }
function Page-Shown($h) { [void](Wait-Shown $h { param($w) [bool](Find-El $w $LA_CARDS[0] "Group") } "the Local AI server card" 15) }
# A field's text replaced by typing: focus it by a click, select all, type.
function Retype($h, [string]$name, [string]$text) {
  Click-El (Field $h $name)
  Press A @("Ctrl")
  Type-Keys $text
}
# Whether a name holds a private word.
function Is-Private([string]$text) { foreach ($bit in $LA_PRIVATE) { if ($text -and $text.Contains($bit)) { return $true } }; $false }
# The accessibility tree with every field's value left out and a private
# word in a name replaced by its length.
function LA-Tree($h, $name) {
  $lines = foreach ($e in (All-Els $h)) {
    $d = Describe $e
    $n = if (Is-Private $d.name) { "(private words, $($d.name.Length) characters)" } else { $d.name }
    "{0} | '{1}' | said as: {2} | focusable: {3} | control view: {4} | {5}" -f $d.type, $n, $d.said, $d.focusable, $d.control, ($d.rect -join ",")
  }
  Set-Content (Join-Path $out "tree-$name.txt") $lines -Encoding utf8
}
function In-Client($rect, $client) { $rect[0] -ge $client.x - 1 -and $rect[1] -ge $client.y - 1 -and ($rect[0] + $rect[2]) -le ($client.x + $client.w + 1) -and ($rect[1] + $rect[3]) -le ($client.y + $client.h + 1) }
# The shell's TCP connections to anything but itself (a real engine would
# connect to the model server's port).
$script:laConnections = $null
function Connections {
  @(Get-NetTCPConnection -OwningProcess $script:proc.Id -ErrorAction SilentlyContinue | Where-Object { $_.RemotePort -ne 0 } | ForEach-Object { "$($_.RemoteAddress):$($_.RemotePort) $($_.State)" })
}

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "local-ai"
  $h = Wait-Window; Start-Sleep -Seconds 3
  Request "size 1120 760"
  [void](Bring-Front $h)
  Open-Page $h "Local AI"
  Page-Shown $h
  Mouse-Away

  Try-Check "H" "page" "The cards, rows, fields and buttons with today's names and the fixture's values" {
    LA-Tree $h "local-ai"
    Shot-Client $h "local-ai" | ForEach-Object { $_.Dispose() }
    $missing = @()
    foreach ($n in $LA_CARDS) { if (-not (Find-El $h $n "Group")) { $missing += "card $n" } }
    foreach ($n in @($LA_ADDRESS, $LA_MODEL, $LA_PROMPT, $LA_INSTRUCTION)) { if (-not (Field $h $n)) { $missing += "field $n" } }
    foreach ($n in @($LA_TEST, $LA_TRANSFORM, $LA_MORE_ON, $LA_MORE_ADDRESS)) { if (-not (Btn $h $n)) { $missing += "button $n" } }
    $switch = Switch-El $h
    Check-All "page" "The cards, rows, fields and buttons with today's names and the fixture's values" ([ordered]@{
      "every card, field and button named as today's" = @(($missing.Count -eq 0), $(if ($missing.Count) { "missing: " + ($missing -join "; ") } else { "3 cards, 4 fields, 4 buttons" }))
      "the Use local AI switch is on" = @(((Is-On $switch) -eq $true), "$(Is-On $switch)")
      "the address field shows the stored address" = ((Value-Of (Field $h $LA_ADDRESS)) -eq $LA_FIXTURE_ADDRESS)
      "the model field shows the stored model" = ((Value-Of (Field $h $LA_MODEL)) -eq $LA_FIXTURE_MODEL)
      "the prompt field shows the stored prompt" = ((Value-Of (Field $h $LA_PROMPT)).StartsWith("Summarize this dictated note"))
      "no amber note while on" = (-not (Shows $h $LA_BLOCKED))
      "the page read the settings once" = @(((Call-Count "settings") -eq 1), "$(Call-Count 'settings') reads")
      "nothing tested yet" = @(((Like-Count "status *") -eq 0), "$(Like-Count 'status *') probes")
    })
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "Group", "Hyperlink") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check-All "names" "Every control has a name a screen reader reads" ([ordered]@{
      "no control without a name" = @(($nameless.Count -eq 0), $(if ($nameless.Count) { $nameless -join "; " } else { "none nameless" }))
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in today's order after the top bar, each in view, then leaves the page; Shift+Tab goes back" {
    $client = Client $h
    [void](Tab-To $h $LA_TAB_ORDER[0])
    Press Tab @("Shift"); $before = Focused; Press Tab
    $names = New-Object System.Collections.ArrayList; $stops = New-Object System.Collections.ArrayList
    $outOfView = New-Object System.Collections.ArrayList
    $f = Focused
    for ($i = 0; $i -le $LA_TAB_ORDER.Count; $i++) {
      if ($i -gt 0) { Press Tab; $f = Focused }
      [void]$names.Add($f.name); [void]$stops.Add((Short $f))
      if ($i -lt $LA_TAB_ORDER.Count -and -not (In-Client $f.rect $client)) { [void]$outOfView.Add("$(Short $f) at $($f.rect -join ',')") }
    }
    $back = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt $LA_TAB_ORDER.Count; $i++) { Press Tab @("Shift"); [void]$back.Add((Focused).name) }
    $want = $LA_TAB_ORDER + @("Minimize")
    $backWant = @($LA_TAB_ORDER); [array]::Reverse($backWant)
    Set-Content (Join-Path $out "tab-stops.txt") (@("before: $(Short $before)") + @($stops) + @("back:") + @($back)) -Encoding utf8
    # Nothing was saved by walking through: a field left unchanged saves
    # nothing.
    Check-All "tab-order" "Tab reaches every control in today's order after the top bar, each in view, then leaves the page; Shift+Tab goes back" ([ordered]@{
      "the stop before the page is the top bar's Start" = @(($before.name -eq "Start"), (Short $before))
      "Tab goes through the page in today's order, then to the title bar's Minimize" = @(((@($names) -join "|") -eq ($want -join "|")), (@($stops) -join " > "))
      "Shift+Tab goes back through the same stops" = @(((@($back) -join "|") -eq ($backWant -join "|")), (@($back) -join " > "))
      "every stop in view when focused" = @(($outOfView.Count -eq 0), $(if ($outOfView.Count) { $outOfView -join "; " } else { "all in view" }))
      "walking through saved nothing" = @(((Like-Count "patch *") -eq 0), "$(Like-Count 'patch *') saves")
    }) "" "K"
  }

  Try-Check "H" "switch" "Space on the switch turns Local AI off (the amber notes, no Transform selection card) and on again, one save each" {
    [void](Tab-To $h $LA_SWITCH)
    $offs = Call-Count "patch notesAnalysisEnabled=false"; $ons = Call-Count "patch notesAnalysisEnabled=true"
    Press Space
    $savedOff = Heard-Exactly "patch notesAnalysisEnabled=false" ($offs + 1)
    $amber = Wait-Shown $h { param($w) [bool](Shows $w $LA_BLOCKED) } "the amber note"
    $switchOff = (Is-On (Switch-El $h)) -eq $false
    $cardGone = Wait-Shown $h { param($w) [bool](-not (Field $w $LA_INSTRUCTION)) } "the Transform selection card to go"
    Shot-Client $h "local-ai-off" | ForEach-Object { $_.Dispose() }
    $focus = Focused
    Press Space
    $savedOn = Heard-Exactly "patch notesAnalysisEnabled=true" ($ons + 1)
    $amberGone = Wait-Shown $h { param($w) [bool](-not (Shows $w $LA_BLOCKED)) } "the amber note to go"
    $cardBack = Wait-Shown $h { param($w) [bool](Field $w $LA_INSTRUCTION) } "the Transform selection card"
    Check-All "switch" "Space on the switch turns Local AI off (the amber notes, no Transform selection card) and on again, one save each" ([ordered]@{
      "Space saved Local AI off, once" = @($savedOff, "$(Call-Count 'patch notesAnalysisEnabled=false') of $($offs + 1)")
      "the switch reads off" = $switchOff
      "the stacked rows say '$LA_BLOCKED'" = $amber
      "the Transform selection card went" = $cardGone
      "the focus stayed on the switch" = @(($focus.name -eq $LA_SWITCH), (Short $focus))
      "Space again saved it on, once" = @($savedOn, "$(Call-Count 'patch notesAnalysisEnabled=true') of $($ons + 1)")
      "the amber notes went" = $amberGone
      "the Transform selection card came back" = $cardBack
    })
  }

  Try-Check "H" "fields" "A field is saved when Tab leaves it, never while typing: the model by its name, the prompt by its length" {
    [void](Tab-To $h $LA_MODEL)
    $saves = Like-Count "patch *"
    Press End; Type-Keys "-q4"
    $whileTyping = Like-Count "patch *"
    Press Tab
    $model = Heard-Exactly "patch notesAnalysisModel=gemma-3-4b-it-q4" 1
    $shown = (Value-Of (Field $h $LA_MODEL)) -eq "gemma-3-4b-it-q4"
    $focus = Focused
    $promptBefore = Value-Of (Field $h $LA_PROMPT)
    $promptLength = $promptBefore.Length + 1 + $LA_PROMPT_MARK.Length
    Press End @("Ctrl"); Type-Keys " $LA_PROMPT_MARK"
    $promptWhileTyping = Like-Count "patch notesAnalysisPrompt *"
    Press Tab
    $prompt = Heard-Exactly "patch notesAnalysisPrompt ($promptLength characters)" 1
    $saved = Like-Count "patch *"
    # The prompt is put back before any picture is taken: pictures are
    # uploaded, and the privacy check reads text files only. Tab leaves it
    # for Test connection, where the next check starts.
    Retype $h $LA_PROMPT $promptBefore
    Press Tab
    $back = (Value-Of (Field $h $LA_PROMPT)) -eq $promptBefore
    $backSaved = Heard-Exactly "patch notesAnalysisPrompt ($($promptBefore.Length) characters)" 1
    Check-All "fields" "A field is saved when Tab leaves it, never while typing: the model by its name, the prompt by its length" ([ordered]@{
      "nothing saved while typing the model" = @(($whileTyping -eq $saves), "$whileTyping saves, $saves before")
      "Tab out of the model saved it, once" = $model
      "the field shows the saved model" = $shown
      "Tab went on to the prompt" = @(($focus.name -eq $LA_PROMPT), (Short $focus))
      "nothing saved while typing the prompt" = @(($promptWhileTyping -eq 0), "$promptWhileTyping")
      "Tab out of the prompt saved it, once, written by its length only" = @($prompt, "$promptLength characters")
      "two saves in all" = @(($saved -eq $saves + 2), "$saved of $($saves + 2)")
      "the prompt was put back and saved before any picture was taken" = @(($back -and $backSaved), "$($promptBefore.Length) characters")
    })
  }

  Try-Check "H" "test-connection" "Test connection by Enter: Connected and the server's models; with the server down, Not running" {
    $focus = Focused
    $probes = Like-Count "status *"
    Press Enter
    $asked = Heard-Exactly "status http://127.0.0.1:1234 (24 characters)" ($probes + 1)
    $connected = Wait-Shown $h { param($w) [bool](Shows $w "Connected") } "Connected"
    $models = @($LA_MODELS | Where-Object { Shows $h $_ }).Count
    $setTo = Shows $h "Available models (set to `"gemma-3-4b-it-q4`"):"
    Shot-Client $h "local-ai-connected" | ForEach-Object { $_.Dispose() }
    Request "local-ai-server down"
    if ((Focused).name -ne $LA_TEST) { [void](Tab-To $h $LA_TEST) }
    Press Enter
    $askedAgain = Heard-Exactly "status *" ($probes + 2)
    $down = Wait-Shown $h { param($w) [bool](Shows $w "Not running") } "Not running"
    $why = Shows $h "No local AI server answered at"
    $connectedGone = -not (Shows $h "Connected")
    Shot-Client $h "local-ai-down" | ForEach-Object { $_.Dispose() }
    Request "local-ai-server models"
    Check-All "test-connection" "Test connection by Enter: Connected and the server's models; with the server down, Not running" ([ordered]@{
      "the focus was on Test connection, after the prompt" = @(($focus.name -eq $LA_TEST), (Short $focus))
      "Enter asked the server once, at the stored address" = $asked
      "the page says Connected" = $connected
      "both of the server's models are listed" = @(($models -eq 2), "$models of 2")
      "the line says which model is set" = $setTo
      "Enter again asked once more" = $askedAgain
      "with the server down the page says Not running" = $down
      "and why, with the address" = $why
      "Connected went" = $connectedGone
    })
  }

  Try-Check "H" "slow-server" "A slow server: Checking... waits disabled, the window keeps answering, a save goes through, then Connected" {
    $probes = Like-Count "status *"
    Request "local-ai-hold on"
    Click-El (Btn $h $LA_TEST); Mouse-Away
    $checking = Wait-Shown $h { param($w) [bool](Btn $w "Checking...") } "Checking..."
    $disabled = -not (Enabled (Btn $h "Checking..."))
    $connections = @(Connections)
    $slowest = 0; $hung = 0
    for ($i = 0; $i -lt 8; $i++) { $ms = [W]::Answers($h, 2000); if ($ms -lt 0) { $hung++ } elseif ($ms -gt $slowest) { $slowest = $ms }; Start-Sleep -Milliseconds 250 }
    Click-El (Btn $h "Checking..."); Mouse-Away
    Retype $h $LA_MODEL "slow-day"
    Press Tab
    $saved = Heard-Exactly "patch notesAnalysisModel=slow-day" 1
    $stillChecking = Shows $h "Checking..."
    Request "local-ai-hold off"
    $connected = Wait-Shown $h { param($w) [bool](Btn $w $LA_TEST) } "Test connection again"
    $connectedShown = Wait-Shown $h { param($w) [bool](Shows $w "Connected") } "Connected"
    $once = Heard-Exactly "status *" ($probes + 1)
    $script:laConnections = $connections
    Check-All "slow-server" "A slow server: Checking... waits disabled, the window keeps answering, a save goes through, then Connected" ([ordered]@{
      "the button says Checking..." = $checking
      "and is disabled" = $disabled
      "the window answered Windows every time" = @(($hung -eq 0), "8 asks, $hung not answered within 2 s, the slowest $slowest ms")
      "a save went through meanwhile, once" = $saved
      "the probe was still waiting then" = $stillChecking
      "Test connection came back once the server answered" = $connected
      "and the page says Connected" = $connectedShown
      "a click on Checking... asked nothing more" = @($once, "$(Like-Count 'status *') of $($probes + 1)")
    })
  }

  Try-Check "H" "transform" "Transform selection by Ctrl+Enter in the instruction, once, the instruction kept; a refusal shown in today's words" {
    [void](Tab-To $h $LA_INSTRUCTION)
    Type-Keys $LA_INSTRUCTION_MARK
    $transforms = Like-Count "transform *"
    Press Enter @("Ctrl")
    $length = $LA_INSTRUCTION_MARK.Length
    $ran = Heard-Exactly "transform ($length characters) at http://127.0.0.1:1234 (24 characters)" ($transforms + 1)
    $kept = (Value-Of (Field $h $LA_INSTRUCTION)) -eq $LA_INSTRUCTION_MARK
    Request "local-ai-transform-fail $LA_TRANSFORM_REFUSAL"
    Press Tab
    $focus = Focused
    Press Enter
    $again = Heard-Exactly "transform *" ($transforms + 2)
    $refused = Wait-Shown $h { param($w) [bool](Shows $w $LA_TRANSFORM_REFUSAL) } "the transform's refusal"
    Check-All "transform" "Transform selection by Ctrl+Enter in the instruction, once, the instruction kept; a refusal shown in today's words" ([ordered]@{
      "Ctrl+Enter ran the transform once, the instruction written by its length only" = $ran
      "Ctrl+Enter added no line; the instruction is kept" = $kept
      "Tab went on to the Transform selection button" = @(($focus.name -eq $LA_TRANSFORM), (Short $focus))
      "Enter on it ran it once more" = $again
      "the refusal is shown" = $refused
    })
  }

  Try-Check "H" "refused-save" "A refused save puts the old value back with today's error line; Refresh by keyboard reads again once; the line stays until the next save" {
    Request "local-ai-fail $LA_REFUSAL"
    $saves = Like-Count "patch *"
    Retype $h $LA_MODEL "refused-model"
    Press Tab
    $tried = Heard-Exactly "patch notesAnalysisModel=refused-model" 1
    $line = Wait-Shown $h { param($w) [bool](Shows $w $LA_REFUSAL) } "the error line"
    $back = Wait-Shown $h { param($w) [bool]((Value-Of (Field $w $LA_MODEL)) -eq "slow-day") } "the old model back"
    $reads = Call-Count "settings"
    [void](ShiftTab-To $h "Refresh")
    Press Enter
    $readAgain = Heard-Exactly "settings" ($reads + 1)
    # Today's Refresh reads again and leaves the line (`refresh` in App.tsx
    # does not clear `saveError`); the next save takes it away.
    $stays = Shows $h $LA_REFUSAL
    Retype $h $LA_MODEL "after-refresh"
    Press Tab
    $saved = Heard-Exactly "patch notesAnalysisModel=after-refresh" 1
    $gone = Wait-Shown $h { param($w) [bool](-not (Shows $w $LA_REFUSAL)) } "the error line to go"
    Check-All "refused-save" "A refused save puts the old value back with today's error line; Refresh by keyboard reads again once; the line stays until the next save" ([ordered]@{
      "the save was asked once" = @($tried, "$(Like-Count 'patch *') saves, $saves before")
      "the error line says the engine's words" = $line
      "the model field shows the stored model again" = $back
      "Enter on Refresh (reached by Shift+Tab) read the settings once" = @($readAgain, "$(Call-Count 'settings') of $($reads + 1)")
      "the error line stayed after Refresh, as today's" = $stays
      "the next save went through, once" = $saved
      "and took the error line away" = $gone
    })
  }

  Try-Check "H" "more" "Each More link gives way when pressed, by mouse and by keyboard, and leaves the other" {
    Click-El (Btn $h $LA_MORE_ADDRESS); Mouse-Away
    $addressGone = Wait-Shown $h { param($w) [bool](-not (Btn $w $LA_MORE_ADDRESS)) } "the address's More to go"
    $onStays = [bool](Btn $h $LA_MORE_ON)
    [void](ShiftTab-To $h $LA_MORE_ON)
    Press Enter
    $onGone = Wait-Shown $h { param($w) [bool](-not (Btn $w $LA_MORE_ON)) } "Use local AI's More to go"
    Check-All "more" "Each More link gives way when pressed, by mouse and by keyboard, and leaves the other" ([ordered]@{
      "a click on More about Server address took it away" = $addressGone
      "More about Use local AI stayed" = $onStays
      "Enter on More about Use local AI took it away" = $onGone
    }) "the words behind each are proven headless (tests/local_ai.rs): UI Automation does not carry a Slint description (native/README.md, lesson 3)"
  }

  Try-Check "P" "address" "An address with a user name and an invented password is saved and tested, and written by its scheme, host and length only" {
    $length = $LA_SECRET_ADDRESS.Length
    $saves = Like-Count "patch notesAnalysisEndpoint *"
    Retype $h $LA_ADDRESS $LA_SECRET_ADDRESS
    Press Tab
    $saved = Heard-Exactly "patch notesAnalysisEndpoint http://127.0.0.1:1234 ($length characters)" 1
    $probes = Like-Count "status *"
    [void](Tab-To $h $LA_TEST)
    Press Enter
    $tested = Heard-Exactly "status http://127.0.0.1:1234 ($length characters)" 1
    $connected = Wait-Shown $h { param($w) [bool](Shows $w "Connected") } "Connected"
    Retype $h $LA_ADDRESS $LA_FIXTURE_ADDRESS
    Press Tab
    $restored = Heard-Exactly "patch notesAnalysisEndpoint *" ($saves + 2)
    Mouse-Away
    Check-All "address" "An address with a user name and an invented password is saved and tested, and written by its scheme, host and length only" ([ordered]@{
      "the save was written by scheme, host and length" = $saved
      "Test connection was written the same way" = $tested
      "the page says Connected" = $connected
      "the stored address put back, one save more" = $restored
    }) "" "P"
  }
  Stop-Shell

  Try-Check "M" "memory" "Memory: Local AI open, after reopening it five times, on another page, the window closed" {
    Start-Shell "memory"
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    Open-Page $hm "Local AI"; Page-Shown $hm
    $m0 = Sample "Local AI open (fixture engine), first"
    Open-Page $hm "About"; Open-Page $hm "Local AI"; Page-Shown $hm
    Mouse-Away; Start-Sleep -Seconds 2
    $m1 = Sample "Local AI open (fixture engine), after About once"
    for ($i = 0; $i -lt 5; $i++) { Open-Page $hm "About"; Open-Page $hm "Local AI"; Page-Shown $hm }
    Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "Local AI open after five reopenings"
    Open-Page $hm "About"; Mouse-Away; Start-Sleep -Seconds 2
    $m3 = Sample "About open (Local AI left)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    $over = @($m0, $m1, $m2, $m3 | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $LA_MEMORY_OPEN_MB })
    $growth = if ($null -ne $m1.privateWorkingSetMb -and $null -ne $m2.privateWorkingSetMb) { [math]::Round($m2.privateWorkingSetMb - $m1.privateWorkingSetMb, 2) } else { $null }
    Check-All "memory" "Memory: Local AI open, after reopening it five times, on another page, the window closed" ([ordered]@{
      "at most $LA_MEMORY_OPEN_MB MB private working set with the window open" = @(($over.Count -eq 0), (($m0, $m1, $m2, $m3 | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB" }) -join "; "))
      "five reopenings added at most $LA_MEMORY_GROWTH_MB MB" = @(($null -ne $growth -and $growth -le $LA_MEMORY_GROWTH_MB), "$growth MB")
      "at most $LA_MEMORY_CLOSED_MB MB with the window closed" = @(($null -ne $m4.privateWorkingSetMb -and $m4.privateWorkingSetMb -le $LA_MEMORY_CLOSED_MB), "$($m4.privateWorkingSetMb) MB")
      "the window was gone after Close" = (-not $m4.windowExists)
    }) (($report.memory | ForEach-Object { "$($_.point): commit $($_.privateBytesMb) MB" }) -join "; ") "M"
  }
  Stop-Shell
}

# No file the run wrote (its log, trees, the shell's logs, the engine's
# journal) nor the report holds a private word; the shell opened no
# connection while a probe was waiting.
function Privacy-Check {
  Try-Check "P" "no-private-words" "No password, prompt or instruction typed in any evidence, tree, journal or log of the run; no connection to a model server" {
    $files = @(Get-ChildItem -Recurse -File $out -Include *.txt, *.log, *.json -ErrorAction SilentlyContinue)
    $journals = @(Get-ChildItem -Recurse -File $work -Include local-ai-calls.txt, *.log -ErrorAction SilentlyContinue)
    $holding = @(foreach ($file in ($files + $journals)) { $t = [IO.File]::ReadAllText($file.FullName); if (Is-Private $t) { $file.FullName.Replace($out, "<out>").Replace($work, "<work>") } })
    $inReport = Is-Private ($report | ConvertTo-Json -Depth 12)
    $journalRead = @($journals | Where-Object { $_.Name -eq "local-ai-calls.txt" }).Count
    $facts = [ordered]@{
      "no file of the run holds them" = @(($holding.Count -eq 0), "$(($files + $journals).Count) files read$(if ($holding.Count) { '; holding them: ' + ($holding -join ', ') })")
      "the engine's journal was among them" = @(($journalRead -ge 1), "$journalRead journals")
      "the report does not hold them" = (-not $inReport)
    }
    if ($null -ne $script:laConnections) {
      $facts["the shell had no connection open while Test connection waited"] = @((@($script:laConnections).Count -eq 0), "$(if (@($script:laConnections).Count) { @($script:laConnections) -join ', ' } else { 'none' }) (with the fixture engine only; the real engine's probe does connect, see tests/local_ai_engine.rs)")
    }
    Check-All "no-private-words" "No password, prompt or instruction typed in any evidence, tree, journal or log of the run; no connection to a model server" $facts "" "P"
  }
}

# ---- the look ------------------------------------------------------------------
# The scenes today's page is pictured in (gallery/web/local_ai-scenes.mjs
# SCENES, tests/local_ai_pictures.rs LOOK_SCENES).
$LOOK_SCENES = @("on", "off", "connected", "down")
# The page in a fixture scene: set before the page opens, which reads it;
# a tested scene's Test connection pressed through UI Automation (no
# pointer, no focus ring), and its answer waited for.
function Look-Scene($h, [string]$scene) {
  Request "page Home"
  Request "local-ai $scene"
  Request "page Local AI"
  Page-Shown $h
  $on = $scene -ne "off"
  [void](Wait-Shown $h { param($w) [bool]((Is-On (Switch-El $w)) -eq $on) } "the switch $(if ($on) { 'on' } else { 'off' })")
  if ($scene -in @("connected", "down")) {
    $e = Btn $h $LA_TEST
    if ($e) { $e.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
    $said = if ($scene -eq "connected") { "Connected" } else { "Not running" }
    [void](Wait-Shown $h { param($w) [bool](Shows $w $said) } $said)
  }
  Mouse-Away
}
# Waits until the window's picture stops changing: two grabs 150 ms apart
# the same to the pixel. A picture that never settles is noted and fails
# the look. True when it settled.
function LA-Still($h, [string]$what, [int]$seconds = 5) {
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
function To-Dict($o) {
  $d = [ordered]@{}
  if ($null -ne $o) { foreach ($p in $o.PSObject.Properties) { $d[$p.Name] = @($p.Value) } }
  $d
}
# The edges compared for a box whose size is a text's width (lesson 9):
# a right-aligned button, key or badge by its right, top and bottom; a
# left-aligned one by its left, top and bottom; a model pill after another
# by its top and bottom.
$LA_EDGES = @{
  "test" = @(1, 2, 3); "kbd" = @(1, 2, 3); "feature badge 0" = @(1, 2, 3); "feature badge 1" = @(1, 2, 3)
  "pill 0" = @(0, 1, 3); "pill 1" = @(0, 1, 3); "pill 2" = @(1, 3); "transform button" = @(0, 1, 3)
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int][math]::Round($fac * 100)
  $lookId = @("local-ai-look-$pct", "The Local AI page beside today's in every scene, at $pct%, each picture taken once the window had settled")
  $boxIds = @(foreach ($scene in $LOOK_SCENES) { , @("local-ai-boxes-$pct-$scene", "Every box of the $scene scene within one device pixel of today's, as many as local_ai-scenes.mjs counts, at $pct%") })
  $todayDir = Today-Pictures "local_ai" $pct $lookId $boxIds -pkAllScales
  if (-not $todayDir) { return }
  $tg = Get-Content -Raw (Join-Path $todayDir "geometry.json") | ConvertFrom-Json
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
  Request "size $Width $Height"
  Request "badge off"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 600
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $pairs = New-Object System.Collections.ArrayList
  foreach ($theme in @("midnight", "daylight")) {
    Request "theme $theme"
    foreach ($scene in $LOOK_SCENES) {
      Look-Scene $h $scene
      [void](Bring-Front $h); Mouse-Away
      $settled = LA-Still $h "the $scene scene in $theme"
      $nb = Shot-Client $h "look-$pct\native-$scene-$theme"
      $tf = Join-Path $todayDir "$scene-$theme.png"
      $pair = [ordered]@{ scene = $scene; theme = $theme; scale = $pct; settled = $settled; native = @($nb.Width, $nb.Height) }
      if (Test-Path $tf) {
        $tb = [Drawing.Bitmap]::FromFile($tf)
        $pair.today = @($tb.Width, $tb.Height)
        $tw = $tb.Width; $th = $tb.Height
        $regions = [ordered]@{
          whole = @(0, 0, $tw, $th)
          page = @([int][math]::Round(190 * $fac), [int][math]::Round(32 * $fac), ($tw - [int][math]::Round(190 * $fac)), ($th - [int][math]::Round(32 * $fac)))
        }
        $pair.differing = [ordered]@{}
        foreach ($k in $regions.Keys) {
          $r = $regions[$k]
          $d = [Px]::Diff($tb, $nb, $r[0], $r[1], $r[2], $r[3], 24).Split(",")
          $pair.differing[$k] = [ordered]@{ pixels = [int]$d[0]; of = [int]$d[1]; percent = if ([int]$d[1]) { [math]::Round(100.0 * [int]$d[0] / [int]$d[1], 2) } else { 0 }; maxChannelDelta = [int]$d[2] }
        }
        [Px]::SideBySide($tb, $nb, 24, (Join-Path $dir "pair-$scene-$theme.png"))
        Copy-Item $tf (Join-Path $dir "today-$scene-$theme.png")
        $tb.Dispose()
      } else { $pair.missing = "no picture of today's $scene in $theme" }
      $nb.Dispose()
      [void]$pairs.Add($pair)
      Log ("look $pct% $scene ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 6))
    }
  }
  $report.look["local_ai$pct"] = $pairs
  $missing = @($pairs | Where-Object { $_.missing })
  $unsettled = @($pairs | Where-Object { -not $_.settled })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  Check-All $lookId[0] $lookId[1] ([ordered]@{
    "every scene pictured on both sides" = @(($missing.Count -eq 0 -and $pairs.Count -eq 2 * $LOOK_SCENES.Count), "$($pairs.Count) of $(2 * $LOOK_SCENES.Count) pairs, side by side under look-$pct$(if ($missing.Count) { '; ' + (($missing | ForEach-Object { $_.missing }) -join ', ') })")
    "every picture taken once the window had settled" = @(($unsettled.Count -eq 0), $(if ($unsettled.Count) { "not settled: " + (($unsettled | ForEach-Object { "$($_.scene) $($_.theme)" }) -join ", ") } else { "all settled" }))
  }) "share of pixels more than 24 of 255 apart in a channel, per region, report-only (Chromium's and Slint's text antialiasing differ on every glyph, so a share measures the fonts more than the layout, which the boxes hold to one device pixel): $said" "L"

  # Box by box, each scene in Midnight: the native boxes as Slint lays the
  # page out in the shell's own font at this scale and size
  # (tests/local_ai_pictures.rs, SCRIBE_LOCAL_AI_FONT=system), today's from
  # its CSS boxes, both in device pixels; how many from the table.
  $worst = [ordered]@{}
  foreach ($scene in $LOOK_SCENES) {
    $id = "local-ai-boxes-$pct-$scene"; $title = "Every box of the $scene scene within one device pixel of today's, as many as local_ai-scenes.mjs counts, at $pct%"
    $g = $tg.$scene
    $expected = if ($g -and $g.expected) { [int]$g.expected } else { 0 }
    if ($expected -lt 1) {
      Check-All $id $title ([ordered]@{ "today's geometry gives this scene a box count from local_ai-scenes.mjs" = @($false, "count: '$($g.expected)'") }) "" "L"
      continue
    }
    $nf = Join-Path $NativeGeometry "$scene-geometry-$pct.json"
    if (-not $NativeGeometry -or -not (Test-Path $nf)) {
      Check-All $id $title ([ordered]@{ "the native page's boxes were written (tests/local_ai_pictures.rs)" = @($false, "no $nf") }) "" "L"
      continue
    }
    $native = To-Dict (Get-Content -Raw $nf | ConvertFrom-Json)
    $todayBoxes = To-Dict $g.boxes
    $result = Compare-Boxes $native $todayBoxes $fac $Height $LA_EDGES
    $report.look["boxes-$scene-$pct"] = $result
    $worst[$scene] = "$($result.worstDevicePx) ($($result.worstBox))"
    Box-Check $id $title $result $expected
  }
  $report.look["worst-$pct"] = $worst
  Log "worst box per scene at ${pct}%: $(($worst.Keys | ForEach-Object { "${_}: $($worst[$_])" }) -join '; ')"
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
  if (-not $Look) { try { Privacy-Check } catch { Note "the privacy check could not run: $($_.Exception.Message)" } }
  Save-Report
}

$failed = @($report.checks | Where-Object { $_.result -eq "fail" })
$notRun = @($report.checks | Where-Object { $_.result -eq "not-run" })
Log "$($report.checks.Count) checks: $(@($report.checks | Where-Object { $_.result -eq 'pass' }).Count) passed, $($failed.Count) failed, $($notRun.Count) not run"
foreach ($f in $failed) { Log "FAILED $($f.proof) $($f.id): $($f.evidence)" }
if ($report.stopped) { Log "the run stopped early: $($report.stopped)"; if (-not $ReportOnly) { exit 1 } }
if ($failed.Count -and -not $ReportOnly) { exit 1 }
exit 0
