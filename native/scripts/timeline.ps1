# The proofs of the native Timeline page (docs/ROADMAP.md, "All-day
# listening"), on a hosted Windows runner: the release exe's real window on
# the fixture engine (`--frame-proof`: an invented day of talk, no microphone
# opened, nothing real read, copied or deleted, every command it hears
# written to timeline-calls.txt). Driven with real keys and mouse
# (SendInput) and read back through UI Automation and the screen.
#
#   H  its place in the sidebar; not set up; a day with the
#      morning first; opening a conversation, ticking, deleting and Undo;
#      the header paused, away and asking, each in words; the other ways to
#      pause behind the arrow; new words for a phrase; the search over all
#      days; "Delete the last 10 minutes?" with Cancel first, from the button
#      and as the key asks it, and History's copy only after Undo; a call that
#      can be recorded is asked about, is one conversation with Me and Them
#      while it is recorded, stops by keyboard, and is deleted whole;
#   K  every control named, and the Tab order there and back;
#   P  nothing that was said in any log of the run;
#   M  memory: the page open, reopened five times, left, and the window
#      closed.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\timeline.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out timeline-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "timeline-out",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "timeline.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-timeline-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Timeline", "Stats", "Transcribe a file", "Dictation", "Words", "Microphone", "Listening", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
$LOG_NAME = "timeline.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
# Named as a screen reader names them (tests/timeline.rs checks the same).
$TL_LAST = "Delete last 10 minutes"
$TL_ASKED = "Delete the last 10 minutes?"
$TL_RANGE = "2:56 to 3:06 PM: 3 phrases and 1 dictation. Their text and audio go from the Timeline."
$TL_ALSO = "Also delete the dictation from History"
$TL_SHELVES = "Plans for the garage shelves"
$TL_SOUP = '"The soup needs something sour"'
$TL_GARDEN = '"So if the beds go along the fence, they get sun until about four."'
$TL_KETTLE = '"Is the kettle on already?"'
$TL_GARDEN_ROW = "$TL_GARDEN, 2:02 - 2:31 PM, 29 min"
$TL_HOSE = "Right, and the hose already reaches that side."
$TL_DOOR = "Hang on, the door."
$TL_STAY = "Don't ask if I'm still here"
# The Tab order on the closed day (fixtures::Scene::Day), on today: the day
# after and Today can't be chosen, so they are no stops.
$TL_TAB_ORDER = @("Pause", "More ways to pause", $TL_LAST, "Previous day", "Mon, Dec 28", "Search all days",
  "$TL_SHELVES, 9:14 - 9:52 AM, 38 min", "Play: 9:14 - 9:52 AM", "More for $TL_SHELVES",
  "In History", "Play: 10:26 AM",
  "$TL_SOUP, 10:40 - 11:05 AM, 25 min", "Play: 10:40 - 11:05 AM", "More for $TL_SOUP",
  "In History", "Play: 1:48 PM",
  $TL_GARDEN_ROW, "Play: 2:02 - 2:31 PM", "More for $TL_GARDEN",
  "$TL_KETTLE, 2:54 PM - now, 12 min", "Play: 2:54 PM - now", "More for $TL_KETTLE")
# Words of the invented day that no log may hold.
$TL_SAID = @("garage shelves", "something sour", "beds go along", "kettle", "neighbor", "candles", "wood screws", "how did the move go", "cable came loose")
# The memory ceilings, in MB of private working set, as Local AI's.
$TL_MEMORY_OPEN_MB = 20
$TL_MEMORY_CLOSED_MB = 8
$TL_MEMORY_GROWTH_MB = 2

function Calls { $f = Join-Path $script:dataDir "timeline-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Call-Count([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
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
function Row($h, [string]$name) { [bool](Find-El $h $name "ListItem") }
function Has-Group($h, [string]$name) { [bool](Find-El $h $name "Group") }
function Ticked($e) {
  if (-not $e) { return "missing" }
  $p = $null
  if ($e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { "$($p.Current.ToggleState)" } else { "no toggle" }
}
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# The page opened fresh on `$scene`, so its state starts over.
function Fresh-Page($h, [string]$scene) {
  Open-Page $h "Home"
  Request "timeline scene $scene"
  Request "timeline asks-when-away off"
  Open-Page $h "Timeline"
  [void](Wait-Shown $h { param($w) [bool](Find-El $w "Search all days" "Edit") } "the search" 15)
  if ($scene -eq "day") { [void](Wait-Shown $h { param($w) [bool](Btn $w $TL_GARDEN_ROW) } "the day's rows" 15) }
  Mouse-Away
}
function In-Client($rect, $client) { $rect[0] -ge $client.x - 1 -and $rect[1] -ge $client.y - 1 -and ($rect[0] + $rect[2]) -le ($client.x + $client.w + 1) -and ($rect[1] + $rect[3]) -le ($client.y + $client.h + 1) }
function Picture($h, [string]$name) { Shot-Client $h $name | ForEach-Object { $_.Dispose() } }

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "timeline"
  $h = Wait-Window; Start-Sleep -Seconds 3
  Request "size 1120 760"
  [void](Bring-Front $h)

  Try-Check "H" "off" "Before the setup the page says what will be here" {
    Fresh-Page $h "off"
    Dump-Tree $h "off"
    Picture $h "off"
    $tops = @(foreach ($name in @("History", "Timeline", "Stats")) { (Rect-Of (Entry $h $name)).y })
    Check-All "off" "Before the setup the page says what will be here" ([ordered]@{
      "its entry is between History and Stats" = @(($tops[0] -lt $tops[1] -and $tops[1] -lt $tops[2]), ($tops -join ", "))
      "it says listening is off" = (Says $h "Listening is off")
      "and offers the setup" = [bool](Btn $h "Set up listening")
      "the empty list says what comes" = (Says $h "Nothing here yet. What is said in the room shows up here once you set up listening.")
      "there is nothing to pause or delete" = [bool](-not (Btn $h "Pause") -and -not (Btn $h $TL_LAST))
    })
  }

  Try-Check "H" "day" "A day, the morning first, with every gap's reason" {
    Fresh-Page $h "day"
    Dump-Tree $h "day"
    Picture $h "day"
    $tops = @(foreach ($name in @("$TL_SHELVES, 9:14 - 9:52 AM, 38 min", "$TL_SOUP, 10:40 - 11:05 AM, 25 min", $TL_GARDEN_ROW, "$TL_KETTLE, 2:54 PM - now, 12 min")) { (Rect-Of (Btn $h $name)).y })
    $sorted = @($tops | Sort-Object)
    Check-All "day" "A day, the morning first, with every gap's reason" ([ordered]@{
      "the header says since when it listens" = (Says $h "Listening since 2:50 PM")
      "and says so by itself when it changes" = @(((Live-Named $h "Listening since 2:50 PM") -eq "polite"), (Live-Named $h "Listening since 2:50 PM"))
      "the four conversations go down the page by their time" = @((($tops -join ",") -eq ($sorted -join ",")), ($tops -join ", "))
      "closed: named with its hours" = (Row $h "Not listening: Scribe was closed, Midnight - 9:12 AM")
      "locked: named with its hours" = (Row $h "Not listening: PC locked, 2:31 - 2:50 PM")
      "a note stands at its time" = (Row $h "Note, 10:26 AM, Buy wood screws and a longer level before Saturday.")
    })
  }

  Try-Check "H" "delete" "A conversation opens by keyboard; ticked phrases are deleted and come back with Undo" {
    Fresh-Page $h "day"
    [void](Tab-To $h $TL_GARDEN_ROW)
    Press Enter
    $opened = Wait-Shown $h { param($w) (Row $w "2:03:05, $TL_DOOR") } "its phrases"
    $still = Focused
    Click-El (Find-El $h "Select: $TL_HOSE" "CheckBox")
    Click-El (Find-El $h "Select: $TL_DOOR" "CheckBox")
    $bar = Wait-Shown $h { param($w) (Says $w "2 phrases selected") } "the bar"
    Mouse-Away
    Picture $h "ticked"
    Click-El (Btn $h "Delete")
    $said = Wait-Shown $h { param($w) (Says $w "2 phrases deleted.") } "the notice"
    $undo = Btn $h "Undo"
    Picture $h "deleted"
    Click-El $undo
    $back = Wait-Shown $h { param($w) (Row $w "2:03:05, $TL_DOOR") } "the phrases back"
    Mouse-Away
    Check-All "delete" "A conversation opens by keyboard; ticked phrases are deleted and come back with Undo" ([ordered]@{
      "Enter opened it" = $opened
      "and the focus stayed on it" = @(($still.name -eq $TL_GARDEN_ROW), (Short $still))
      "two ticks show the bar" = $bar
      "Delete deleted them, once" = (Heard-Exactly "delete p4001,p4002" 1)
      "a notice says so" = $said
      "Undo took it back, once" = (Heard-Exactly "undo 1" 1)
      "they are in their place again" = $back
    })
  }

  Try-Check "H" "states" "Paused, away and a question: each in its own words, with its own buttons" {
    Fresh-Page $h "day"
    $facts = [ordered]@{}
    foreach ($state in @(
        @("paused", "Paused: you paused it at 3:05 PM", "Resume"),
        @("locked", "Away: PC locked since 3:05 PM", "Pause"),
        @("nobody", "Away: nobody answered at 3:05 PM", "Pause"),
        @("call", "Needs your answer: Discord is using the microphone", "Yes, keep listening"),
        @("guest", "Needs your answer: paused for a guest", "Everyone said yes"),
        @("still-here", "Needs your answer: are you still here?", "Pause now"),
        @("call-paused", "Paused: Discord is using the microphone", "Resume"),
        @("no-microphone", "Not listening: no microphone works", "Pause"))) {
      Request "timeline now $($state[0])"
      $facts["$($state[0]): '$($state[1])'"] = [bool](Wait-Shown $h { param($w) (Says $w $state[1]) } $state[1])
      $facts["$($state[0]) offers '$($state[2])'"] = [bool](Btn $h $state[2])
      Picture $h "now-$($state[0])"
    }
    Request "timeline now guest"
    [void](Wait-Shown $h { param($w) [bool](Btn $w "Everyone said yes") } "the question")
    Click-El (Btn $h "Everyone said yes"); Mouse-Away
    $facts["an answer goes to the engine, once"] = (Heard-Exactly "answer everyone-said-yes" 1)
    $facts["and the question goes"] = [bool](Wait-Shown $h { param($w) -not (Btn $w "Everyone said yes") } "the question to go")
    Check-All "states" "Paused, away and a question: each in its own words, with its own buttons" $facts
  }

  Try-Check "H" "pause-menu" "The other ways to pause are behind the arrow, by keyboard" {
    Fresh-Page $h "day"
    Request "timeline now listening"
    [void](Tab-To $h "More ways to pause")
    Press Enter
    $first = Wait-Shown $h { param($w) [bool](Btn $w "Pause for 15 minutes") } "the menu"
    $on = Focused
    $stay = Says $h $TL_STAY
    Picture $h "pause-menu"
    Press Escape
    $gone = Wait-Shown $h { param($w) -not (Btn $w "Pause for 15 minutes") } "the menu to go"
    $back = Focused
    Request "timeline asks-when-away on"
    Start-Sleep -Milliseconds 500
    Press Enter
    $offers = Wait-Shown $h { param($w) (Says $w $TL_STAY) } "the line about being asked"
    Picture $h "pause-menu-asks"
    Press Down; Press Down
    $third = Focused
    Press Enter
    $guest = Heard-Exactly "guest" 1
    Check-All "pause-menu" "The other ways to pause are behind the arrow, by keyboard" ([ordered]@{
      "Enter opened it" = $first
      "on its first choice" = @(($on.name -eq "Pause for 15 minutes"), (Short $on))
      "nothing about being asked while Scribe doesn't ask" = (-not $stay)
      "Escape closed it" = $gone
      "with the focus back on the arrow" = @(($back.name -eq "More ways to pause"), (Short $back))
      "while Scribe asks, it can be told not to" = $offers
      "Down twice is the guest" = @(($third.name -eq "Pause for a guest"), (Short $third))
      "Enter paused for a guest, once" = $guest
    })
    Request "timeline now listening"
  }

  Try-Check "H" "edit" "New words for a phrase, and what was heard back" {
    Fresh-Page $h "day"
    Click-El (Btn $h $TL_GARDEN_ROW)
    [void](Wait-Shown $h { param($w) [bool](Btn $w "Edit: $TL_DOOR") } "the phrase")
    Click-El (Btn $h "Edit: $TL_DOOR")
    $asked = Wait-Shown $h { param($w) (Has-Group $w "Edit phrase") } "the dialog"
    $on = Focused
    Press End; Type-Keys " Come in."
    Picture $h "edit"
    Click-El (Btn $h "Save"); Mouse-Away
    $changed = Wait-Shown $h { param($w) (Row $w "2:03:05, $TL_DOOR Come in., Edited") } "the new words"
    Click-El (Btn $h "Edit: $TL_DOOR Come in.")
    $heard = Wait-Shown $h { param($w) (Says $w "Heard: $TL_DOOR") } "what was heard"
    Click-El (Btn $h "Restore what was heard"); Mouse-Away
    $restored = Wait-Shown $h { param($w) (Row $w "2:03:05, $TL_DOOR") } "the old words"
    Check-All "edit" "New words for a phrase, and what was heard back" ([ordered]@{
      "the dialog opened, on its field" = @([bool]($asked -and $on.name -eq "What was said"), (Short $on))
      "Save changed the phrase and marks it" = $changed
      "the dialog then shows what was heard" = $heard
      "and Restore brings it back" = $restored
    })
  }

  Try-Check "H" "find" "The search goes over all days and leads to the line" {
    Fresh-Page $h "day"
    Click-El (Find-El $h "Search all days" "Edit")
    Type-Keys "garlic"
    $found = Wait-Shown $h { param($w) [bool](Btn $w "Dec 27, 6:30 PM, Only with more garlic.") } "the line"
    Picture $h "search"
    Click-El (Btn $h "Dec 27, 6:30 PM, Only with more garlic."); Mouse-Away
    $there = Wait-Shown $h { param($w) (Row $w "6:30:20, Only with more garlic.") } "its conversation"
    $day = [bool](Btn $h "Sun, Dec 27")
    Click-El (Btn $h "Today"); Mouse-Away
    $today = Wait-Shown $h { param($w) [bool](Btn $w "Mon, Dec 28") } "today"
    Check-All "find" "The search goes over all days and leads to the line" ([ordered]@{
      "yesterday's line is found" = $found
      "a click opened its conversation" = $there
      "on its day" = $day
      "Today leads back" = $today
    })
  }

  Try-Check "H" "last-ten" "Deleting the last 10 minutes is asked first, on Cancel" {
    Fresh-Page $h "day"
    [void](Tab-To $h $TL_LAST)
    $none = @(Calls | Where-Object { $_ -like "delete*" }).Count
    Press Enter
    $asked = Wait-Shown $h { param($w) [bool]((Has-Group $w $TL_ASKED) -and (Says $w $TL_RANGE)) } "the question"
    $on = Focused
    $also = Ticked (Find-El $h $TL_ALSO "CheckBox")
    $closed = -not (Says $h "Ask Sam to bring the candles.")
    Picture $h "last"
    Dump-Tree $h "last"
    Press Enter
    $entered = Wait-Shown $h { param($w) -not (Has-Group $w $TL_ASKED) } "the question to go"
    $back = Focused
    Press Enter
    $again = Wait-Shown $h { param($w) (Has-Group $w $TL_ASKED) } "the question again"
    Press Escape
    $escaped = Wait-Shown $h { param($w) -not (Has-Group $w $TL_ASKED) } "the question to go"
    Start-Sleep -Seconds 1
    $kept = @(Calls | Where-Object { $_ -like "delete*" }).Count -eq $none
    Check-All "last-ten" "Deleting the last 10 minutes is asked first, on Cancel" ([ordered]@{
      "the button asks, with the time range and what goes" = $asked
      "Cancel has the focus" = @(($on.name -eq "Cancel"), (Short $on))
      "History's copy is not chosen" = @(($also -eq "Off"), $also)
      "what was heard is closed" = $closed
      "Enter closed it" = $entered
      "with the focus back on the button" = @(($back.name -eq $TL_LAST), (Short $back))
      "it asked again" = $again
      "Escape closed it" = $escaped
      "neither deleted anything" = $kept
    })
  }

  Try-Check "H" "last-ten-nothing" "With nothing to delete the question has one button, Close, until something is said" {
    Request "timeline scene quiet"
    Request "timeline now paused-until"
    Open-Page $h "Home"
    $before = @(Calls | Where-Object { $_ -like "delete*" }).Count
    $nothing = "Nothing to delete. Scribe is not listening."
    # The title bar has a Close of its own.
    $closes = { param($w) @(Find-All $w "Button" | Where-Object { $_.Current.Name -eq "Close" }).Count }
    Request "timeline ask-last"
    $says = Wait-Shown $h { param($w) (Says $w $nothing) } "the sentence"
    $title = Page-Title $h
    Mouse-Away
    $on = Focused
    $one = [bool]((& $closes $h) -eq 2 -and -not (Btn $h "Delete") -and -not (Btn $h "Cancel"))
    Picture $h "last-nothing"
    Dump-Tree $h "last-nothing"
    Press Enter
    $entered = Wait-Shown $h { param($w) -not (Has-Group $w $TL_ASKED) } "the question to go"
    Request "timeline ask-last"
    [void](Wait-Shown $h { param($w) (Says $w $nothing) } "the sentence again")
    Press Escape
    $escaped = Wait-Shown $h { param($w) -not (Has-Group $w $TL_ASKED) } "the question to go"
    Request "timeline ask-last"
    [void](Wait-Shown $h { param($w) (Says $w $nothing) } "the sentence a third time")
    Request "timeline say It is said after all."
    $offered = Wait-Shown $h { param($w) [bool]((Btn $w "Delete") -and (Btn $w "Cancel") -and -not (Says $w $nothing)) } "Delete"
    $onCancel = Focused
    Picture $h "last-said-meanwhile"
    Press Escape
    [void](Wait-Shown $h { param($w) -not (Has-Group $w $TL_ASKED) } "the question to go")
    $kept = @(Calls | Where-Object { $_ -like "delete*" }).Count -eq $before
    Check-All "last-ten-nothing" "With nothing to delete the question has one button, Close, until something is said" ([ordered]@{
      "paused with nothing heard it says '$nothing'" = @([bool]($says -and $title -eq "Timeline"), $title)
      "Close is its only button" = $one
      "and has the focus" = @([bool]($on.name -eq "Close"), (Short $on))
      "Enter closes it" = $entered
      "Escape closes it" = $escaped
      "something said while it is open brings Delete" = $offered
      "with the focus on Cancel" = @([bool]($onCancel.name -eq "Cancel"), (Short $onCancel))
      "nothing was deleted" = $kept
    })
  }

  Try-Check "H" "last-ten-key" "The key's question opens the page; Delete deletes, and History's copy goes only after Undo" {
    Request "timeline scene day"
    Open-Page $h "Home"
    $before = Call-Count "delete-last 600"
    $copies = Call-Count "delete-in-history entry-4"
    Request "timeline ask-last"
    $asked = Wait-Shown $h { param($w) (Has-Group $w $TL_ASKED) } "the question"
    $title = Page-Title $h
    [void](Wait-Shown $h { param($w) (Says $w $TL_RANGE) } "the range")
    Click-El (Btn $h "Show what was heard")
    $heard = Wait-Shown $h { param($w) (Says $w "Ask Sam to bring the candles.") } "what was heard"
    Click-El (Find-El $h $TL_ALSO "CheckBox"); Mouse-Away
    Start-Sleep -Milliseconds 300
    $also = Ticked (Find-El $h $TL_ALSO "CheckBox")
    Picture $h "last-heard"
    Click-El (Btn $h "Delete"); Mouse-Away
    [void](Wait-Until "the delete" { (Call-Count "delete-last 600") -gt $before } 10)
    $said = Wait-Shown $h { param($w) (Says $w "Last 10 minutes deleted.") } "the notice"
    $early = (Call-Count "delete-in-history entry-4") -eq $copies
    $later = try { [bool](Wait-Until "History's copy to go" { (Call-Count "delete-in-history entry-4") -eq ($copies + 1) } 30) } catch { $false }
    Check-All "last-ten-key" "The key's question opens the page; Delete deletes, and History's copy goes only after Undo" ([ordered]@{
      "it opened on the Timeline" = @([bool]($asked -and $title -eq "Timeline"), $title)
      "Show what was heard shows it" = $heard
      "the box ticks" = @(($also -eq "On"), $also)
      "Delete deleted the range, once" = ((Call-Count "delete-last 600") -eq ($before + 1))
      "the notice says so" = $said
      "History keeps its copy while there is Undo" = $early
      "and loses it after" = $later
    })
  }

  Try-Check "H" "call-asks" "The question about a call has its three answers, and one that fails says that nothing is recorded" {
    Fresh-Page $h "day"
    $facts = [ordered]@{}
    foreach ($state in @(@("call-records", "Yes, keep listening"), @("call-browser", "Yes, keep listening"), @("call-alone", "Not this call"))) {
      Request "timeline now $($state[0])"
      $facts["$($state[0]) offers to record, and '$($state[1])'"] = [bool](Wait-Shown $h { param($w) [bool]((Btn $w "Yes, record this call") -and (Btn $w $state[1])) } "the answers")
      Picture $h "now-$($state[0])"
    }
    Request "timeline now call-records"
    [void](Wait-Shown $h { param($w) [bool](Btn $w "Pause for this call") } "the question")
    Request "timeline fail No."
    $n = Call-Count "answer record-this-call"
    Click-El (Btn $h "Yes, record this call"); Mouse-Away
    $facts["the answer went to the engine, once"] = (Heard-Exactly "answer record-this-call" ($n + 1))
    $failed = "That didn't work, so nothing is recorded. Try again."
    $facts["it says '$failed'"] = [bool](Wait-Shown $h { param($w) (Says $w $failed) } "that it failed")
    $facts["and can be answered again"] = [bool](Btn $h "Yes, record this call")
    Picture $h "call-not-answered"
    Check-All "call-asks" "The question about a call has its three answers, and one that fails says that nothing is recorded" $facts
    Request "timeline now listening"
  }

  Try-Check "H" "call-recorded" "A call that is recorded is one conversation with Me and Them, and stops by keyboard" {
    Fresh-Page $h "call"
    $facts = [ordered]@{}
    $facts["the top says so"] = [bool](Wait-Shown $h { param($w) (Says $w "Recording Discord") } "the recording")
    $facts["and what is saved"] = (Says $h "Saving your microphone and Discord's sound. The room is not listened to.")
    $facts["it is open by itself, with both sides"] = [bool](Wait-Shown $h { param($w) ((Row $w "Them, 7:32:08, Hey, how did the move go?") -and (Row $w "Me, 7:32:24, Yes please. I'll make lunch.")) } "both sides")
    Dump-Tree $h "call"
    Picture $h "call"
    Request "timeline say Great, see you then."
    $facts["what is said comes in"] = [bool](Wait-Shown $h { param($w) [bool](@(Find-All $w "ListItem" | Where-Object { $_.Current.Name -like "*Great, see you then.*" }).Count) } "the new line")
    [void](Tab-To $h "Stop")
    Press Enter
    $facts["Enter on Stop stops it, once"] = (Heard-Exactly "stop-recording Discord" 1)
    $facts["and the top goes back to listening"] = [bool](Wait-Shown $h { param($w) (Says $w "Listening since 2:50 PM") } "listening")
    Mouse-Away
    Picture $h "call-stopped"
    Check-All "call-recorded" "A call that is recorded is one conversation with Me and Them, and stops by keyboard" $facts
  }

  Try-Check "H" "call-warnings" "What is wrong with a recording stands at the top, in words" {
    Fresh-Page $h "call-later"
    $facts = [ordered]@{}
    foreach ($state in @(
        @("recording", ""),
        @("recording-silent", "No sound from Discord"),
        @("recording-still-on", "Still on the call?"),
        @("recording-my-side", "Your side is not being recorded"),
        @("recording-their-side", "Their side is not being recorded"),
        @("recording-everything", "Everything your PC plays is being recorded"),
        @("recording-not-saved", "The text can't be saved right now"),
        @("recording-waits", "The recording waits"),
        @("recording-second", "Call in Zoom. Has everyone agreed to be recorded?"),
        @("recording-alone", ""))) {
      Request "timeline now $($state[0])"
      if ($state[1]) {
        $facts["$($state[0]): '$($state[1])'"] = [bool](Wait-Shown $h { param($w) [bool](@(All-Els $w | Where-Object { try { "$($_.Current.Name)".StartsWith($state[1]) } catch { $false } }).Count) } $state[1])
      } else { Start-Sleep -Milliseconds 700 }
      $facts["$($state[0]) has Stop"] = [bool](Btn $h "Stop")
      Picture $h "call-$($state[0])"
    }
    $facts["no other app's call can be recorded meanwhile"] = -not (Btn $h "Yes, record this call")
    Request "timeline now recording-still-on"
    [void](Wait-Shown $h { param($w) [bool](Btn $w "Still on the call") } "its button")
    Click-El (Btn $h "Still on the call"); Mouse-Away
    $facts["Still on the call goes to the engine, once"] = (Heard-Exactly "still-on-the-call" 1)
    Check-All "call-warnings" "What is wrong with a recording stands at the top, in words" $facts
    Request "timeline now listening"
  }

  Try-Check "H" "call-over" "A call that is over says what is missing and why it ended, and is deleted whole, with Undo" {
    Fresh-Page $h "call-over"
    $call = "Call in Discord, 7:32 - 8:14 PM, 42 min"
    [void](Wait-Shown $h { param($w) [bool](Btn $w $call) } "the call")
    Picture $h "call-over-closed"
    [void](Tab-To $h $call)
    Press Enter
    $opened = [bool](Wait-Shown $h { param($w) [bool](@(Find-All $w "ListItem" | Where-Object { $_.Current.Name -like "Them, 7:32:08, *" }).Count) } "its lines")
    Mouse-Away
    Picture $h "call-over-open"
    Dump-Tree $h "call-over"
    Click-El (Btn $h "More for Call in Discord"); Mouse-Away
    [void](Wait-Shown $h { param($w) [bool](Btn $w "Delete") } "the menu")
    Picture $h "call-menu"
    Click-El (Btn $h "Delete")
    $said = [bool](Wait-Shown $h { param($w) (Says $w "Call deleted, both sides.") } "the notice")
    $undo = Btn $h "Undo"
    Picture $h "call-deleted"
    $gone = -not (Btn $h $call)
    Click-El $undo; Mouse-Away
    $back = [bool](Wait-Shown $h { param($w) [bool](Btn $w $call) } "the call back")
    Check-All "call-over" "A call that is over says what is missing and why it ended, and is deleted whole, with Undo" ([ordered]@{
      "Enter opened it" = $opened
      "its menu deleted it, once" = (Heard-Exactly "delete-call" 1)
      "a notice says so" = $said
      "nothing of it is left" = $gone
      "Undo brought it back" = $back
    })
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    Fresh-Page $h "day"
    Click-El (Btn $h $TL_GARDEN_ROW)
    [void](Wait-Shown $h { param($w) [bool](Btn $w "Edit: $TL_DOOR") } "the phrases")
    Click-El (Find-El $h "Select: $TL_DOOR" "CheckBox"); Mouse-Away
    [void](Wait-Shown $h { param($w) [bool](Btn $w "Make a note") } "the bar")
    Dump-Tree $h "open"
    Picture $h "open"
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "ListItem", "List", "Group") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check-All "names" "Every control has a name a screen reader reads" ([ordered]@{
      "no control without a name" = @(($nameless.Count -eq 0), $(if ($nameless.Count) { $nameless -join "; " } else { "none nameless" }))
      "the list is named by its day" = [bool](Find-El $h "Timeline of Mon, Dec 28" "List")
      "the bar's buttons are there" = [bool]((Btn $h "Copy") -and (Btn $h "Delete") -and (Btn $h "More for the selected phrases"))
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in order, each in view, then leaves the page; Shift+Tab goes back" {
    Fresh-Page $h "day"
    $client = Client $h
    [void](Tab-To $h $TL_TAB_ORDER[0])
    $names = New-Object System.Collections.ArrayList; $stops = New-Object System.Collections.ArrayList
    $outOfView = New-Object System.Collections.ArrayList
    $f = Focused
    for ($i = 0; $i -le $TL_TAB_ORDER.Count; $i++) {
      if ($i -gt 0) { Press Tab; $f = Focused }
      [void]$names.Add($f.name); [void]$stops.Add((Short $f))
      if ($i -lt $TL_TAB_ORDER.Count -and -not (In-Client $f.rect $client)) { [void]$outOfView.Add("$(Short $f) at $($f.rect -join ',')") }
    }
    $back = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt $TL_TAB_ORDER.Count; $i++) { Press Tab @("Shift"); [void]$back.Add((Focused).name) }
    $want = $TL_TAB_ORDER + @("Minimize")
    $backWant = @($TL_TAB_ORDER); [array]::Reverse($backWant)
    Set-Content (Join-Path $out "tab-stops.txt") (@($stops) + @("back:") + @($back)) -Encoding utf8
    Check-All "tab-order" "Tab reaches every control in order, each in view, then leaves the page; Shift+Tab goes back" ([ordered]@{
      "Tab goes through the page in order, then to the title bar's Minimize" = @(((@($names) -join "|") -eq ($want -join "|")), (@($stops) -join " > "))
      "Shift+Tab goes back through the same stops" = @(((@($back) -join "|") -eq ($backWant -join "|")), (@($back) -join " > "))
      "every stop in view when focused" = @(($outOfView.Count -eq 0), $(if ($outOfView.Count) { $outOfView -join "; " } else { "all in view" }))
    }) "" "K"
  }

  Try-Check "H" "found" "The settings search leads to the page" {
    Open-Page $h "Home"
    Press K @("Ctrl"); Type-Keys "timeline"
    $found = [bool](Wait-Shown $h { param($w) [bool](@(Find-All $w "ListItem" | Where-Object { $_.Current.Name -like "*What was heard all day*" }).Count) } "the entry")
    Press Enter
    $there = try { [bool](Wait-Until "the Timeline page" { (Page-Title $h) -eq "Timeline" } 10) } catch { $false }
    Check-All "found" "The settings search leads to the page" ([ordered]@{
      "it finds What was heard all day" = $found
      "Enter opens the page" = $there
    })
  }
  Stop-Shell

  Try-Check "M" "memory" "Memory: the Timeline open, after reopening it five times, on another page, the window closed" {
    Start-Shell "memory"
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    Request "timeline scene day"
    Open-Page $hm "Timeline"
    $m0 = Sample "Timeline open (fixture engine), first"
    Open-Page $hm "About"; Open-Page $hm "Timeline"
    Mouse-Away; Start-Sleep -Seconds 2
    $m1 = Sample "Timeline open (fixture engine), after About once"
    for ($i = 0; $i -lt 5; $i++) { Open-Page $hm "About"; Open-Page $hm "Timeline" }
    Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "Timeline open after five reopenings"
    Open-Page $hm "About"; Mouse-Away; Start-Sleep -Seconds 2
    $m3 = Sample "About open (Timeline left)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    $over = @($m0, $m1, $m2, $m3 | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $TL_MEMORY_OPEN_MB })
    $growth = if ($null -ne $m1.privateWorkingSetMb -and $null -ne $m2.privateWorkingSetMb) { [math]::Round($m2.privateWorkingSetMb - $m1.privateWorkingSetMb, 2) } else { $null }
    Check-All "memory" "Memory: the Timeline open, after reopening it five times, on another page, the window closed" ([ordered]@{
      "at most $TL_MEMORY_OPEN_MB MB private working set with the window open" = @(($over.Count -eq 0), (($m0, $m1, $m2, $m3 | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB" }) -join "; "))
      "five reopenings added at most $TL_MEMORY_GROWTH_MB MB" = @(($null -ne $growth -and $growth -le $TL_MEMORY_GROWTH_MB), "$growth MB")
      "at most $TL_MEMORY_CLOSED_MB MB with the window closed" = @(($null -ne $m4.privateWorkingSetMb -and $m4.privateWorkingSetMb -le $TL_MEMORY_CLOSED_MB), "$($m4.privateWorkingSetMb) MB")
      "the window was gone after Close" = (-not $m4.windowExists)
    }) (($report.memory | ForEach-Object { "$($_.point): commit $($_.privateBytesMb) MB" }) -join "; ") "M"
  }
  Stop-Shell
}

# No log the shell wrote holds a word of what was said. (The trees, the
# pictures and the fixture's journal do: they are this proof's evidence.)
function Privacy-Check {
  Try-Check "P" "no-talk" "Nothing that was said in any log of the run" {
    $logs = @(Get-ChildItem -Recurse -File $work -Include *.log -ErrorAction SilentlyContinue)
    $holding = @(foreach ($file in $logs) { $text = [IO.File]::ReadAllText($file.FullName); foreach ($words in $TL_SAID) { if ($text.Contains($words)) { "$($file.Name): $words" } } })
    Check-All "no-talk" "Nothing that was said in any log of the run" ([ordered]@{
      "there are logs to read" = @(($logs.Count -ge 1), "$($logs.Count)")
      "none holds a word of the day" = @(($holding.Count -eq 0), ($holding -join ", "))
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
