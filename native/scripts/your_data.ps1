# The Stage 4 proofs of the native Your data page (docs/PARITY.md, "Your
# data, behavior by behavior"), on a hosted Windows runner: the release
# exe's real window on the fixture Your data engine (`--frame-proof`: its
# settings and sizes in memory, nothing opened, cleared, exported
# or restored for real, every command it hears written to
# your-data-calls.txt), driven with real keys and mouse (SendInput) and read
# back through UI Automation and the screen.
#
#   D  every behavior of the page: the History settings with the four times
#      text and audio are kept, an older install's among them, the folders'
#      open buttons, the card's error line, "Last transcript", "All audio"
#      and "All history" with their danger dialogs, export and restore with
#      its dialog, by keyboard and by mouse;
#   K  every control reached by Tab in today's order and named for a
#      screen reader;
#   M  memory: the window open on Home, the page open, left, and the window
#      closed.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\your_data.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out your_data-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "your_data-out",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "your_data.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-your-data-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Timeline", "Stats", "Transcribe a file", "Dictation", "Words", "Microphone", "Listening", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
$LOG_NAME = "your_data.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# The fixture's files (src/pages/your_data/fixtures.rs), and a folder for a
# made-up refusal.
$DATA_DIR = "C:\Users\you\AppData\Roaming\com.natkins.scribe"
$EXPORTED = "Exported to C:\Users\you\Documents\scribe-export-2026-12-08.md"
$BACKUP = "C:\Users\you\Documents\scribe-export-2026-12-01.json"
$OPEN_FAILED = "Could not open folder $DATA_DIR. Access is denied. (os error 5)"
# The buttons' names end in an ellipsis (U+2026). Windows PowerShell reads a
# script without a byte order mark in the system's code page, so the
# character is made here, never typed in this file.
$EXPORT = "Export" + [char]0x2026
$CHOOSE = "Choose backup" + [char]0x2026

# ---- the page ------------------------------------------------------------------
function Calls { $f = Join-Path $script:dataDir "your-data-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Heard([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the Your data engine to hear '$call'" { @(Calls | Where-Object { $_ -eq $call }).Count -ge $count } 10); $true } catch { $false }
}
function Times([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
# A control by its name: the element that is not the setting's group or a
# text (a switch is a button or a check box to UI Automation).
function Control($h, [string]$name) {
  foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -eq $name -and (Type-Name $e) -notin @("Group", "Text")) { return $e } } catch {} }
  $null
}
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# The page opened fresh on today's defaults (another page first, so its
# state starts over).
function Fresh-Page($h) {
  Open-Page $h "Home"
  Request "your-data reset"
  Request "your-data dialogs choose"
  Request "your-data conflicts on"
  Request "your-data past 0 0"
  Open-Page $h "Your data"
  [void](Wait-Until "the sizes" { Has-Text $h "118 GB free on C:" } 10)
  Mouse-Away
}
# What the four "Keep for" drop-downs show, in the page's order.
$TIMES = @("Keep dictation text for", "Keep dictation audio for", "Keep note text for", "Keep note audio for")
function Times-Shown($h) {
  (@(foreach ($n in $TIMES) { "$((Describe (Find-El $h $n "ComboBox")).value)" }) -join ", ")
}

# Every control of the page, in the order Tab reaches them.
$TAB_ORDER = @("Keep history") + $TIMES + @("Save audio", "Keep usage stats", "Open the audio folder", "Open the data folder", "Open the models folder", "Open the logs folder",
  "Open the failed recordings folder", "Delete usage stats", "Delete last transcript", "Delete all audio", "Delete all history", "Export format", "What to export", $EXPORT, $CHOOSE)

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "your-data"
  $h = Wait-Window; Start-Sleep -Seconds 3
  [void](Bring-Front $h)
  Fresh-Page $h

  Try-Check "K" "names" "Every control and folder is named for a screen reader" {
    Dump-Tree $h "your-data"
    $want = $TAB_ORDER
    $missing = @($want | Where-Object { -not (Control $h $_) })
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    # The folders are groups named after them.
    $rows = @(foreach ($n in @("Audio", "Text", "Models", "Logs", "Failed recordings")) { if (Find-El $h $n "Group") { $n } })
    Check "K" "names" "Every control and folder is named for a screen reader" (Verdict ($missing.Count -eq 0 -and $nameless.Count -eq 0 -and $rows.Count -eq 5)) "missing: $(if ($missing.Count) { $missing -join ', ' } else { 'none' }); nameless: $(if ($nameless.Count) { $nameless -join '; ' } else { 'none' }); folder groups: $($rows -join ', ')"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in today's order" {
    Fresh-Page $h
    Click-El (Control $h "Keep history"); [void](Heard "set historyEnabled=false")
    $stops = New-Object System.Collections.ArrayList
    [void]$stops.Add((Short (Focused)))
    for ($i = 0; $i -lt 30; $i++) {
      Press "Tab"; $f = Focused
      [void]$stops.Add((Short $f))
      if ($f.name -eq $CHOOSE -or $f.type -eq "(none)") { break }
    }
    $names = @($stops | ForEach-Object { ($_ -split " '", 2)[1].TrimEnd("'") })
    $ok = ($names -join "|") -eq ($TAB_ORDER -join "|")
    Check "K" "tab-order" "Tab reaches every control in today's order" (Verdict $ok) "from Keep history: $($stops -join ', ')"
    Set-Content (Join-Path $out "tab-stops.txt") $stops -Encoding utf8
  }

  Try-Check "D" "settings" "The History card's settings and four times, by mouse and keyboard, each reach the engine" {
    Fresh-Page $h
    Click-El (Control $h "Keep history"); $off = Heard "set historyEnabled=false"
    $note = [bool](Wait-Until "the Keep history note" { Has-Text $h "Keep history is off: new dictations aren't saved, notes still are." } 5)
    $first = Times-Shown $h
    Press "Tab"; Press "Up"; $text = Heard "set historyRetentionDays=365"
    Press "Tab"; Press "Down"; $audio = Heard "set historyAudioRetentionDays=90"
    Press "Tab"; Press "Up"; $notes = Heard "set notesRetentionDays=365"
    Press "Tab"; Press "Up"; $noteAudio = Heard "set notesAudioRetentionDays=7"
    $then = Times-Shown $h
    $shown = $first -eq "Forever, 30 days, Forever, 30 days" -and $then -eq "365 days, 90 days, 365 days, 7 days"
    Click-El (Control $h "Save audio"); $clips = Heard "set saveAudioClips=false"
    Press "Space"; $clipsBack = Heard "set saveAudioClips=true"
    Press "Tab"; Press "Space"; $stats = Heard "set keepUsageStats=false"
    Press "Space"; $stats = $stats -and (Heard "set keepUsageStats=true")
    Click-El (Control $h "Keep history"); $on = Heard "set historyEnabled=true"
    $ok = $off -and $note -and $text -and $audio -and $notes -and $noteAudio -and $shown -and $clips -and $clipsBack -and $stats -and $on
    Check "D" "settings" "The History card's settings and four times, by mouse and keyboard, each reach the engine" (Verdict $ok) "Keep history off by click: $off (its note in the tree: $note); by Tab and the arrows, dictation text $text and audio $audio, note text $notes and audio $noteAudio; shown before '$first', after '$then'; Save audio by click $clips and back by Space $clipsBack; Keep usage stats off and on by Tab and Space $stats; Keep history on again $on"
  }

  Try-Check "D" "old-install" "An older install's audio keeps its time when its text is kept forever" {
    Fresh-Page $h
    Open-Page $h "Home"; Request "your-data old-install"; Open-Page $h "Your data"
    [void](Wait-Until "the sizes" { Has-Text $h "118 GB free on C:" } 10)
    $first = Times-Shown $h
    Click-El (Control $h "Keep history"); [void](Heard "set historyEnabled=false" 3)
    Press "Tab"; Press "Down"; $stored = Heard "set historyRetentionDays=90 historyAudioRetentionDays=30 notesAudioRetentionDays=30"
    Press "Down"; Press "Down"; $forever = Heard "set historyRetentionDays=null"
    $then = Times-Shown $h
    $ok = $stored -and $forever -and $first -eq "30 days, 30 days, Forever, 30 days" -and $then -eq "Forever, 30 days, Forever, 30 days"
    Check "D" "old-install" "An older install's audio keeps its time when its text is kept forever" (Verdict $ok) "shown before '$first', after '$then'; the first change stored both audio times: $stored; text forever: $forever"
  }

  Try-Check "D" "shorter-audio" "A shorter time for audio that deletes something asks first" {
    Fresh-Page $h
    Request "your-data past 0 212"
    $title = "Delete the audio of dictations older than 7 days?"; $call = "set historyAudioRetentionDays=7"
    $had = Times $call
    # Keep history, then Tab to the text's time and the audio's.
    Click-El (Control $h "Keep history"); Press "Tab" @() 2; $box = Focused; Press "Up"
    $asked = [bool](Wait-Until "the question" { Find-El $h $title "Group" } 5); $f = Focused
    Shot-Client $h "shorter-audio" | ForEach-Object { $_.Dispose() }
    # A screen reader reads a dialog's message as the description of its group.
    $says = [bool](@(Uia-Elements $h | Where-Object { $_.name -eq $title -and $_.description -like "*212 recordings older than 7 days*The text of every dictation stays.*" }).Count)
    Press "Escape"; Start-Sleep -Milliseconds 400
    $shown = Times-Shown $h
    $kept = -not (Find-El $h $title "Group") -and (Times $call) -eq $had -and $shown -eq "Forever, 30 days, Forever, 30 days"
    Click-El (Control $h "Keep history"); Press "Tab" @() 2; Press "Up"
    [void](Wait-Until "the question again" { Find-El $h $title "Group" } 5)
    Press "Tab"; $red = Focused; Press "Enter"
    $stored = Heard $call ($had + 1); Start-Sleep -Milliseconds 400; $then = Times-Shown $h
    Request "your-data past 0 0"
    $ok = $box.name -eq "Keep dictation audio for" -and $asked -and $says -and $f.name -eq "Cancel" -and $kept -and $red.name -eq "Delete older audio" -and $stored -and $then -eq "Forever, 7 days, Forever, 30 days"
    Check "D" "shorter-audio" "A shorter time for audio that deletes something asks first" (Verdict $ok) "Up on $(Short $box) asked: $asked, with $(Short $f) focused, naming 212 recordings and that the text stays: $says; Escape stored nothing and still shows '$shown': $kept; asked again, Tab reached $(Short $red) and Enter stored it: $stored, now '$then'"
  }

  Try-Check "D" "folders" "Each folder opens, by mouse and keyboard" {
    Fresh-Page $h
    $opened = @(); foreach ($p in @(@("audio", "audio"), @("data", "text"), @("models", "models"), @("logs", "logs"), @("failed recordings", "failed"))) { Click-El (Btn $h "Open the $($p[0]) folder"); if (Heard "open $($p[1])") { $opened += $p[1] } }
    # Keyboard: Shift+Tab from the last to the logs, and Enter.
    Press "Tab" @("Shift"); Press "Enter"; $openKey = Heard "open logs" 2
    Check "D" "folders" "Each folder opens, by mouse and keyboard" (Verdict ($opened.Count -eq 5 -and $openKey)) "opened by click: $($opened -join ', '); the logs by keyboard: $openKey"
  }

  Try-Check "D" "error" "A folder that cannot be opened: the card's error line with Refresh" {
    Fresh-Page $h
    Request "your-data fail $OPEN_FAILED"
    Click-El (Btn $h "Open the data folder")
    $said = [bool](Wait-Until "the error line" { Has-Text $h $OPEN_FAILED } 10)
    Shot-Client $h "error" | ForEach-Object { $_.Dispose() }
    $before = Times "settings"; Click-El (Btn $h "Refresh"); $refresh = Heard "settings" ($before + 1)
    Check "D" "error" "A folder that cannot be opened: the card's error line with Refresh" (Verdict ($said -and $refresh)) "the line said '$OPEN_FAILED': $said; Refresh read the settings again: $refresh"
  }

  Try-Check "D" "deletes" "Last transcript, and All audio and All history with their danger dialogs" {
    Fresh-Page $h
    Click-El (Btn $h "Delete last transcript"); $last = Heard "clear-last"
    Press "Tab"; Press "Enter"; Start-Sleep -Milliseconds 500
    $asked = [bool](Find-El $h "Delete all dictation audio?" "Group"); $g = Focused
    Press "Escape"; Start-Sleep -Milliseconds 400
    $audioKept = -not (Find-El $h "Delete all dictation audio?" "Group") -and (Times "delete-audio") -eq 0
    Click-El (Btn $h "Delete all audio"); Start-Sleep -Milliseconds 400; Press "Tab"; Press "Enter"
    $audio = $asked -and $g.name -eq "Cancel" -and $audioKept -and (Heard "delete-audio"); Start-Sleep -Milliseconds 400
    Click-El (Btn $h "Delete last transcript"); Press "Tab"; Press "Tab"; Press "Enter"; Start-Sleep -Milliseconds 500
    $dialog = [bool](Find-El $h "Clear transcript history?" "Group"); $f = Focused
    Press "Escape"; Start-Sleep -Milliseconds 400
    $kept = -not (Find-El $h "Clear transcript history?" "Group") -and (Times "clear-history") -eq 0
    Click-El (Btn $h "Delete all history"); Start-Sleep -Milliseconds 400; Press "Tab"; Press "Enter"
    $cleared = Heard "clear-history"; Start-Sleep -Milliseconds 400
    $closed = -not (Find-El $h "Clear transcript history?" "Group")
    # The usage stats: kept by that clear, their own button, and the choice
    # in the clear's dialog (Tab from the confirm button, Space).
    $statsKept = (Times "delete-usage-stats") -eq 0
    Click-El (Btn $h "Delete usage stats"); Start-Sleep -Milliseconds 400
    $statsAsked = [bool](Find-El $h "Delete usage stats?" "Group"); $s = Focused
    Press "Tab"; Press "Enter"; $statsGone = Heard "delete-usage-stats"; Start-Sleep -Milliseconds 400
    Click-El (Btn $h "Delete all history"); Start-Sleep -Milliseconds 400
    Press "Tab"; Press "Tab"; $box = Focused; Press "Space"; Shot-Client $h "clear-stats" | ForEach-Object { $_.Dispose() }
    Press "Tab" @("Shift"); Press "Enter"; $both = (Heard "clear-history" 2) -and (Heard "delete-usage-stats" 2); Start-Sleep -Milliseconds 400
    $statsOk = $statsKept -and $statsAsked -and $s.name -eq "Cancel" -and $statsGone -and $box.name -eq "Also delete usage stats" -and $both
    $ok = $statsOk -and $last -and $audio -and $dialog -and $f.name -eq "Cancel" -and $kept -and $cleared -and $closed
    Check "D" "deletes" "Last transcript, and All audio and All history with their danger dialogs" (Verdict $ok) "Last transcript by click: $last; All audio asked $asked with $(Short $g) focused, Escape kept everything $audioKept, then a click, Tab and Enter deleted: $audio; All history by keyboard opened the dialog $dialog with $(Short $f) focused; Escape kept everything: $kept; a click, Tab and Enter cleared: $cleared and closed it: $closed; that kept the usage stats: $statsKept; their own button asked $statsAsked with $(Short $s) focused and deleted them: $statsGone; the clear's choice $(Short $box), ticked with Space, took them too: $both"
  }

  Try-Check "D" "export" "Export asks for the format and scope chosen and says where it went" {
    Fresh-Page $h
    Click-El (Btn $h "Delete last transcript"); Press "Tab"; Press "Tab"; Press "Tab"; Press "Down"; Press "Tab"; Press "Down"
    Click-El (Btn $h $EXPORT)
    $heard = Heard "export notes csv"
    $said = Has-Text $h "Exported to C:\Users\you\Documents\scribe-export-2026-12-08.csv"
    Request "your-data dialogs cancel"; Click-El (Btn $h $EXPORT); $asked = Heard "export notes csv" 2
    $quiet = -not (Has-Text $h "Exported to C:\Users\you\Documents\scribe-export-2026-12-08.csv")
    Request "your-data dialogs choose"
    Check "D" "export" "Export asks for the format and scope chosen and says where it went" (Verdict ($heard -and $said -and $asked -and $quiet)) "CSV and Notes only by keyboard, Export by click: $heard, said: $said; a cancelled save dialog asked $asked and said nothing: $quiet"
  }

  Try-Check "D" "restore" "Choose backup shows what it adds; Replace and Restore reach the engine" {
    Fresh-Page $h
    Click-El (Btn $h $CHOOSE); $read = Heard "preview-import"
    $dialog = [bool](Wait-Until "the restore dialog" { Find-El $h "Restore Scribe backup?" "Group" } 10)
    Shot-Client $h "restore" | ForEach-Object { $_.Dispose() }
    $f = Focused
    Press "Tab"; $box = Focused; Press "Space"; Start-Sleep -Milliseconds 300
    $renamed = [bool](Btn $h "Restore and replace")
    Press "Tab"; Press "Tab"; Press "Enter"
    $restored = Heard "restore $BACKUP replace=true fixture-fingerprint"
    $said = [bool](Wait-Until "the result line" { Has-Text $h "Restored 12 transcripts. Replaced 2 existing transcripts." } 10)
    Click-El (Btn $h $CHOOSE); Start-Sleep -Milliseconds 500; Press "Escape"; Start-Sleep -Milliseconds 400
    $escaped = -not (Find-El $h "Restore Scribe backup?" "Group")
    $ok = $read -and $dialog -and $f.name -eq "Restore" -and $box.name -eq "Replace existing transcript data" -and $renamed -and $restored -and $said -and $escaped
    Check "D" "restore" "Choose backup shows what it adds; Replace and Restore reach the engine" (Verdict $ok) "the backup read: $read, the dialog shown: $dialog with $(Short $f) focused; Tab reached $(Short $box), Space ticked it and the button became 'Restore and replace': $renamed; Tab, Tab, Enter restored with replace: $restored and said so: $said; Escape closed a second one: $escaped"
  }
  Stop-Shell

  Try-Check "M" "memory" "Memory: Home, the page open, left, the window closed" {
    Start-Shell "memory"
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    $m1 = Sample "window open on Home"
    Open-Page $hm "Your data"; Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "Your data open"
    Open-Page $hm "Home"; Mouse-Away; Start-Sleep -Seconds 3
    $m3 = Sample "after leaving Your data (Home open)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    $open = @($m1, $m2, $m3 | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $YD_MEMORY_OPEN_MB })
    $closedOver = $null -eq $m4.privateWorkingSetMb -or $m4.privateWorkingSetMb -gt $YD_MEMORY_CLOSED_MB
    $ok = $m2.windowExists -and -not $m4.windowExists -and $open.Count -eq 0 -and -not $closedOver
    Check "M" "memory" "Memory: Home, the page open, left, the window closed" (Verdict $ok) ("ceilings: $YD_MEMORY_OPEN_MB MB private working set with the window open, $YD_MEMORY_CLOSED_MB MB closed; " + (($report.memory | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB (commit $($_.privateBytesMb) MB)" }) -join "; "))
    Stop-Shell
  }
}

# The memory ceilings, in MB of private working set: run 48217766817
# measured 8.53 on Home, 10.37 with the page open, 9.99 after leaving it and
# 5.43 with the window closed; about half as much again as headroom.
$YD_MEMORY_OPEN_MB = 16
$YD_MEMORY_CLOSED_MB = 8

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
