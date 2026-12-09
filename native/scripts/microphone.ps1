# The Stage 4 proofs of the native Microphone page (docs/NATIVE-PHASE3.md,
# docs/PARITY.md "Microphone, behavior by behavior"), on a hosted Windows
# runner: the release exe's real window on the fixture Microphone engine
# (`--frame-proof`: two invented devices, no microphone, a "test clip" made
# of a quiet tone and a player that plays nothing, every command written to
# microphone-calls.txt), driven with real keys and mouse (SendInput) and read
# back through UI Automation and the screen.
#
#   H  every behavior of today's page: the device used and the badge, the
#      fallback note, no device, the devices failing with Refresh, choosing a
#      microphone by mouse and by keyboard, Record test and Play test with
#      their busy words, a refused test, the level meter, the three switches,
#      Advanced timing with its "Off because" notes, the millisecond fields
#      (digits only, kept within bounds, saved on Enter and on leaving),
#      "More", and a refused save with the page's error line;
#   K  every control named for a screen reader, and Tab through the page in
#      today's order;
#   M  memory: never opened, the page open, after a test, after leaving the
#      page and after closing the window.
#
# With -Look it draws the page in each pictured state beside today's
# (-Today\microphone, from native/gallery/web/frame-capture.mjs --microphone)
# in Midnight and Daylight instead, measures how far they differ, and
# compares the page's boxes edge by edge with today's (-NativeGeometry, from
# tests/microphone_pictures.rs with SCRIBE_MICROPHONE_FONT=system).
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\microphone.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out microphone-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "microphone-out",
  [switch]$Look,
  [string]$Today = "",
  [string]$Scale = "1",
  [int]$Width = 1120,
  [int]$Height = 760,
  [string]$NativeGeometry = "",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 2400
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "microphone.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-microphone-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "microphone.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
$LIST_FAILURE = "Scribe could not list the input devices."
$DEFAULT_NAME = "Default input device (Realtek(R) Audio)"
$HEADSET = "Headset Microphone (HyperX Cloud II)"
$FIELDS = @("Auto-stop pause length in milliseconds", "Pause length before splitting a phrase, in milliseconds",
  "Maximum phrase length before forced split, in milliseconds", "Minimum duration in milliseconds",
  "Length after which silence stops any recording, in milliseconds", "Hard stop length in milliseconds")

function Calls { $f = Join-Path $script:dataDir "microphone-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Count-Calls([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
function Heard([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the Microphone engine to hear '$call'" { (Count-Calls $call) -ge $count } 10); $true } catch { $false }
}
# The first element named `name` that is not plain text or a group: the
# switches' control type is whatever UI Automation makes of a switch.
function Control($h, [string]$name) {
  foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -eq $name -and (Type-Name $e) -notin @("Text", "Group", "TabItem")) { return $e } } catch {} }
  $null
}
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Enabled($e) { $e -and $e.Current.IsEnabled }
function Value($e) { "$((Describe $e).value)" }
function Toggled($e) {
  $p = $null
  if ($e -and $e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { return $p.Current.ToggleState -eq [Windows.Automation.ToggleState]::On }
  $null
}
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# Microphone opened fresh (Home first, so its state starts over) on a
# fixture scene.
function Fresh-Page($h, [string]$scene = "ready") {
  Open-Page $h "Home"
  Request "microphone $scene"
  Open-Page $h "Microphone"
  $badge = if ($scene -eq "failing") { "Needs attention" } else { "Ready" }
  [void](Wait-Until "the badge '$badge'" { Has-Text $h $badge } 10)
  Mouse-Away
}
function Inside($r, $box) { $r.x -ge $box.x - 1 -and $r.y -ge $box.y - 1 -and ($r.x + $r.w) -le ($box.x + $box.w + 1) -and ($r.y + $r.h) -le ($box.y + $box.h + 1) }

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "microphone"
  $h = Wait-Window; Start-Sleep -Seconds 3
  [void](Bring-Front $h)
  # Tall enough for the open "Advanced timing" (a control scrolled out of
  # the page is not in UI Automation's tree).
  Request "size 1120 1040"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Fresh-Page $h

  Try-Check "H" "input" "The Input card says the device a recording uses, with the badge" {
    Dump-Tree $h "microphone-ready"
    $combo = Find-El $h "Microphone" "ComboBox"
    $ok = (Has-Text $h "Ready") -and (Has-Text $h $DEFAULT_NAME) -and $combo -and (Value $combo) -eq $DEFAULT_NAME -and (Enabled (Btn $h "Record test")) -and -not (Enabled (Btn $h "Play test")) -and (Heard "microphones") -and (Heard "settings")
    Check "H" "input" "The Input card says the device a recording uses, with the badge" (Verdict $ok) "Ready: $(Has-Text $h 'Ready'); the line says the default: $(Has-Text $h $DEFAULT_NAME); the drop-down shows '$(Value $combo)'; Record test on: $(Enabled (Btn $h 'Record test')); Play test off before a test: $(-not (Enabled (Btn $h 'Play test')))"
  }

  Try-Check "H" "choose-keys" "The arrow keys on the drop-down choose a microphone, and the devices are read again" {
    Fresh-Page $h
    # Shift+Tab from the first switch (clicked off and on again): Play
    # test is off, so the stops back are Record test, then the drop-down.
    Click-El (Control $h "Silence trim"); [void](Heard "set silenceTrimEnabled=false")
    Click-El (Control $h "Silence trim"); [void](Heard "set silenceTrimEnabled=true"); Mouse-Away
    Press "Tab" @("Shift"); Press "Tab" @("Shift")
    $f = try { Wait-Until "the drop-down focused" { $x = Focused; if ($x.name -eq "Microphone") { $x } } 5 } catch { Focused }
    $reads = Count-Calls "microphones"
    Press "Down"; $one = Heard "set selectedMicId=default"
    Press "Down"; $two = Heard "set selectedMicId=usb"
    $reread = try { [void](Wait-Until "the devices read again" { (Count-Calls "microphones") -ge $reads + 2 } 10); $true } catch { $false }
    $shows = try { [void](Wait-Until "the headset's name" { Has-Text $h $HEADSET } 10); $true } catch { $false }
    Press "Up"; Press "Up"; $three = Heard "set selectedMicId=null"
    $shown = try { [void](Wait-Until "the drop-down back on the default" { (Value (Find-El $h "Microphone" "ComboBox")) -eq $DEFAULT_NAME } 10); $true } catch { $false }
    Check "H" "choose-keys" "The arrow keys on the drop-down choose a microphone, and the devices are read again" (Verdict ($f.name -eq "Microphone" -and $one -and $two -and $reread -and $shows -and $three -and $shown)) "Shift+Tab twice from the first switch reached $(Short $f); Down saved the Realtek device: $one, Down the headset: $two; the devices read again: $reread; the line says the headset: $shows; Up twice saved the default (null): $three, shown: $shown"
  }

  Try-Check "H" "choose-mouse" "Choosing a microphone with the mouse saves it" {
    Fresh-Page $h
    # Only a save made by this click counts (the keyboard check saved the
    # headset before).
    $before = Count-Calls "set selectedMicId=usb"
    Click-El (Find-El $h "Microphone" "ComboBox")
    $item = try { Wait-Until "the open list" { Find-Anywhere $h $HEADSET "ListItem" } 5 } catch { $null }
    if ($item) { Click-El $item }
    Mouse-Away
    $saved = Heard "set selectedMicId=usb" ($before + 1)
    $shows = $saved -and $(try { [void](Wait-Until "the headset's name" { Has-Text $h $HEADSET } 10); $true } catch { $false })
    # Whatever happened, the list is closed again: a click outside it.
    if (Find-Anywhere $h $HEADSET "ListItem") { $c = Client $h; Click-At ($c.x + 300) ($c.y + 50); Mouse-Away }
    Check "H" "choose-mouse" "Choosing a microphone with the mouse saves it" (Verdict ($item -and $saved -and $shows)) "the list opened: $([bool]$item); a click on the headset saved selectedMicId=usb: $saved; the line says it: $shows"
  }

  Try-Check "H" "fallback" "A saved microphone that is not connected: the default, and the note" {
    Fresh-Page $h "fallback"
    $note = "Your saved microphone isn't connected, so Scribe records with the default microphone instead."
    $ok = (Has-Text $h $note) -and (Has-Text $h "Realtek(R) Audio") -and (Value (Find-El $h "Microphone" "ComboBox")) -eq $DEFAULT_NAME
    Check "H" "fallback" "A saved microphone that is not connected: the default, and the note" (Verdict $ok) "the note: $(Has-Text $h $note); the line says 'Realtek(R) Audio': $(Has-Text $h 'Realtek(R) Audio')"
  }

  Try-Check "H" "none" "No input device: 'No microphone found'" {
    Fresh-Page $h "none"
    Check "H" "none" "No input device: 'No microphone found'" (Verdict (Has-Text $h "No microphone found")) "said: $(Has-Text $h 'No microphone found')"
  }

  Try-Check "H" "failing" "Devices that cannot be listed: Needs attention, the error line, Refresh lists again" {
    Fresh-Page $h "failing"
    $said = try { [void](Wait-Until "the list's error" { Has-Text $h $LIST_FAILURE } 10); $true } catch { $false }
    $off = -not (Enabled (Btn $h "Record test"))
    Request "microphone ready"
    Click-El (Btn $h "Refresh"); Mouse-Away
    $back = try { [void](Wait-Until "Ready again" { Has-Text $h "Ready" } 10); $true } catch { $false }
    Check "H" "failing" "Devices that cannot be listed: Needs attention, the error line, Refresh lists again" (Verdict ($said -and $off -and $back)) "the error said: $said; Record test off: $off; after Refresh: Ready $back"
  }

  Try-Check "H" "record-play" "Record test then Play test, with Testing... and Playing..., by mouse and by keyboard" {
    Fresh-Page $h
    Request "microphone-hold on"
    Click-El (Btn $h "Record test")
    $testing = try { [void](Wait-Until "Testing..." { Btn $h "Testing..." } 5); $true } catch { $false }
    $playOff = -not (Enabled (Btn $h "Play test"))
    Shot-Client $h "testing" | ForEach-Object { $_.Dispose() }
    Request "microphone-hold off"
    $recorded = Heard "record 1600"
    $playOn = try { [void](Wait-Until "Play test on" { Enabled (Btn $h "Play test") } 10); $true } catch { $false }
    # By keyboard: the click left the focus on Record test; Tab, Space.
    Request "microphone-player hold"
    Press "Tab"; $focus = Focused; Press "Space"
    $played = Heard "play 1.6"
    $playing = try { [void](Wait-Until "Playing..." { Btn $h "Playing..." } 5); $true } catch { $false }
    # By mouse, a fresh page: the clip ends and the button comes back.
    Request "microphone-player run"
    Fresh-Page $h
    Click-El (Btn $h "Record test"); Mouse-Away
    [void](Wait-Until "Play test on" { Enabled (Btn $h "Play test") } 10)
    Click-El (Btn $h "Play test"); Mouse-Away
    $again = Heard "play 1.6" 2
    $ended = try { [void](Wait-Until "Play test again after the clip" { Enabled (Btn $h "Play test") } 10); $true } catch { $false }
    Check "H" "record-play" "Record test then Play test, with Testing... and Playing..., by mouse and by keyboard" (Verdict ($testing -and $playOff -and $recorded -and $playOn -and $focus.name -eq "Play test" -and $played -and $playing -and $again -and $ended)) "Testing... while it records: $testing (Play test off: $playOff); the engine heard record 1600: $recorded; Play test on after: $playOn; Tab reached $(Short $focus), Space played: $played (Playing...: $playing); by mouse on a fresh page played again: $again and came back after the clip: $ended"
  }

  Try-Check "H" "record-fails" "A refused test says why, unless the engine already announced an off microphone" {
    Fresh-Page $h
    Request "microphone-record-fail recording_failed raw"
    Click-El (Btn $h "Record test"); Mouse-Away
    $words = "Recording failed. Check the selected microphone, then try again."
    $said = try { [void](Wait-Until "the error" { Has-Text $h $words } 10); $true } catch { $false }
    $attention = Has-Text $h "Needs attention"
    Click-El (Btn $h "Refresh"); Mouse-Away
    [void](Wait-Until "Ready" { Has-Text $h "Ready" } 10)
    Request "microphone-record-fail microphone_muted Your microphone is muted in Windows."
    $records = Count-Calls "record 1600"
    Click-El (Btn $h "Record test"); Mouse-Away
    # Asserted only once the test has ended (the fixture records 1.6 s):
    # the engine heard it and "Record test" is back.
    $heardIt = Heard "record 1600" ($records + 1)
    $ended = try { [void](Wait-Until "Record test back after the muted test" { Enabled (Btn $h "Record test") } 10); $true } catch { $false }
    $quiet = $heardIt -and $ended -and -not (Has-Text $h "Your microphone is muted in Windows.") -and (Has-Text $h "Ready")
    Check "H" "record-fails" "A refused test says why, unless the engine already announced an off microphone" (Verdict ($said -and $attention -and $quiet)) "a failed recording said '$words': $said (Needs attention: $attention); the muted test ran ($heardIt) and ended ($ended), then said nothing more: $quiet"
  }

  Try-Check "H" "level" "The engine's level moves the meter, and it rests when the recording ends" {
    Fresh-Page $h
    $meter = Find-El $h "Microphone level" "ProgressBar"
    $rest = Value $meter
    Request "microphone-level 0.6"
    $up = try { Wait-Until "the meter up" { $v = Value (Find-El $h "Microphone level" "ProgressBar"); if ($v -and $v -ne $rest) { $v } } 5 } catch { Value (Find-El $h "Microphone level" "ProgressBar") }
    Shot-Client $h "level" | ForEach-Object { $_.Dispose() }
    Request "microphone-rest"
    $down = try { Wait-Until "the meter at rest" { $v = Value (Find-El $h "Microphone level" "ProgressBar"); if ($v -eq $rest) { $v } } 5 } catch { Value (Find-El $h "Microphone level" "ProgressBar") }
    Check "H" "level" "The engine's level moves the meter, and it rests when the recording ends" (Verdict ($meter -and $up -ne $rest -and $down -eq $rest)) "at rest '$rest', at 0.6 '$up', after the recording '$down' (UI Automation's value of the meter)"
  }

  Try-Check "H" "switches" "The three switches save their setting, by mouse and by keyboard" {
    Fresh-Page $h
    Click-El (Control $h "Silence trim"); Mouse-Away
    $one = Heard "set silenceTrimEnabled=false"
    Press "Tab"; $f = Focused; Press "Space"
    $two = Heard "set silenceAutoStopEnabled=false"
    Press "Tab"; Press "Space"
    $three = Heard "set incrementalTranscriptionEnabled=false"
    Check "H" "switches" "The three switches save their setting, by mouse and by keyboard" (Verdict ($one -and $f.name -eq "Auto-stop on silence" -and $two -and $three)) "a click saved Silence trim off: $one; Tab reached $(Short $f), Space saved it off: $two; Tab, Space saved Live transcription off: $three"
  }

  Try-Check "H" "advanced" "Advanced timing opens, and says what turns its settings off" {
    # Live transcription and Auto-stop on silence are off from the check
    # before: the notes show.
    Press "Tab"; $f = Focused; Press "Enter"
    $open = try { [void](Wait-Until "the fields" { Find-El $h $FIELDS[5] "Edit" } 5); $true } catch { $false }
    Dump-Tree $h "microphone-advanced"
    $notes = (Has-Text $h "Off because Live transcription is off.") -and (Has-Text $h "Off because Auto-stop on silence is off.")
    $splitOff = -not (Enabled (Control $h "Split on pause")); $fieldOff = -not (Enabled (Find-El $h $FIELDS[0] "Edit"))
    Shot-Client $h "advanced-blocked" | ForEach-Object { $_.Dispose() }
    Check "H" "advanced" "Advanced timing opens, and says what turns its settings off" (Verdict ($f.name -eq "Advanced timing" -and $open -and $notes -and $splitOff -and $fieldOff)) "Tab reached $(Short $f), Enter opened it: $open; the notes: $notes; Split on pause off: $splitOff; Auto-stop pause off: $fieldOff"
  }

  Try-Check "H" "fields" "A field takes digits only, keeps within its bounds, saves on Enter and on leaving" {
    $hard = Find-El $h $FIELDS[5] "Edit"
    Click-El $hard; Press "A" @("Ctrl"); Type-Keys "12x"
    $typed = Value (Find-El $h $FIELDS[5] "Edit")
    $readable = Has-Text $h ([string][char]0x2248 + " 0 s")
    Press "Enter"
    $saved = Heard "set recordingCeilingMs=60000"
    $kept = Value (Find-El $h $FIELDS[5] "Edit")
    $shortest = Find-El $h $FIELDS[3] "Edit"
    Click-El $shortest; Press "A" @("Ctrl"); Type-Keys "500"; Press "Tab"
    $left = Heard "set minRecordingMs=500"
    Check "H" "fields" "A field takes digits only, keeps within its bounds, saves on Enter and on leaving" (Verdict ($typed -eq "12" -and $readable -and $saved -and $kept -eq "60000" -and $left)) "'12x' typed shows '$typed' (and 'about 0 s' under it: $readable); Enter saved the least, 60000: $saved, shown '$kept'; Shortest recording 500 saved on Tab: $left"
  }

  Try-Check "H" "more" "More shows the rest of a description, by keyboard and by mouse" {
    $mores = { @(foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -like "More about *" -and (Type-Name $e) -eq "Button") { $e.Current.Name } } catch {} }) }
    $count = @(& $mores).Count
    # The fields check left the focus on the link after Shortest
    # recording's field (Tab from it): Enter opens that one.
    $f = Focused; Press "Enter"
    $afterKey = try { Wait-Until "one link gone" { $m = @(& $mores); if ($m.Count -lt $count) { , $m } } 5 } catch { @(& $mores) }
    Click-El (Btn $h "More about Split on pause"); Mouse-Away
    $afterClick = try { Wait-Until "a second link gone" { $m = @(& $mores); if ($m.Count -lt $afterKey.Count) { , $m } } 5 } catch { @(& $mores) }
    $afterKey = @($afterKey); $afterClick = @($afterClick)
    # Slint passes no accessible description to UI Automation (HelpText is
    # empty, as the update button's in Stage 5), so the words themselves
    # are seen in the picture and each link's going is checked here.
    Shot-Client $h "more-open" | ForEach-Object { $_.Dispose() }
    $ok = $count -eq 5 -and $f.name -eq "More about Silence stops any recording after (ms)" -and $afterKey.Count -eq 4 -and $afterKey -notcontains $f.name -and $afterClick.Count -eq 3 -and $afterClick -notcontains "More about Split on pause"
    Check "H" "more" "More shows the rest of a description, by keyboard and by mouse" (Verdict $ok) "$count links, each 'More about <setting>'; Enter on $(Short $f) left $($afterKey.Count); a click on 'More about Split on pause' left $($afterClick.Count): $($afterClick -join ', ') (more-open.png)"
  }

  Try-Check "H" "save-error" "A refused save puts the switch back and shows the error line with Refresh" {
    Fresh-Page $h
    Request "microphone-fail The settings could not be saved."
    $before = Toggled (Control $h "Silence trim")
    Click-El (Control $h "Silence trim"); Mouse-Away
    $said = try { [void](Wait-Until "the error line" { Has-Text $h "The settings could not be saved." } 10); $true } catch { $false }
    $back = try { [void](Wait-Until "the switch back" { (Toggled (Control $h "Silence trim")) -eq $before } 5); $true } catch { $false }
    $reads = Count-Calls "settings"
    Click-El (Btn $h "Refresh"); Mouse-Away
    $again = Heard "settings" ($reads + 1)
    Check "H" "save-error" "A refused save puts the switch back and shows the error line with Refresh" (Verdict ($said -and $back -and $again)) "the line said it: $said; the switch went back: $back; Refresh read the settings again: $again"
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    Fresh-Page $h
    Click-El (Btn $h "Advanced timing"); Mouse-Away
    [void](Wait-Until "Advanced timing's fields" { Find-El $h $FIELDS[5] "Edit" } 5)
    $all = @(All-Els $h)
    $nameless = @(foreach ($e in $all) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "ListItem", "List", "Tab", "ProgressBar") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check "K" "names" "Every control has a name a screen reader reads" (Verdict ($all.Count -gt 0 -and $nameless.Count -eq 0)) "$($all.Count) elements read; $(if ($nameless.Count) { 'nameless: ' + ($nameless -join '; ') } else { 'none nameless' })"
  }

  Try-Check "K" "tab-order" "Tab reaches every control of the page in today's order" {
    # Advanced timing is open from the check before. From the sidebar's
    # search, Tab walks the sidebar and the top bar, then the page.
    Click-El (Find-El $h "Search settings" "Edit")
    $stops = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt 60; $i++) {
      Press "Tab"; $f = Focused
      [void]$stops.Add((Short $f))
      if ($f.name -eq "Minimize" -or $f.type -eq "(none)") { break }
    }
    $want = @("ComboBox 'Microphone'", "Button 'Record test'", "'Silence trim'", "'Auto-stop on silence'", "'Live transcription'", "Button 'Advanced timing'",
      "Edit '$($FIELDS[0])'", "Button 'More about Split on pause'", "'Split on pause'", "Button 'More about Pause before splitting (ms)'", "Edit '$($FIELDS[1])'",
      "Button 'More about Longest phrase (ms)'", "Edit '$($FIELDS[2])'", "Edit '$($FIELDS[3])'", "Button 'More about Silence stops any recording after (ms)'",
      "Edit '$($FIELDS[4])'", "Button 'More about Hard stop (ms)'", "Edit '$($FIELDS[5])'")
    $start = [array]::IndexOf(@($stops), "ComboBox 'Microphone'")
    $got = if ($start -ge 0) { @($stops | Select-Object -Skip $start -First $want.Count) } else { @() }
    # The switches' type is UI Automation's; their names are compared.
    $same = $got.Count -eq $want.Count
    if ($same) { for ($i = 0; $i -lt $want.Count; $i++) { if (-not ($got[$i] -eq $want[$i] -or ($want[$i].StartsWith("'") -and $got[$i].EndsWith(" $($want[$i])")))) { $same = $false } } }
    Set-Content (Join-Path $out "tab-stops.txt") $stops -Encoding utf8
    Check "K" "tab-order" "Tab reaches every control of the page in today's order" (Verdict $same) "the page's stops: $($got -join ', '); all stops in tab-stops.txt"
  }
  Stop-Shell

  # ---- memory ----
  Try-Check "M" "memory" "Memory: never opened, Microphone open, after a test, after leaving it, after closing" {
    Start-Shell "memory" "" @("--minimized")
    Start-Sleep -Seconds 12
    $m0 = Sample "window never opened (12 s after a sign-in start)"
    Second-Launch
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    $m1 = Sample "window open on Home"
    Open-Page $hm "Microphone"; [void](Wait-Until "Ready" { Has-Text $hm "Ready" } 10); Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "Microphone open"
    Click-El (Btn $hm "Record test"); Mouse-Away
    [void](Wait-Until "Play test on" { Enabled (Btn $hm "Play test") } 10)
    Click-El (Btn $hm "Play test"); Mouse-Away; Start-Sleep -Seconds 3
    $m3 = Sample "Microphone, after a test recorded and played"
    Open-Page $hm "Home"; Mouse-Away; Start-Sleep -Seconds 3
    $m4 = Sample "after leaving Microphone (Home open)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m5 = Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4, $m5)) { [void]$report.memory.Add($m) }
    $ok = $m0.privateWorkingSetMb -ne $null -and $m0.privateWorkingSetMb -le 2.6 -and -not $m5.windowExists -and $m2.windowExists
    # Judged: the never-opened shell at most 2.6 MB, the window there while
    # the page is open and gone after closing. The sizes in between are
    # report-only (no budget is set for an open page yet).
    Check "M" "memory" "Memory: never opened, Microphone open, after a test, after leaving it, after closing" (Verdict $ok) ("judged: never opened at most 2.6 MB, the window gone after closing; report-only: the rest. " + (($report.memory | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB (commit $($_.privateBytesMb) MB)" }) -join "; "))
    Stop-Shell
  }
}

# ---- the look ------------------------------------------------------------------
$LOOK_SCENES = @("default", "advanced", "blocked", "fallback", "error", "testing")
# How many of Box-Pairs' 28 boxes each scene compares, at the look's window
# size per scale (native-proofs.yml): the default scene builds no Advanced
# rows (8 parts, 3 rows, 3 switches); the advanced scene all but what lies
# below the window's bottom (Hard stop's row and field at 100 and 125%, and
# Silence stops' too at 150%'s 960 x 660). Any other count fails the check.
$BOXES_EXPECTED = @{ "default 100" = 14; "default 125" = 14; "default 150" = 14; "advanced 100" = 26; "advanced 125" = 26; "advanced 150" = 24 }
# The levels of the testing scene (tests/microphone_pictures.rs `LEVELS`),
# as the engine's level (RMS / 0.07).
$LEVELS = @(0.010, 0.022, 0.035, 0.050, 0.065, 0.040, 0.028, 0.055, 0.070, 0.045, 0.030, 0.060, 0.048, 0.025, 0.043)
function Look-Scene($h, [string]$scene) {
  Request "page Home"
  Request "microphone-hold off"
  # The fixture's scene first: the page reads it when it opens.
  $fixture = switch ($scene) { "fallback" { "fallback" } "error" { "failing" } default { "ready" } }
  Request "microphone $fixture"
  Request "page Microphone"
  $badge = if ($scene -eq "error") { "Needs attention" } else { "Ready" }
  [void](Wait-Until "'$badge'" { Has-Text $h $badge } 10)
  switch ($scene) {
    "advanced" { Click-El (Btn $h "Advanced timing") }
    "blocked" {
      Click-El (Control $h "Live transcription"); [void](Heard "set incrementalTranscriptionEnabled=false" ($script:liveOffs + 1)); $script:liveOffs++
      Click-El (Control $h "Auto-stop on silence"); [void](Heard "set silenceAutoStopEnabled=false" ($script:autoOffs + 1)); $script:autoOffs++
      Start-Sleep -Milliseconds 400
      Click-El (Btn $h "Advanced timing")
    }
    "testing" {
      Request "microphone-hold on"
      Click-El (Btn $h "Record test")
      foreach ($rms in $LEVELS) { Request ("microphone-level " + ($rms / 0.07).ToString([Globalization.CultureInfo]::InvariantCulture)) }
      Start-Sleep -Milliseconds 1500
    }
  }
}
# Today's boxes beside the native ones (the same pairs as
# gallery/web/microphone-scenes.mjs `pairs`).
function Box-Pairs($g, $n) {
  $p = [ordered]@{
    input = @($n.'Input (Groupbox)', $g.input); recording = @($n.'Recording (Groupbox)', $g.recording); badge = @($n.'InputBadge 0', $g.badge)
    meter = @($n.'Microphone level (ProgressIndicator)', $g.meter); select = @($n.'Microphone (Combobox)', $g.select)
    record = @($n.'Record test (Button)', $g.record); play = @($n.'Play test (Button)', $g.play); summary = @($n.'Advanced timing (Button)', $g.summary)
  }
  foreach ($name in @("Silence trim", "Auto-stop on silence", "Live transcription", "Auto-stop pause (ms)", "Split on pause", "Pause before splitting (ms)", "Longest phrase (ms)", "Shortest recording (ms)", "Silence stops any recording after (ms)", "Hard stop (ms)")) {
    $t = @($g.rows | Where-Object { $_.label -eq $name }) | Select-Object -First 1
    $p["row $name"] = @($n."$name (Groupbox)", $(if ($t) { $t.box }))
  }
  $i = 0
  foreach ($pair in @(@("Silence trim", 0), @("Auto-stop on silence", 1), @("Live transcription", 2), @("Split on pause", 4))) {
    $p["switch $($pair[0])"] = @($n."$($pair[0]) (Switch)", $g.toggles[$pair[1]])
  }
  $fields = @($g.fields | Where-Object { $_ })
  for ($i = 0; $i -lt $fields.Count; $i++) { $p["field $i"] = @($n."TextField $i", $fields[$i]) }
  $p
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int]($fac * 100)
  $todayDir = Join-Path $Today "microphone"
  $geoFile = Join-Path $todayDir "geometry.json"
  $tg = if (Test-Path $geoFile) { Get-Content -Raw $geoFile | ConvertFrom-Json } else { $null }
  $script:liveOffs = 0; $script:autoOffs = 0
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
  Request "size $Width $Height"
  Request "badge off"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 600
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $toPx = { param($b) if (-not $b) { return $null }; @([int][math]::Floor($b[0] * $fac), [int][math]::Floor($b[1] * $fac), [int][math]::Ceiling($b[2] * $fac), [int][math]::Ceiling($b[3] * $fac)) }
  $pairs = New-Object System.Collections.ArrayList
  $boxReports = [ordered]@{}
  foreach ($theme in @("midnight", "daylight")) {
    Request "theme $theme"
    foreach ($scene in $LOOK_SCENES) {
      Look-Scene $h $scene
      [void](Bring-Front $h); Mouse-Away; Start-Sleep -Milliseconds 1200
      $nb = Shot-Client $h "look-$pct\native-$scene-$theme"
      $tf = Join-Path $todayDir "$scene-$theme.png"
      $pair = [ordered]@{ scene = $scene; theme = $theme; scale = $pct; native = @($nb.Width, $nb.Height) }
      $g = if ($tg) { $tg.$scene } else { $null }
      if (Test-Path $tf) {
        $tb = [Drawing.Bitmap]::FromFile($tf)
        $pair.today = @($tb.Width, $tb.Height)
        $tw = $tb.Width; $th = $tb.Height
        $regions = [ordered]@{
          whole = @(0, 0, $tw, $th)
          page = @([int][math]::Round(190 * $fac), [int][math]::Round(32 * $fac), ($tw - [int][math]::Round(190 * $fac)), ($th - [int][math]::Round(32 * $fac)))
        }
        if ($g) { foreach ($k in @("input", "recording")) { if ($g.$k) { $regions[$k] = & $toPx $g.$k } } }
        $pair.differing = [ordered]@{}
        foreach ($k in $regions.Keys) {
          $r = $regions[$k]; if (-not $r) { continue }
          $d = [Px]::Diff($tb, $nb, $r[0], $r[1], $r[2], $r[3], 24).Split(",")
          $pair.differing[$k] = [ordered]@{ pixels = [int]$d[0]; of = [int]$d[1]; percent = if ([int]$d[1]) { [math]::Round(100.0 * [int]$d[0] / [int]$d[1], 2) } else { 0 }; maxChannelDelta = [int]$d[2] }
        }
        [Px]::SideBySide($tb, $nb, 24, (Join-Path $dir "pair-$scene-$theme.png"))
        Copy-Item $tf (Join-Path $dir "today-$scene-$theme.png")
        $tb.Dispose()
      } else {
        # frame-capture.mjs writes why it could not capture the page.
        $why = Join-Path $todayDir "capture-failed.txt"
        $pair.missing = "no picture of today's $scene in $theme$(if (Test-Path $why) { ': ' + (Get-Content -Raw $why) })"
      }
      # The page's boxes as Slint lays them out in the shell's own font at
      # this scale and size (tests/microphone_pictures.rs), edge by edge
      # against today's, in device pixels.
      if ($theme -eq "midnight" -and $g -and $scene -in @("default", "advanced")) {
        $ngFile = Join-Path $NativeGeometry "$scene-geometry-$pct.json"
        if ($NativeGeometry -and (Test-Path $ngFile)) {
          $ng = Get-Content -Raw $ngFile | ConvertFrom-Json
          $exact = Box-Pairs $g $ng
          $eb = [ordered]@{}; $eworst = 0.0; $ewhere = ""; $emissing = @(); $excused = @()
          foreach ($k in $exact.Keys) {
            $nb2 = $exact[$k][0]; $t = $exact[$k][1]
            # A row below the window's bottom: Slint leaves what a scroll
            # area hides out of the tree the boxes are read from.
            if (-not $nb2 -and $t -and ($t[1] + $t[3]) -gt $Height) { $excused += "${k}: below the window's bottom (today's ends at $([math]::Round($t[1] + $t[3], 1)) of $Height)"; continue }
            # Rows inside today's closed `details` (the default scene): the
            # native page does not build them, and Chromium keeps a box for
            # them under the summary.
            if (-not $nb2 -and $t -and ($t[2] -eq 0 -or $t[3] -eq 0)) { $excused += "${k}: today's box has no size (inside the closed Advanced timing)"; continue }
            if (-not $nb2 -and $t -and $scene -eq "default" -and $g.summary -and $t[1] -ge ($g.summary[1] + $g.summary[3] - 0.5)) { $excused += "${k}: under the closed Advanced timing (not built natively)"; continue }
            if (-not $nb2 -or -not $t) { $emissing += $k; continue }
            $n = @(($nb2[0] * $fac), ($nb2[1] * $fac), (($nb2[0] + $nb2[2]) * $fac), (($nb2[1] + $nb2[3]) * $fac))
            $d = @(($t[0] * $fac), ($t[1] * $fac), (($t[0] + $t[2]) * $fac), (($t[1] + $t[3]) * $fac))
            $apart = @(0..3 | ForEach-Object { [math]::Round($n[$_] - $d[$_], 2) })
            # The summary is as wide as its words ("Advanced timing" in
            # bold): its right edge is where the text ends, which the
            # accepted unhinted text moves (today's hinted advances shrink
            # as the scale grows: about 117.3, 116.3 and 115.7 px at 100,
            # 125 and 150 percent, the native text 117.6 at each). Its left,
            # top and bottom are compared; the right is reported.
            $edges = if ($k -eq "summary") { @(0, 1, 3) } else { @(0, 1, 2, 3) }
            foreach ($i in $edges) { if ([math]::Abs($apart[$i]) -gt $eworst) { $eworst = [math]::Abs($apart[$i]); $ewhere = $k } }
            $eb[$k] = [ordered]@{ native = @($n | ForEach-Object { [math]::Round($_, 2) }); today = @($d | ForEach-Object { [math]::Round($_, 2) }); apart = $apart; compared = $edges }
          }
          $want = $BOXES_EXPECTED["$scene $pct"]
          $boxReports[$scene] = [ordered]@{ worstDevicePx = $eworst; worstBox = $ewhere; compared = $eb.Count; expected = $want; of = $exact.Count; excused = $excused; unmeasured = $emissing; parts = $eb }
        }
      }
      $nb.Dispose()
      [void]$pairs.Add($pair)
      Log ("look $pct% $scene ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 6))
    }
  }
  Request "microphone-hold off"
  $report.look["microphone$pct"] = $pairs
  $report.look["boxes$pct"] = $boxReports
  $missing = @($pairs | Where-Object { $_.missing })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  # The verdict is that all 12 pictures exist; the pixel shares are
  # report-only (glyph rasterizing differs everywhere text is; the boxes
  # below are what is judged).
  Check "L" "microphone-look-$pct" "The Microphone page beside today's, at $pct% (all 12 pictures; pixel shares report-only)" (Verdict ($missing.Count -eq 0 -and $pairs.Count -eq 12)) "share of pixels more than 24 of 255 apart in a channel, per region (report-only): $said"
  $ok = $boxReports.Count -eq 2
  $boxSaid = @()
  foreach ($scene in $boxReports.Keys) {
    $b = $boxReports[$scene]
    if ($b.unmeasured.Count -or $b.worstDevicePx -gt 1.05 -or $b.compared -ne $b.expected) { $ok = $false }
    $boxSaid += "$scene $($b.compared) of $($b.of) boxes compared (expected $($b.expected)), worst $($b.worstDevicePx) device px ($($b.worstBox)); " + ((@($b.parts.Keys) | ForEach-Object { "$_ $($b.parts[$_].apart -join '/')" }) -join "; ") + $(if ($b.excused.Count) { "; excused: " + ($b.excused -join ", ") } else { "" }) + $(if ($b.unmeasured.Count) { "; not measured: " + ($b.unmeasured -join ", ") } else { "" })
  }
  Check "L" "microphone-boxes-$pct" "Every measured box of the page within one device pixel of today's, at $pct%" (Verdict $ok) "$(if ($boxSaid.Count) { $boxSaid -join ' | ' } else { 'no boxes measured' })"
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
