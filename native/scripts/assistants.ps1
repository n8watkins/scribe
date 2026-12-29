# The proofs of the native Assistants page (docs/ASSISTANT-ACCESS.md, section
# 7), on a hosted Windows runner: the release exe's real window on the
# fixture engine (`--frame-proof`: invented assistants and notes, nothing
# added, copied, opened or deleted for real, every command it hears written
# to assistants-calls.txt, a key never), started with `--unfinished-pages` as
# no user's copy shows the page yet. Driven with real keys and mouse
# (SendInput) and read back through UI Automation and the screen.
#
#   H  the page empty and with four assistants; adding one by keyboard, the
#      row turning to Connected by itself; a waiting one's setup copied
#      again with a new key; Everything asked first, and the level put back
#      on cancel; Disconnect asked first; Open and Undo with its answers;
#      Review opening Words at its Suggestions card;
#      the taken connection; and a copy without the flag has no such page;
#   K  every control named, and the Tab order there and back;
#   P  no key in any evidence, tree, journal or log of the run;
#   M  memory: the page open, reopened five times, left, and the window
#      closed.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\assistants.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out assistants-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "assistants-out",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "assistants.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-assistants-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
$LOG_NAME = "assistants.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
# Named as a screen reader names them (tests/assistants.rs checks the same).
$AS_FLAG = @("--unfinished-pages")
$AS_ADD = "Add assistant"
$AS_KIND = "Which assistant?"
$AS_WAITING = "Waiting for its first start"
$AS_COPIED = "Copied. Paste it into a terminal, then start a new chat."
$AS_KEEP = "This text holds a private key. Don't share it."
$AS_TAKEN = "Assistants can't connect to this Scribe, because another program is using its connection. Close that program, then restart Scribe."
$AS_BACKED_UP = "Note removed. It was already backed up, so a copy stays in your GitHub history."
# The Tab order with one assistant connected (fixtures::Scene::One).
$AS_TAB_ORDER = @($AS_ADD, "Disconnect Claude Code", "Claude Code: Dictations", "Claude Code: Notes",
  "Open the note Site launch", "Undo: remove the note Site launch", "Review: Claude Code suggested 3 replacements")
# Every key the fixture makes starts with this (fixtures.rs, next_key).
$AS_KEY = "fixture-key-"
# The memory ceilings, in MB of private working set, as Local AI's.
$AS_MEMORY_OPEN_MB = 20
$AS_MEMORY_CLOSED_MB = 8
$AS_MEMORY_GROWTH_MB = 2

function Calls { $f = Join-Path $script:dataDir "assistants-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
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
function Has-Group($h, [string]$name) { [bool](Find-El $h $name "Group") }
function Level-Of($h, [string]$name) { "$((Describe (Find-El $h $name "ComboBox")).value)" }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# The page opened fresh on `$scene`, so its state starts over.
function Fresh-Page($h, [string]$scene) {
  Open-Page $h "Home"
  Request "assistants scene $scene"
  Request "assistants unreachable off"
  Request "assistants backed-up off"
  Open-Page $h "Assistants"
  [void](Wait-Shown $h { param($w) [bool](Btn $w $AS_ADD) } "the Add assistant button" 15)
  Mouse-Away
}
function In-Client($rect, $client) { $rect[0] -ge $client.x - 1 -and $rect[1] -ge $client.y - 1 -and ($rect[0] + $rect[2]) -le ($client.x + $client.w + 1) -and ($rect[1] + $rect[3]) -le ($client.y + $client.h + 1) }
function Picture($h, [string]$name) { Shot-Client $h $name | ForEach-Object { $_.Dispose() } }

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "assistants" "" $AS_FLAG
  $h = Wait-Window; Start-Sleep -Seconds 3
  Request "size 1120 760"
  [void](Bring-Front $h)

  Try-Check "H" "empty" "With no assistant the page says so, and what connecting one means" {
    Fresh-Page $h "empty"
    Dump-Tree $h "empty"
    Picture $h "empty"
    Check-All "empty" "With no assistant the page says so, and what connecting one means" ([ordered]@{
      "the two cards" = [bool]((Has-Group $h "Connected assistants") -and (Has-Group $h "Activity"))
      "what it is for" = (Says $h "Let Claude, Codex and others on this PC use your dictations and notes.")
      "no assistant can use Scribe" = (Says $h "No assistant can use Scribe. Add one to search your dictations, save notes and fix words from a chat.")
      "who gets what is read" = (Says $h "What an assistant reads is sent to the company that runs it. Any connected assistant can also see your word lists.")
      "nothing done yet, and how long the list is kept" = [bool]((Says $h "Nothing yet.") -and (Says $h "Scribe keeps this list for 30 days."))
    })
  }

  Try-Check "H" "add" "Adding one by keyboard: named by its kind, its setup copied, and Connected by itself once it starts" {
    [void](Tab-To $h $AS_ADD)
    Press Enter
    $asked = Wait-Shown $h { param($w) [bool](Has-Group $w "Add an assistant") } "the dialog"
    $first = Focused
    Press Down; Press Down
    $kind = Level-Of $h $AS_KIND
    Press Tab; $named = Focused
    Picture $h "add"
    Press Enter
    $added = Heard-Exactly "add Codex" 1
    $copied = Heard-Exactly "copy-setup codex" 1
    $told = Wait-Shown $h { param($w) [bool]((Says $w $AS_COPIED) -and (Says $w $AS_KEEP)) } "what to do with the text"
    $waits = Says $h $AS_WAITING
    $done = Focused
    Dump-Tree $h "setup"
    Picture $h "setup"
    Request "assistants hello Codex"
    $connected = Wait-Shown $h { param($w) [bool]((Says $w "Connected") -and (Says $w "Connected - not used yet")) } "Connected"
    Press Enter
    $closed = Wait-Shown $h { param($w) [bool](-not (Has-Group $w "Connect Codex")) } "the dialog to close"
    $back = Focused
    $levels = "$(Level-Of $h 'Codex: Dictations'), $(Level-Of $h 'Codex: Notes')"
    Check-All "add" "Adding one by keyboard: named by its kind, its setup copied, and Connected by itself once it starts" ([ordered]@{
      "Enter on Add assistant opened the dialog, on the kind" = @([bool]($asked -and $first.name -eq $AS_KIND), (Short $first))
      "Down twice chose Codex" = @(($kind -eq "Codex"), $kind)
      "and the name followed; Tab reached it" = @([bool]($named.name -eq "Name" -and $named.value -eq "Codex"), "$(Short $named) = '$($named.value)'")
      "Enter added it, once" = $added
      "and copied its setup, once" = $copied
      "the dialog says what to do with it, and to keep it private" = $told
      "it waits for the first start" = $waits
      "the focus is on Done" = @(($done.name -eq "Done"), (Short $done))
      "once it started, the dialog and the row say Connected with nothing pressed" = $connected
      "Enter closed the dialog" = $closed
      "the focus is back on Add assistant" = @(($back.name -eq $AS_ADD), (Short $back))
      "it starts with today only" = @(($levels -eq "Today only, Today only"), $levels)
    })
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    Fresh-Page $h "many"
    Dump-Tree $h "many"
    Picture $h "many"
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "ListItem", "List", "Group") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    $rows = @("Claude Code", "Codex", "Claude Desktop", "Claude Code in WSL" | Where-Object { Has-Group $h $_ })
    $states = @("Connected - last used 2 minutes ago", $AS_WAITING, "Connected - last used yesterday", "Connected - not used yet" | Where-Object { Says $h $_ })
    $again = @(Find-All $h "Button" | Where-Object { $_.Current.Name -like "Copy setup for *" } | ForEach-Object { $_.Current.Name })
    Check-All "names" "Every control has a name a screen reader reads" ([ordered]@{
      "no control without a name" = @(($nameless.Count -eq 0), $(if ($nameless.Count) { $nameless -join "; " } else { "none nameless" }))
      "each assistant is a group with its name" = @(($rows.Count -eq 4), ($rows -join ", "))
      "each says how it is doing" = @(($states.Count -eq 4), ($states -join ", "))
      "only the waiting one offers its setup" = @((($again -join "|") -eq "Copy setup for Codex"), ($again -join ", "))
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in order, each in view, then leaves the page; Shift+Tab goes back" {
    Fresh-Page $h "one"
    $client = Client $h
    [void](Tab-To $h $AS_TAB_ORDER[0])
    $names = New-Object System.Collections.ArrayList; $stops = New-Object System.Collections.ArrayList
    $outOfView = New-Object System.Collections.ArrayList
    $f = Focused
    for ($i = 0; $i -le $AS_TAB_ORDER.Count; $i++) {
      if ($i -gt 0) { Press Tab; $f = Focused }
      [void]$names.Add($f.name); [void]$stops.Add((Short $f))
      if ($i -lt $AS_TAB_ORDER.Count -and -not (In-Client $f.rect $client)) { [void]$outOfView.Add("$(Short $f) at $($f.rect -join ',')") }
    }
    $back = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt $AS_TAB_ORDER.Count; $i++) { Press Tab @("Shift"); [void]$back.Add((Focused).name) }
    $want = $AS_TAB_ORDER + @("Minimize")
    $backWant = @($AS_TAB_ORDER); [array]::Reverse($backWant)
    Set-Content (Join-Path $out "tab-stops.txt") (@($stops) + @("back:") + @($back)) -Encoding utf8
    Check-All "tab-order" "Tab reaches every control in order, each in view, then leaves the page; Shift+Tab goes back" ([ordered]@{
      "Tab goes through the page in order, then to the title bar's Minimize" = @(((@($names) -join "|") -eq ($want -join "|")), (@($stops) -join " > "))
      "Shift+Tab goes back through the same stops" = @(((@($back) -join "|") -eq ($backWant -join "|")), (@($back) -join " > "))
      "every stop in view when focused" = @(($outOfView.Count -eq 0), $(if ($outOfView.Count) { $outOfView -join "; " } else { "all in view" }))
    }) "" "K"
  }

  Try-Check "H" "everything" "Everything asks first: cancel puts the level back, Allow stores it" {
    Fresh-Page $h "one"
    [void](Tab-To $h "Claude Code: Dictations")
    $stored = Call-Count "set-level claude dictations everything"
    Press Down
    $asked = Wait-Shown $h { param($w) [bool](Has-Group $w "Let Claude Code read everything?") } "the question"
    $start = Focused
    Picture $h "everything"
    $during = Level-Of $h "Claude Code: Dictations"
    Press Enter
    $entered = Wait-Shown $h { param($w) [bool](-not (Has-Group $w "Let Claude Code read everything?")) } "the question to go"
    $refused = (Call-Count "set-level claude dictations everything") -eq $stored
    Press Down
    $second = Wait-Shown $h { param($w) [bool](Has-Group $w "Let Claude Code read everything?") } "the question a second time"
    Press Escape
    $gone = Wait-Shown $h { param($w) [bool](-not (Has-Group $w "Let Claude Code read everything?")) } "the question to go"
    $kept = Level-Of $h "Claude Code: Dictations"
    $f = Focused
    $none = (Call-Count "set-level claude dictations everything") -eq $stored
    Press Down
    $again = Wait-Shown $h { param($w) [bool](Btn $w "Allow") } "the question again"
    Click-El (Btn $h "Allow"); Mouse-Away
    $allowed = Heard-Exactly "set-level claude dictations everything" ($stored + 1)
    $now = Wait-Shown $h { param($w) [bool]((Level-Of $w "Claude Code: Dictations") -eq "Everything") } "Everything"
    Check-All "everything" "Everything asks first: cancel puts the level back, Allow stores it" ([ordered]@{
      "Down on Today only asked" = $asked
      "and the level still said Today only" = @(($during -eq "Today only"), $during)
      "it starts on Cancel" = @(($start.name -eq "Cancel"), (Short $start))
      "so Enter closed it and stored nothing" = @(($entered -and $refused), "closed: $entered, nothing stored: $refused")
      "Down asked once more" = $second
      "Escape closed the question" = $gone
      "the level is Today only" = @(($kept -eq "Today only"), $kept)
      "with the focus back on it" = @(($f.name -eq "Claude Code: Dictations"), (Short $f))
      "nothing was stored" = $none
      "Down asked again" = $again
      "Allow stored it, once" = $allowed
      "the level says Everything" = $now
    })
  }

  Try-Check "H" "new-key" "A waiting one's setup is copied again with a new key, which is asked first" {
    Fresh-Page $h "many"
    Click-El (Btn $h "Copy setup for Codex"); Mouse-Away
    $asked = Wait-Shown $h { param($w) [bool](Has-Group $w "Make a new key?") } "the question"
    $before = Call-Count "new-key codex"
    $copies = Call-Count "copy-setup codex"
    Picture $h "new-key"
    Click-El (Btn $h "New key"); Mouse-Away
    $made = Heard-Exactly "new-key codex" ($before + 1)
    $copied = Heard-Exactly "copy-setup codex" ($copies + 1)
    $told = Wait-Shown $h { param($w) [bool](Says $w $AS_COPIED) } "what to do with the text"
    Press Escape
    $closed = Wait-Shown $h { param($w) [bool](-not (Has-Group $w "Connect Codex")) } "the dialog to close"
    Check-All "new-key" "A waiting one's setup is copied again with a new key, which is asked first" ([ordered]@{
      "a click on Copy setup asked" = $asked
      "and made no key yet" = @(($before -eq 0), "$before")
      "New key made one" = $made
      "and copied the setup, once" = $copied
      "the dialog says what to do with it" = $told
      "Escape closed it" = $closed
    })
  }

  Try-Check "H" "disconnect" "Disconnect asks first, then the row goes and the page says so" {
    Fresh-Page $h "many"
    Click-El (Btn $h "Disconnect Codex"); Mouse-Away
    $asked = Wait-Shown $h { param($w) [bool](Has-Group $w "Disconnect Codex?") } "the question"
    $f = Focused
    Picture $h "disconnect"
    Press Escape; Start-Sleep -Milliseconds 500
    $none = (Call-Count "disconnect codex") -eq 0
    $stays = Has-Group $h "Codex"
    Click-El (Btn $h "Disconnect Codex"); Start-Sleep -Milliseconds 500
    Click-El (Btn $h "Disconnect"); Mouse-Away
    $left = Heard-Exactly "disconnect codex" 1
    $said = Wait-Shown $h { param($w) [bool](Says $w "Codex is disconnected.") } "the line"
    $gone = Wait-Shown $h { param($w) [bool](-not (Has-Group $w "Codex")) } "the row to go"
    Check-All "disconnect" "Disconnect asks first, then the row goes and the page says so" ([ordered]@{
      "a click asked, on Cancel" = @([bool]($asked -and $f.name -eq "Cancel"), (Short $f))
      "Escape disconnected nothing" = [bool]($none -and $stays)
      "Disconnect did, once" = $left
      "the page says so" = $said
      "the row is gone" = $gone
    })
  }

  Try-Check "H" "undo" "Open and Undo a saved note, with what Undo could not take back" {
    Fresh-Page $h "many"
    [void](Tab-To $h "Open the note Site launch")
    Press Enter
    $opened = Heard-Exactly "open-note note-12" 1
    Press Tab; Press Enter
    $undone = Heard-Exactly "undo-note note-12" 1
    $said = Wait-Shown $h { param($w) [bool](Says $w "Note removed.") } "the answer"
    $buttons = -not (Btn $h "Open the note Site launch") -and -not (Btn $h "Undo: remove the note Site launch")
    Press Tab; $next = Focused
    Request "assistants backed-up on"
    [void](Tab-To $h "Undo: remove the note Questions for the paint shop")
    Press Space
    $second = Wait-Shown $h { param($w) [bool](Says $w $AS_BACKED_UP) } "the longer answer"
    Picture $h "undone"
    Check-All "undo" "Open and Undo a saved note, with what Undo could not take back" ([ordered]@{
      "Enter on Open opened the note, once" = $opened
      "Tab, Enter on Undo removed it, once" = $undone
      "the row says so" = $said
      "and offers neither any more" = $buttons
      "Tab goes on from there" = @(($next.name -eq "Review: Claude Code suggested 3 replacements"), (Short $next))
      "one that was backed up says what stays on GitHub" = $second
    })
  }

  Try-Check "H" "review" "Review opens Words at the Suggestions card" {
    Request "words scene suggestions"
    Fresh-Page $h "many"
    [void](Tab-To $h "Review: Claude Code suggested 3 replacements")
    Press Enter
    $card = Wait-Shown $h { param($w) [bool](Has-Group $w "Suggestions") } "the Suggestions card"
    $title = Page-Title $h
    $rect = (Describe (Find-El $h "Suggestions" "Group")).rect
    $client = Client $h
    Picture $h "review"
    Check-All "review" "Review opens Words at the Suggestions card" ([ordered]@{
      "the page is Words" = @(($title -eq "Words"), $title)
      "the card is there" = $card
      "its top is in view" = @(($rect -and $rect[1] -ge $client.y -and $rect[1] -lt ($client.y + $client.h / 2)), "$($rect -join ',') in a window at $($client.x),$($client.y)")
    })
  }

  Try-Check "H" "unreachable" "Another program holding the connection is said in the card" {
    Fresh-Page $h "one"
    $before = Says $h $AS_TAKEN
    Request "assistants unreachable on"
    $said = Wait-Shown $h { param($w) [bool](Says $w $AS_TAKEN) } "the line"
    Picture $h "unreachable"
    Check-All "unreachable" "Another program holding the connection is said in the card" ([ordered]@{
      "not said before" = (-not $before)
      "said once it is so" = $said
    })
  }
  Stop-Shell

  Try-Check "M" "memory" "Memory: Assistants open, after reopening it five times, on another page, the window closed" {
    Start-Shell "memory" "" $AS_FLAG
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    Request "assistants scene many"
    Open-Page $hm "Assistants"
    $m0 = Sample "Assistants open (fixture engine), first"
    Open-Page $hm "About"; Open-Page $hm "Assistants"
    Mouse-Away; Start-Sleep -Seconds 2
    $m1 = Sample "Assistants open (fixture engine), after About once"
    for ($i = 0; $i -lt 5; $i++) { Open-Page $hm "About"; Open-Page $hm "Assistants" }
    Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "Assistants open after five reopenings"
    Open-Page $hm "About"; Mouse-Away; Start-Sleep -Seconds 2
    $m3 = Sample "About open (Assistants left)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    $over = @($m0, $m1, $m2, $m3 | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $AS_MEMORY_OPEN_MB })
    $growth = if ($null -ne $m1.privateWorkingSetMb -and $null -ne $m2.privateWorkingSetMb) { [math]::Round($m2.privateWorkingSetMb - $m1.privateWorkingSetMb, 2) } else { $null }
    Check-All "memory" "Memory: Assistants open, after reopening it five times, on another page, the window closed" ([ordered]@{
      "at most $AS_MEMORY_OPEN_MB MB private working set with the window open" = @(($over.Count -eq 0), (($m0, $m1, $m2, $m3 | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB" }) -join "; "))
      "five reopenings added at most $AS_MEMORY_GROWTH_MB MB" = @(($null -ne $growth -and $growth -le $AS_MEMORY_GROWTH_MB), "$growth MB")
      "at most $AS_MEMORY_CLOSED_MB MB with the window closed" = @(($null -ne $m4.privateWorkingSetMb -and $m4.privateWorkingSetMb -le $AS_MEMORY_CLOSED_MB), "$($m4.privateWorkingSetMb) MB")
      "the window was gone after Close" = (-not $m4.windowExists)
    }) (($report.memory | ForEach-Object { "$($_.point): commit $($_.privateBytesMb) MB" }) -join "; ") "M"
  }
  Stop-Shell

  Try-Check "H" "hidden" "A copy started without --unfinished-pages has no Assistants page" {
    Start-Shell "hidden"
    $hh = Wait-Window; Start-Sleep -Seconds 3
    [void](Bring-Front $hh)
    $backup = [bool](Entry $hh "GitHub backup")
    $entry = [bool](Entry $hh "Assistants")
    Press K @("Ctrl"); Type-Keys "assistants"; Start-Sleep -Milliseconds 800
    $found = @(foreach ($e in (All-Els $hh)) { try { $n = $e.Current.Name; if ($n -like "*Assistants*" -and (Type-Name $e) -ne "Edit") { $n } } catch {} })
    Picture $hh "hidden"
    Check-All "hidden" "A copy started without --unfinished-pages has no Assistants page" ([ordered]@{
      "the sidebar was read (GitHub backup is in it)" = $backup
      "it has no Assistants entry" = (-not $entry)
      "the search finds none" = @(($found.Count -eq 0), $(if ($found.Count) { $found -join "; " } else { "nothing so named" }))
    })
  }
  Stop-Shell
}

# No file the run wrote (its log, trees, the shell's logs, the engine's
# journal) nor the report holds a key the fixture made.
function Privacy-Check {
  Try-Check "P" "no-key" "No key in any evidence, tree, journal or log of the run" {
    $files = @(Get-ChildItem -Recurse -File $out -Include *.txt, *.log, *.json -ErrorAction SilentlyContinue)
    $journals = @(Get-ChildItem -Recurse -File $work -Include assistants-calls.txt, *.log -ErrorAction SilentlyContinue)
    $holding = @(foreach ($file in ($files + $journals)) { if ([IO.File]::ReadAllText($file.FullName).Contains($AS_KEY)) { $file.FullName.Replace($out, "<out>").Replace($work, "<work>") } })
    $made = @(foreach ($file in $journals) { if ($file.Name -eq "assistants-calls.txt") { Get-Content $file.FullName | Where-Object { $_ -like "add *" -or $_ -like "new-key *" } } }).Count
    Check-All "no-key" "No key in any evidence, tree, journal or log of the run" ([ordered]@{
      "no file of the run holds one" = @(($holding.Count -eq 0), "$(($files + $journals).Count) files read$(if ($holding.Count) { '; holding one: ' + ($holding -join ', ') })")
      "the report does not hold one" = (-not ($report | ConvertTo-Json -Depth 12).Contains($AS_KEY))
      "keys were made in this run" = @(($made -ge 2), "$made")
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
