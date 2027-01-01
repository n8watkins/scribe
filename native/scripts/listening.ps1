# The proofs of the native Listening page and its setup (docs/ROADMAP.md,
# "All-day listening"), on a hosted Windows runner: the release exe's real
# window on the fixture engine (`--frame-proof`: no microphone opened,
# nothing real saved or deleted, every command it hears written to
# listening-calls.txt). Driven with real keys and mouse
# (SendInput) and read back through UI Automation and the screen.
#
#   H  its place in the sidebar; every setting by mouse or
#      keyboard; what erases something asks first, on Cancel; the setup's
#      four steps, nothing going on before everyone agrees; leaving halfway
#      stores nothing and closes the microphone; calls are asked about without
#      any of it, once they are turned on; what a room test that went
#      wrong says; the Timeline's button opens the setup;
#   K  every control named, on the page and in each step, and the Tab order
#      there and back;
#   P  the words of the room test in no log and no journal of the run;
#   M  memory: the page open, reopened five times, left, and the window
#      closed.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\listening.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out listening-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "listening-out",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "listening.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-listening-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Timeline", "Stats", "Transcribe a file", "Dictation", "Words", "Microphone", "Listening", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
$LOG_NAME = "listening.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
# Named as a screen reader names them (tests/listening.rs checks the same).
$LS_ON = "Listen all day"
$LS_START = "Start listening when Scribe starts"
$LS_AWAY = "When I'm not using the PC"
$LS_MARK = "Show the listening mark"
$LS_SOUND = "Sound when the microphone opens"
$LS_AUDIO = "Save audio"
$LS_KEEP = "Keep text and audio"
$LS_HISTORY = "When I delete in History"
$LS_DELETE = "Delete all"
$LS_CALLS = "Ask to record calls"
$LS_AGREE = "Everyone I record will know and agree first"
$LS_STEPS = @("Listen all day, step 1 of 4", "Other people, step 2 of 4", "What is kept, step 3 of 4", "Room test, step 4 of 4")
$LS_SAY = "Listening. Say a sentence."
$LS_HEARD = "The kettle is on and the window is still open."
$LS_TAB_ORDER = @($LS_ON, $LS_START, "Microphone", $LS_AWAY, $LS_MARK, $LS_SOUND, $LS_AUDIO, $LS_KEEP, $LS_HISTORY, $LS_DELETE, $LS_CALLS)
# The memory ceilings, in MB of private working set, as the Timeline's.
$LS_MEMORY_OPEN_MB = 20
$LS_MEMORY_CLOSED_MB = 8
$LS_MEMORY_GROWTH_MB = 2

function Calls { $f = Join-Path $script:dataDir "listening-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Call-Count([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
# What changes or deletes something, or opens a microphone.
function Acts { @(Calls | Where-Object { $_ -notin @("settings", "microphones") }) }
# Whether `$call` is heard `$count` times within 10 s, and no more often a
# second later.
function Heard-Exactly([string]$call, [int]$count) {
  try { [void](Wait-Until "the engine to hear '$call' $count times" { (Call-Count $call) -ge $count } 10) } catch { return $false }
  Start-Sleep -Seconds 1
  (Call-Count $call) -eq $count
}
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Says($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Has-Group($h, [string]$name) { [bool](Find-El $h $name "Group") }
function Usable($e) { [bool]($e -and $e.Current.IsEnabled) }
# The last element named `$name` that is not plain text, a group or a
# sidebar entry: a switch or a check box, whose control type is whatever UI
# Automation makes of it. The last, because the setup's stand over the
# page's of the same name.
function Control($h, [string]$name) {
  $last = $null
  foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -eq $name -and (Type-Name $e) -notin @("Text", "Group", "TabItem")) { $last = $e } } catch {} }
  $last
}
function Ticked($h, [string]$name) {
  $e = Control $h $name
  if (-not $e) { return "missing" }
  $p = $null
  if ($e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { "$($p.Current.ToggleState)" } else { "no toggle" }
}
function Chosen($h, [string]$name) { "$((Describe (Find-El $h $name 'ComboBox')).value)" }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# The page opened fresh on `$scene`, so its state starts over.
function Fresh-Page($h, [string]$scene) {
  Open-Page $h "Home"
  Request "listening scene $scene"
  Open-Page $h "Listening"
  [void](Wait-Shown $h { param($w) (Usable (Btn $w $LS_DELETE)) } "the page's controls" 15)
  Mouse-Away
}
function Step-Open($h, [int]$number) { [bool](Wait-Shown $h { param($w) (Has-Group $w $LS_STEPS[$number - 1]) } "step $number") }
function No-Step($h) { [bool](Wait-Shown $h { param($w) -not ($LS_STEPS | Where-Object { Has-Group $w $_ }) } "the setup to close") }
# From a page that is not set up to the room test, by mouse.
function To-RoomTest($h) {
  Click-El (Control $h $LS_ON); if (-not (Step-Open $h 1)) { throw "the setup did not open" }
  Click-El (Btn $h "Next"); if (-not (Step-Open $h 2)) { throw "step 2 did not open" }
  Click-El (Control $h $LS_AGREE)
  [void](Wait-Shown $h { param($w) (Usable (Btn $w "Next")) } "Next to be usable")
  Click-El (Btn $h "Next"); if (-not (Step-Open $h 3)) { throw "step 3 did not open" }
  Click-El (Btn $h "Next"); if (-not (Step-Open $h 4)) { throw "step 4 did not open" }
  Mouse-Away
}
function In-Client($rect, $client) { $rect[0] -ge $client.x - 1 -and $rect[1] -ge $client.y - 1 -and ($rect[0] + $rect[2]) -le ($client.x + $client.w + 1) -and ($rect[1] + $rect[3]) -le ($client.y + $client.h + 1) }
function Picture($h, [string]$name) { Shot-Client $h $name | ForEach-Object { $_.Dispose() } }
function Nameless($h) {
  @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "ListItem", "List", "Group", "ProgressBar") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
}

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "listening"
  $h = Wait-Window; Start-Sleep -Seconds 3
  Request "size 1120 760"
  [void](Bring-Front $h)

  Try-Check "H" "new" "Before the setup: off, with every setting as it starts out, after Microphone in the sidebar" {
    Fresh-Page $h "new"
    Dump-Tree $h "new"
    Picture $h "new"
    $microphoneTop = (Rect-Of (Entry $h "Microphone")).y
    $listeningTop = (Rect-Of (Entry $h "Listening")).y
    $modelsTop = (Rect-Of (Entry $h "Models & language")).y
    $switches = "$(Ticked $h $LS_ON), $(Ticked $h $LS_START), $(Ticked $h $LS_MARK), $(Ticked $h $LS_SOUND), $(Ticked $h $LS_AUDIO)"
    $lists = "$(Chosen $h 'Microphone'), $(Chosen $h $LS_AWAY), $(Chosen $h $LS_KEEP), $(Chosen $h $LS_HISTORY)"
    $done = Acts
    Check-All "new" "Before the setup: off, with every setting as it starts out, after Microphone in the sidebar" ([ordered]@{
      "its entry is between Microphone and Models" = @(($microphoneTop -lt $listeningTop -and $listeningTop -lt $modelsTop), "$microphoneTop, $listeningTop, $modelsTop")
      "listening is off, the other four switches on" = @(($switches -eq "Off, On, On, On, On"), $switches)
      "the lists as they start out" = @(($lists -eq "Same as dictation, Ask, then pause, Forever, Ask"), $lists)
      "opening it did nothing" = @(($done.Count -eq 0), ($done -join ", "))
    })
  }

  Try-Check "H" "halfway" "The setup by keyboard: nothing goes on before everyone agrees, and leaving it stores nothing" {
    Fresh-Page $h "new"
    Request "listening room heard"
    $before = (Acts).Count
    [void](Tab-To $h $LS_ON)
    Press Space
    $one = Step-Open $h 1
    $onNext = Focused
    $stillOff = Ticked $h $LS_ON
    Picture $h "step-1"; Dump-Tree $h "step-1"
    $nameless = @(Nameless $h)
    Press Enter
    $two = Step-Open $h 2
    $onBox = Focused
    $locked = -not (Usable (Btn $h "Next"))
    Click-El (Btn $h "Next"); Mouse-Away; Start-Sleep -Milliseconds 500
    $stayed = Has-Group $h $LS_STEPS[1]
    Picture $h "step-2"; Dump-Tree $h "step-2"
    $nameless += @(Nameless $h)
    [void](Tab-To $h $LS_AGREE)
    Press Space
    $free = [bool](Wait-Shown $h { param($w) (Usable (Btn $w "Next")) } "Next to be usable")
    Picture $h "step-2-agreed"
    [void](Tab-To $h "Next")
    Press Enter
    $three = Step-Open $h 3
    Picture $h "step-3"; Dump-Tree $h "step-3"
    $nameless += @(Nameless $h)
    $early = Call-Count "room test"
    Press Enter
    $four = Step-Open $h 4
    $opened = Heard-Exactly "room test" ($early + 1)
    $onAgain = Focused
    $words = [bool](Wait-Shown $h { param($w) (Says $w "Scribe heard: $LS_HEARD") } "what was heard")
    $live = Live-Named $h "Scribe heard: $LS_HEARD"
    Picture $h "step-4-heard"; Dump-Tree $h "step-4"
    $nameless += @(Nameless $h)
    $ends = Call-Count "room test ends"
    Press Escape
    $left = No-Step $h
    $closed = Heard-Exactly "room test ends" ($ends + 1)
    $back = Focused
    $new = @(Acts | Select-Object -Skip $before)
    Check-All "halfway" "The setup by keyboard: nothing goes on before everyone agrees, and leaving it stores nothing" ([ordered]@{
      "Space on the switch opened step 1, on Next" = @([bool]($one -and $onNext.name -eq "Next"), (Short $onNext))
      "and listening stayed off" = @(($stillOff -eq "Off"), $stillOff)
      "Enter opened step 2, on the check box" = @([bool]($two -and $onBox.name -eq $LS_AGREE), (Short $onBox))
      "Next can't be used before it is ticked" = @([bool]($locked -and $stayed), "locked: $locked, stayed after a click: $stayed")
      "ticked, it can" = $free
      "Enter opened step 3" = $three
      "Enter opened step 4 and its microphone, once" = @([bool]($four -and $opened), "step: $four, opened: $opened")
      "with the focus on Try again, not on Start listening" = @(($onAgain.name -eq "Try again"), (Short $onAgain))
      "what was heard is shown, and read out by itself" = @([bool]($words -and $live -eq "polite"), $live)
      "Escape closed the setup and its microphone" = @([bool]($left -and $closed), "closed: $left, ended: $closed")
      "with the focus back on the switch" = @(($back.name -eq $LS_ON), (Short $back))
      "nothing was stored" = @((($new -join "|") -eq "room test|room test ends"), ($new -join ", "))
      "every control had a name" = @(($nameless.Count -eq 0), ($nameless -join "; "))
    })
  }

  Try-Check "H" "room" "The room test says in words what went wrong, and leaving the page closes the microphone" {
    Fresh-Page $h "new"
    Request "listening room listening 0.4"
    To-RoomTest $h
    $facts = [ordered]@{}
    $facts["it asks for a sentence"] = [bool](Wait-Shown $h { param($w) (Says $w $LS_SAY) } "the asking")
    Picture $h "step-4-listening"
    foreach ($state in @(
        @("nothing", "Scribe heard no words. Move the microphone closer or speak up, then try again."),
        @("muted", "No sound comes from your microphone. Check that it isn't muted."),
        @("no-microphone", "No microphone is connected."),
        @("no-model", "Scribe needs a speech model first."),
        @("no-text", "The speech model gave no answer. Try again."))) {
      Request "listening room $($state[0])"
      $facts["$($state[0]): '$($state[1])'"] = [bool](Wait-Shown $h { param($w) (Says $w $state[1]) } $state[1])
      Picture $h "step-4-$($state[0])"
    }
    $ends = Call-Count "room test ends"
    Request "page Home"
    $facts["leaving the page closed the microphone"] = [bool](Heard-Exactly "room test ends" ($ends + 1))
    Open-Page $h "Listening"
    $facts["and the setup is not open when it comes back"] = [bool](No-Step $h)
    Check-All "room" "The room test says in words what went wrong, and leaving the page closes the microphone" $facts
  }

  Try-Check "H" "setup" "The whole setup by mouse, from the Timeline's button" {
    Open-Page $h "Home"
    Request "timeline scene off"
    Request "listening scene new"
    Request "listening room heard"
    Open-Page $h "Timeline"
    [void](Wait-Shown $h { param($w) [bool](Btn $w "Set up listening") } "the Timeline's button" 15)
    Click-El (Btn $h "Set up listening"); Mouse-Away
    $one = Step-Open $h 1
    $title = Page-Title $h
    Click-El (Btn $h "Next"); [void](Step-Open $h 2)
    Click-El (Control $h $LS_AGREE)
    [void](Wait-Shown $h { param($w) (Usable (Btn $w "Next")) } "Next to be usable")
    Click-El (Btn $h "Next"); [void](Step-Open $h 3)
    Click-El (Control $h $LS_AUDIO); Start-Sleep -Milliseconds 300
    $sets = @(Calls | Where-Object { $_ -like "set *" }).Count
    Click-El (Btn $h "Next"); [void](Step-Open $h 4)
    [void](Wait-Shown $h { param($w) (Says $w "Scribe heard: $LS_HEARD") } "what was heard")
    $before = Call-Count "finish setup agreed=true audio=off keep=forever"
    Click-El (Btn $h "Start listening"); Mouse-Away
    $finished = Heard-Exactly "finish setup agreed=true audio=off keep=forever" ($before + 1)
    $closed = No-Step $h
    $on = [bool](Wait-Shown $h { param($w) (Ticked $w $LS_ON) -eq "On" } "the switch on")
    $audio = Ticked $h $LS_AUDIO
    Picture $h "set-up"
    Check-All "setup" "The whole setup by mouse, from the Timeline's button" ([ordered]@{
      "the button opened Listening on step 1" = @([bool]($one -and $title -eq "Listening"), $title)
      "Start listening finished it, once, with what was chosen" = $finished
      "nothing was saved before that" = @((@(Calls | Where-Object { $_ -like "set *" }).Count -eq $sets), "$sets")
      "the setup closed" = $closed
      "and listening is on" = $on
      "with Save audio off, as chosen" = @(($audio -eq "Off"), $audio)
    })
  }

  Try-Check "H" "settings" "Every setting is saved once, by keyboard and by mouse" {
    Fresh-Page $h "on"
    Dump-Tree $h "on"
    Picture $h "on"
    $facts = [ordered]@{}
    $n = Call-Count "turn off"
    Click-El (Control $h $LS_ON); Mouse-Away
    $facts["a click turns listening off"] = [bool](Heard-Exactly "turn off" ($n + 1))
    $n = Call-Count "turn on"
    Press Space
    $facts["Space turns it on"] = [bool](Heard-Exactly "turn on" ($n + 1))
    foreach ($row in @(
        @($LS_START, "Space", "set listeningStartsWithScribe=false"),
        @("Microphone", "Down", 'set listeningMicId="default"'),
        @($LS_AWAY, "Down", "set listeningAsksWhenAway=false"),
        @($LS_MARK, "Space", "set showListeningMark=false"),
        @($LS_SOUND, "Space", "set listeningOpenSound=false"))) {
      $n = Call-Count $row[2]
      Press Tab
      $at = Focused
      Press $row[1]
      $facts["Tab then $($row[1]) on '$($row[0])': $($row[2])"] = @([bool]((Heard-Exactly $row[2] ($n + 1)) -and $at.name -eq $row[0]), (Short $at))
    }
    $n = Call-Count 'set deleteFromTimelineToo="never"'
    [void](Tab-To $h $LS_HISTORY)
    Press Down
    $facts["Down on '$LS_HISTORY' saves it"] = [bool](Heard-Exactly 'set deleteFromTimelineToo="never"' ($n + 1))
    $lists = "$(Chosen $h 'Microphone'), $(Chosen $h $LS_AWAY), $(Chosen $h $LS_HISTORY)"
    $facts["the lists show what was chosen"] = @(($lists -eq "Realtek(R) Audio, Keep listening, Never"), $lists)
    Check-All "settings" "Every setting is saved once, by keyboard and by mouse" $facts
  }

  Try-Check "H" "erasing" "What erases something asks first, on Cancel" {
    Fresh-Page $h "on"
    $facts = [ordered]@{}
    foreach ($ask in @(
        @($LS_AUDIO, "Stop saving audio?", "set listeningSavesAudio=false", "audio"),
        @($LS_KEEP, "Keep only 30 days?", "set listeningKeepDays=30", "keep"),
        @($LS_DELETE, "Delete all listening data?", "delete everything", "delete"))) {
      $n = Call-Count $ask[2]
      $key = if ($ask[3] -eq "keep") { "Down" } elseif ($ask[3] -eq "audio") { "Space" } else { "Enter" }
      [void](Tab-To $h $ask[0])
      Press $key
      $asked = [bool](Wait-Shown $h { param($w) (Has-Group $w $ask[1]) } $ask[1])
      $on = Focused
      Picture $h "ask-$($ask[3])"
      Press Enter
      $gone = [bool](Wait-Shown $h { param($w) -not (Has-Group $w $ask[1]) } "the question to go")
      Start-Sleep -Milliseconds 700
      $facts["'$($ask[1])' starts on Cancel, and Enter erases nothing"] = @([bool]($asked -and $on.name -eq "Cancel" -and $gone -and (Call-Count $ask[2]) -eq $n), "asked: $asked, on $(Short $on), closed: $gone, calls: $(Call-Count $ask[2]) after $n")
      $back = Focused
      $facts["the focus goes back to '$($ask[0])'"] = @(($back.name -eq $ask[0]), (Short $back))
      Press $key
      [void](Wait-Shown $h { param($w) (Has-Group $w $ask[1]) } $ask[1])
      Press Tab; Press Enter
      $facts["Tab and Enter do it, once: $($ask[2])"] = [bool](Heard-Exactly $ask[2] ($n + 1))
      [void](Wait-Shown $h { param($w) -not (Has-Group $w $ask[1]) } "the question to go")
    }
    $facts["after the delete listening is off"] = [bool](Wait-Shown $h { param($w) (Ticked $w $LS_ON) -eq "Off" } "the switch off")
    Check-All "erasing" "What erases something asks first, on Cancel" $facts
  }

  Try-Check "H" "says" "The page says why nothing is heard or written down" {
    $facts = [ordered]@{}
    foreach ($state in @(
        @("muted", "Hearing nothing: your microphone is muted."),
        @("guest", "Needs your answer: paused for a guest. The question is on the Timeline."),
        @("no-model", "There is no speech model yet, so no text appears. Get one on Models & language."),
        @("waits", 'The text waits for your next dictation, because "Keep the speech model loaded" is off on Models & language.'),
        @("unplugged", "The one you chose isn't connected. Until it is, Scribe uses your default microphone."))) {
      Fresh-Page $h $state[0]
      $facts["$($state[0]): '$($state[1])'"] = [bool](Wait-Shown $h { param($w) (Says $w $state[1]) } $state[1])
      Picture $h "says-$($state[0])"
    }
    Fresh-Page $h "on"
    Request "listening fail The disk is full."
    Click-El (Control $h $LS_SOUND); Mouse-Away
    $facts["a refused save says why"] = [bool](Wait-Shown $h { param($w) (Says $w "The disk is full.") } "the refusal")
    $facts["and the switch goes back"] = @(((Ticked $h $LS_SOUND) -eq "On"), (Ticked $h $LS_SOUND))
    Picture $h "refused"
    Check-All "says" "The page says why nothing is heard or written down" $facts
  }

  Try-Check "H" "calls" "Asking to record calls is off at first, needs no setup, and says what keeps it from asking" {
    Fresh-Page $h "new"
    $off = Ticked $h $LS_CALLS
    $line = "Everyone on a call has to agree first. Muting yourself in the call app doesn't mute Scribe."
    $agree = Says $h $line
    $n = Call-Count "set callsAsk=true"
    [void](Tab-To $h $LS_CALLS)
    Press Space
    $saved = Heard-Exactly "set callsAsk=true" ($n + 1)
    $on = [bool](Wait-Shown $h { param($w) (Ticked $w $LS_CALLS) -eq "On" } "the switch on")
    $still = Ticked $h $LS_ON
    $noStep = No-Step $h
    Picture $h "calls-on"
    Fresh-Page $h "calls-cannot"
    $why = "Scribe can't ask about calls: Windows' microphone list is missing. Without that list Scribe can't tell when a call starts. Try again. If that doesn't help, restart your PC."
    $said = [bool](Wait-Shown $h { param($w) (Says $w $why) } "why")
    Picture $h "calls-cannot"
    $n = Call-Count "try calls again"
    Click-El (Btn $h "Try again"); Mouse-Away
    $tried = Heard-Exactly "try calls again" ($n + 1)
    $gone = [bool](Wait-Shown $h { param($w) -not (Says $w $why) } "the line to go")
    Check-All "calls" "Asking to record calls is off at first, needs no setup, and says what keeps it from asking" ([ordered]@{
      "it starts off" = @(($off -eq "Off"), $off)
      "it says that everyone has to agree, and that muting yourself there is not enough" = $agree
      "Space turns it on, once" = @([bool]($saved -and $on), "saved: $saved, on: $on")
      "without listening or its setup" = @([bool]($still -eq "Off" -and $noStep), "listening: $still, no step: $noStep")
      "it says why it can't ask" = $said
      "Try again tries, once, and the line goes" = @([bool]($tried -and $gone), "tried: $tried, gone: $gone")
    })
  }

  Try-Check "H" "small" "The smallest window: the setup fits and the page scrolls to its last row" {
    Request "size 820 540"
    Fresh-Page $h "new"
    Request "listening room heard"
    To-RoomTest $h
    [void](Wait-Shown $h { param($w) (Says $w "Scribe heard: $LS_HEARD") } "what was heard")
    $client = Client $h
    $outside = @(foreach ($name in @("Back", "Try again", "Start listening")) { $r = (Describe (Btn $h $name)).rect; if (-not $r -or -not (In-Client $r $client)) { "$name at $($r -join ',')" } })
    Picture $h "small-step-4"
    Press Escape
    [void](No-Step $h)
    [void](Tab-To $h $LS_KEEP)
    [void](Tab-To $h $LS_DELETE)
    [void](Tab-To $h $LS_CALLS)
    $last = Focused
    Picture $h "small-page"
    Check-All "small" "The smallest window: the setup fits and the page scrolls to its last row" ([ordered]@{
      "the last step's buttons are in the window" = @(($outside.Count -eq 0), ($outside -join "; "))
      "Tab brings the last row into view" = @([bool](In-Client $last.rect $client), "$(Short $last) at $($last.rect -join ',')")
    })
    Request "size 1120 760"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in order, each named and in view, then leaves the page; Shift+Tab goes back" {
    Fresh-Page $h "on"
    $client = Client $h
    $nameless = @(Nameless $h)
    [void](Tab-To $h $LS_TAB_ORDER[0])
    $names = New-Object System.Collections.ArrayList; $stops = New-Object System.Collections.ArrayList
    $outOfView = New-Object System.Collections.ArrayList
    $f = Focused
    for ($i = 0; $i -le $LS_TAB_ORDER.Count; $i++) {
      if ($i -gt 0) { Press Tab; $f = Focused }
      [void]$names.Add($f.name); [void]$stops.Add((Short $f))
      if ($i -lt $LS_TAB_ORDER.Count -and -not (In-Client $f.rect $client)) { [void]$outOfView.Add("$(Short $f) at $($f.rect -join ',')") }
    }
    $back = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt $LS_TAB_ORDER.Count; $i++) { Press Tab @("Shift"); [void]$back.Add((Focused).name) }
    $want = $LS_TAB_ORDER + @("Minimize")
    $backWant = @($LS_TAB_ORDER); [array]::Reverse($backWant)
    Set-Content (Join-Path $out "tab-stops.txt") (@($stops) + @("back:") + @($back)) -Encoding utf8
    Check-All "tab-order" "Tab reaches every control in order, each named and in view, then leaves the page; Shift+Tab goes back" ([ordered]@{
      "no control without a name" = @(($nameless.Count -eq 0), ($nameless -join "; "))
      "Tab goes through the page in order, then to the title bar's Minimize" = @(((@($names) -join "|") -eq ($want -join "|")), (@($stops) -join " > "))
      "Shift+Tab goes back through the same stops" = @(((@($back) -join "|") -eq ($backWant -join "|")), (@($back) -join " > "))
      "every stop in view when focused" = @(($outOfView.Count -eq 0), $(if ($outOfView.Count) { $outOfView -join "; " } else { "all in view" }))
    }) "" "K"
  }

  Try-Check "H" "search" "The settings search leads to the page" {
    Open-Page $h "Home"
    Press K @("Ctrl"); Type-Keys "listen all day"
    $found = [bool](Wait-Shown $h { param($w) [bool](@(Find-All $w "ListItem" | Where-Object { $_.Current.Name -like "*Listen all day*" }).Count) } "the setting")
    Picture $h "search"
    Press Enter
    $there = try { [bool](Wait-Until "the Listening page" { (Page-Title $h) -eq "Listening" } 10) } catch { $false }
    Check-All "search" "The settings search leads to the page" ([ordered]@{
      "it finds Listen all day" = $found
      "Enter opens the page" = $there
    })
  }
  Stop-Shell

  Try-Check "M" "memory" "Memory: Listening open, after reopening it five times, on another page, the window closed" {
    Start-Shell "memory"
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    Request "listening scene on"
    Open-Page $hm "Listening"
    $m0 = Sample "Listening open (fixture engine), first"
    Open-Page $hm "About"; Open-Page $hm "Listening"
    Mouse-Away; Start-Sleep -Seconds 2
    $m1 = Sample "Listening open (fixture engine), after About once"
    for ($i = 0; $i -lt 5; $i++) { Open-Page $hm "About"; Open-Page $hm "Listening" }
    Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "Listening open after five reopenings"
    Open-Page $hm "About"; Mouse-Away; Start-Sleep -Seconds 2
    $m3 = Sample "About open (Listening left)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    $over = @($m0, $m1, $m2, $m3 | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $LS_MEMORY_OPEN_MB })
    $growth = if ($null -ne $m1.privateWorkingSetMb -and $null -ne $m2.privateWorkingSetMb) { [math]::Round($m2.privateWorkingSetMb - $m1.privateWorkingSetMb, 2) } else { $null }
    Check-All "memory" "Memory: Listening open, after reopening it five times, on another page, the window closed" ([ordered]@{
      "at most $LS_MEMORY_OPEN_MB MB private working set with the window open" = @(($over.Count -eq 0), (($m0, $m1, $m2, $m3 | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB" }) -join "; "))
      "five reopenings added at most $LS_MEMORY_GROWTH_MB MB" = @(($null -ne $growth -and $growth -le $LS_MEMORY_GROWTH_MB), "$growth MB")
      "at most $LS_MEMORY_CLOSED_MB MB with the window closed" = @(($null -ne $m4.privateWorkingSetMb -and $m4.privateWorkingSetMb -le $LS_MEMORY_CLOSED_MB), "$($m4.privateWorkingSetMb) MB")
      "the window was gone after Close" = (-not $m4.windowExists)
    }) (($report.memory | ForEach-Object { "$($_.point): commit $($_.privateBytesMb) MB" }) -join "; ") "M"
  }
  Stop-Shell
}

# No log the shell wrote, nor the fixture's journal, holds a word of what the
# room test heard. (The trees and the pictures do: they are this proof's
# evidence.)
function Privacy-Check {
  Try-Check "P" "no-talk" "The words of the room test in no log and no journal of the run" {
    $logs = @(Get-ChildItem -Recurse -File $work -Include *.log, listening-calls.txt -ErrorAction SilentlyContinue)
    $tested = @($logs | Where-Object { $_.Name -eq "listening-calls.txt" -and ([IO.File]::ReadAllText($_.FullName)).Contains("room test") }).Count
    $holding = @(foreach ($file in $logs) { $text = [IO.File]::ReadAllText($file.FullName); foreach ($words in @("kettle", "window is still open")) { if ($text.Contains($words)) { "$($file.Name): $words" } } })
    Check-All "no-talk" "The words of the room test in no log and no journal of the run" ([ordered]@{
      "there are logs to read, of a run with a room test" = @(($logs.Count -ge 2 -and $tested -ge 1), "$($logs.Count) files, $tested with a room test")
      "none holds a word of it" = @(($holding.Count -eq 0), ($holding -join ", "))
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
