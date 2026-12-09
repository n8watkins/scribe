# The Stage 4 proofs of the native Your data page (docs/PARITY.md, "Your
# data, behavior by behavior"), on a hosted Windows runner: the release
# exe's real window on the fixture Your data engine (`--frame-proof`: its
# settings and folders in memory, nothing opened, copied, cleared, exported
# or restored for real, every command it hears written to
# your-data-calls.txt), driven with real keys and mouse (SendInput) and read
# back through UI Automation and the screen.
#
#   D  every behavior of today's page: the four History settings, the
#      folders' open and copy buttons, the card's error line, "Last
#      transcript" and "All history" with its danger dialog, export and
#      restore with its dialog, by keyboard and by mouse;
#   K  every control reached by Tab in today's order and named for a
#      screen reader;
#   M  memory: the window open on Home, the page open, left, and the window
#      closed.
#
# With -Look it draws the page in each pictured state beside today's
# (-Today\your_data, from native/gallery/web/frame-capture.mjs --your-data)
# in Midnight and Daylight instead, and measures every box of the page
# against today's, edge by edge in device pixels (the native boxes from
# -NativeGeometry: tests/your_data_pictures.rs with
# SCRIBE_YOUR_DATA_PICTURES and SCRIBE_YOUR_DATA_FONT=system).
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
if ($env:GITHUB_ACTIONS -ne "true") { throw "your_data.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-your-data-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "your_data.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# The fixture's folders and files (src/pages/your_data/fixtures.rs).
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
  Open-Page $h "Your data"
  [void](Wait-Until "the folders" { Find-El $h "Data" "Group" } 10)
  Mouse-Away
}

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "your-data"
  $h = Wait-Window; Start-Sleep -Seconds 3
  [void](Bring-Front $h)
  Fresh-Page $h

  Try-Check "K" "names" "Every control and folder is named for a screen reader" {
    Dump-Tree $h "your-data"
    $want = @("Keep history", "Keep dictations for", "Keep notes for", "More", "Save audio clips", "Open data", "Open models", "Open logs",
      "Open failed recordings", "Copy path", "Last transcript", "All history", "Export format", "What to export", $EXPORT, $CHOOSE)
    $missing = @($want | Where-Object { -not (Control $h $_) })
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    # The folders are groups named after them (their path is their
    # accessible description, which UI Automation's HelpText does not
    # carry; tests/your_data.rs checks it headless).
    $rows = @(foreach ($n in @("Data", "Models", "Logs", "Failed recordings")) { if (Find-El $h $n "Group") { $n } })
    Check "K" "names" "Every control and folder is named for a screen reader" (Verdict ($missing.Count -eq 0 -and $nameless.Count -eq 0 -and $rows.Count -eq 4)) "missing: $(if ($missing.Count) { $missing -join ', ' } else { 'none' }); nameless: $(if ($nameless.Count) { $nameless -join '; ' } else { 'none' }); folder groups: $($rows -join ', ')"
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
    $want = @("Keep history", "Keep dictations for", "Keep notes for", "More", "Save audio clips", "Open data", "Copy path", "Open models", "Copy path",
      "Open logs", "Copy path", "Open failed recordings", "Copy path", "Last transcript", "All history", "Export format", "What to export", $EXPORT, $CHOOSE)
    $ok = ($names -join "|") -eq ($want -join "|")
    Check "K" "tab-order" "Tab reaches every control in today's order" (Verdict $ok) "from Keep history: $($stops -join ', ')"
    Set-Content (Join-Path $out "tab-stops.txt") $stops -Encoding utf8
  }

  Try-Check "D" "settings" "The History card's four settings, by mouse and keyboard, each reach the engine" {
    Fresh-Page $h
    Click-El (Control $h "Keep history"); $off = Heard "set historyEnabled=false"
    $note = [bool](Wait-Until "the Keep history note" { Has-Text $h "Keep history is off: new dictations aren't saved, notes still are." } 5)
    Press "Tab"; Press "Down"; $days = Heard "set historyRetentionDays=90"
    Press "Tab"; Press "Up"; $notes = Heard "set notesRetentionDays=365"
    Press "Tab"; Press "Enter"; Start-Sleep -Milliseconds 400
    # Opened, "More" gives way to the sentence after it.
    $more = -not (Control $h "More")
    Click-El (Control $h "Save audio clips"); $clips = Heard "set saveAudioClips=false"
    Press "Space"; $clipsBack = Heard "set saveAudioClips=true"
    Click-El (Control $h "Keep history"); $on = Heard "set historyEnabled=true"
    $ok = $off -and $note -and $days -and $notes -and $more -and $clips -and $clipsBack -and $on
    Check "D" "settings" "The History card's four settings, by mouse and keyboard, each reach the engine" (Verdict $ok) "Keep history off by click: $off (the note under two rows said in the tree: $note); Tab, Down: 90 days $days; Tab, Up: notes 365 days $notes; Tab, Enter opened More: $more; Save audio clips by click $clips and back by Space $clipsBack; Keep history on again $on"
  }

  Try-Check "D" "folders" "Each folder opens and copies its path, by mouse and keyboard" {
    Fresh-Page $h
    $opened = @(); foreach ($p in @(@("Open data", "data"), @("Open models", "models"), @("Open logs", "logs"), @("Open failed recordings", "failed"))) { Click-El (Btn $h $p[0]); if (Heard "open $($p[1])") { $opened += $p[1] } }
    $copies = @(Find-All $h "Button" | Where-Object { $_.Current.Name -eq "Copy path" } | Sort-Object { (Rect-Of $_).y })
    Click-El $copies[0]; $copied = Heard "copy $DATA_DIR"; $check = [bool](Btn $h "Path copied")
    Start-Sleep -Milliseconds 1900; $back = -not (Btn $h "Path copied")
    # Keyboard: from Open data, Tab and Space copy; Shift+Tab and Enter open.
    Click-El (Btn $h "Open data"); Press "Tab"; Press "Space"; $copiedKey = Heard "copy $DATA_DIR" 2
    Press "Tab" @("Shift"); Press "Enter"; $openKey = Heard "open data" 3
    $ok = $opened.Count -eq 4 -and $copied -and $check -and $back -and $copiedKey -and $openKey
    Check "D" "folders" "Each folder opens and copies its path, by mouse and keyboard" (Verdict $ok) "opened by click: $($opened -join ', '); copy: $copied, its check shown $check and gone after 1.6 s $back; by keyboard, copy $copiedKey and open $openKey"
  }

  Try-Check "D" "error" "A folder that cannot be opened: the card's error line with Refresh" {
    Fresh-Page $h
    Request "your-data fail $OPEN_FAILED"
    Click-El (Btn $h "Open data")
    $said = [bool](Wait-Until "the error line" { Has-Text $h $OPEN_FAILED } 10)
    Shot-Client $h "error" | ForEach-Object { $_.Dispose() }
    $before = Times "settings"; Click-El (Btn $h "Refresh"); $refresh = Heard "settings" ($before + 1)
    Check "D" "error" "A folder that cannot be opened: the card's error line with Refresh" (Verdict ($said -and $refresh)) "the line said '$OPEN_FAILED': $said; Refresh read the settings again: $refresh"
  }

  Try-Check "D" "deletes" "Last transcript, and All history with its danger dialog" {
    Fresh-Page $h
    Click-El (Btn $h "Last transcript"); $last = Heard "clear-last"
    Press "Tab"; Press "Enter"; Start-Sleep -Milliseconds 500
    $dialog = [bool](Find-El $h "Clear transcript history?" "Group"); $f = Focused
    Press "Escape"; Start-Sleep -Milliseconds 400
    $kept = -not (Find-El $h "Clear transcript history?" "Group") -and (Times "clear-history") -eq 0
    Click-El (Btn $h "All history"); Start-Sleep -Milliseconds 400; Press "Enter"
    $cleared = Heard "clear-history"; Start-Sleep -Milliseconds 400
    $closed = -not (Find-El $h "Clear transcript history?" "Group")
    $ok = $last -and $dialog -and $f.name -eq "Clear history" -and $kept -and $cleared -and $closed
    Check "D" "deletes" "Last transcript, and All history with its danger dialog" (Verdict $ok) "Last transcript by click: $last; Tab, Enter opened the dialog $dialog with $(Short $f) focused; Escape kept everything: $kept; a click and Enter cleared: $cleared and closed it: $closed"
  }

  Try-Check "D" "export" "Export asks for the format and scope chosen and says where it went" {
    Fresh-Page $h
    Click-El (Btn $h "Last transcript"); Press "Tab"; Press "Tab"; Press "Down"; Press "Tab"; Press "Down"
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

# ---- the look ------------------------------------------------------------------
$LOOK_SCENES = @("default", "history-off", "error", "exported", "restore", "restore-replace", "clear")
# The boxes of the default page compared edge by edge, counted, so that a
# selector that finds nothing (its box dropped on both sides) fails the
# check: 4 cards, 4 setting rows, 2 switches, 4 drop-downs, 4 folder rows, 8
# folder buttons, the delete row and its 2 buttons, 2 hints, 2 export rows,
# Export and Choose backup. Left out, as the default page has none of them:
# the card's error line (`dataError`), the result line (`status`) and the
# restore dialog (`dialog`, `dialogParts`); the pictures of the error,
# exported and restore scenes show those.
$YD_DEFAULT_BOX_COUNT = 35
$YD_LEFT_OUT = "dataError, status, dialog and dialogParts (none on the default page; pictured in the error, exported and restore scenes)"
# The memory ceilings, in MB of private working set: run 48217766817
# measured 8.53 on Home, 10.37 with the page open, 9.99 after leaving it and
# 5.43 with the window closed; about half as much again as headroom.
$YD_MEMORY_OPEN_MB = 16
$YD_MEMORY_CLOSED_MB = 8
function Look-Scene($h, [string]$scene) {
  Request "page Home"
  Request "your-data reset"
  Request "your-data dialogs choose"
  Request "your-data conflicts $(if ($scene -eq 'restore') { 'off' } else { 'on' })"
  Request "page Your data"
  Start-Sleep -Milliseconds 600
  switch ($scene) {
    "history-off" { Request "your-data keep-history off" }
    "error" { Request "your-data fail $OPEN_FAILED"; Request "your-data open 0" }
    "exported" { Request "your-data export" }
    "restore" { Request "your-data choose" }
    "restore-replace" { Request "your-data choose" }
    "clear" { Request "your-data clear" }
  }
}
# `{ cards: [[x, y, w, h], ...], dialogParts: { preview: [...] } }` as
# `{ "cards 0": [...], "dialogParts.preview": [...] }` (your_data-boxes.mjs).
function Flatten($g, [string]$prefix = "", $into = $null) {
  if ($null -eq $into) { $into = [ordered]@{} }
  if ($null -eq $g) { return $into }
  $isBox = { param($v) $v -is [array] -and $v.Count -eq 4 -and -not ($v[0] -is [array]) -and -not ($v[0] -is [psobject] -and $v[0].PSObject.Properties.Count) }
  foreach ($p in $g.PSObject.Properties) {
    $name = if ($prefix) { "$prefix.$($p.Name)" } else { $p.Name }
    $v = $p.Value
    if ($null -eq $v) { continue }
    if (& $isBox $v) { $into[$name] = @($v | ForEach-Object { [double]$_ }) }
    elseif ($v -is [array]) { for ($i = 0; $i -lt $v.Count; $i++) { if ($v[$i] -and (& $isBox $v[$i])) { $into["$name $i"] = @($v[$i] | ForEach-Object { [double]$_ }) } } }
    elseif ($v -is [psobject]) { [void](Flatten $v $name $into) }
  }
  $into
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int]($fac * 100)
  $todayDir = Join-Path $Today "your_data"
  # The baseline pictures today's page at 100 and 150 percent only (the
  # 125 percent capture is History's alone); at 125 there is no look.
  if (-not (Test-Path $todayDir) -and $pct -eq 125) { Not-Compared "no picture of today's page at 125%: the baseline takes them at 100 and 150 percent"; return }
  $failedFile = Join-Path $todayDir "capture-failed.txt"
  if (Test-Path $failedFile) {
    $why = (Get-Content -Raw $failedFile).Trim()
    Check "L" "your-data-look-$pct" "The Your data page beside today's, at $pct%" "fail" "today's page could not be pictured: $why"
    Check "L" "your-data-boxes-$pct" "Every box of the page within one device pixel of today's, at $pct%" "fail" "today's page could not be pictured: $why"
    return
  }
  $geoFile = Join-Path $todayDir "geometry.json"
  $tg = if (Test-Path $geoFile) { Get-Content -Raw $geoFile | ConvertFrom-Json } else { $null }
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
  Request "size $Width $Height"
  Request "badge off"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 600
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $toPx = { param($b) if (-not $b) { return $null }; @([int][math]::Floor($b[0] * $fac), [int][math]::Floor($b[1] * $fac), [int][math]::Ceiling($b[2] * $fac), [int][math]::Ceiling($b[3] * $fac)) }
  $pairs = New-Object System.Collections.ArrayList
  foreach ($theme in @("midnight", "daylight")) {
    Request "theme $theme"
    foreach ($scene in $LOOK_SCENES) {
      Look-Scene $h $scene
      [void](Bring-Front $h); Mouse-Away; Start-Sleep -Milliseconds 1200
      $nb = Shot-Client $h "look-$pct\native-$scene-$theme"
      $tf = Join-Path $todayDir "$scene-$theme.png"
      $pair = [ordered]@{ scene = $scene; theme = $theme; scale = $pct; native = @($nb.Width, $nb.Height) }
      if (Test-Path $tf) {
        $tb = [Drawing.Bitmap]::FromFile($tf)
        $pair.today = @($tb.Width, $tb.Height)
        $tw = $tb.Width; $th = $tb.Height
        $regions = [ordered]@{
          whole = @(0, 0, $tw, $th)
          page = @([int][math]::Round(190 * $fac), [int][math]::Round(32 * $fac), ($tw - [int][math]::Round(190 * $fac)), ($th - [int][math]::Round(32 * $fac)))
        }
        $g = if ($tg) { $tg.$scene } else { $null }
        if ($g) {
          $names = @("history", "device", "export", "restore")
          for ($i = 0; $i -lt $g.cards.Count; $i++) { if ($g.cards[$i]) { $regions[$names[$i]] = & $toPx $g.cards[$i] } }
          if ($g.dialog) { $regions.dialog = & $toPx $g.dialog }
        }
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
      # Box by box, the default page in Midnight: the native boxes as Slint
      # lays them out in the shell's own font at this scale and size
      # (tests/your_data_pictures.rs), today's from its CSS boxes, both in
      # device pixels.
      if ($theme -eq "midnight" -and $scene -eq "default" -and $g) {
        $ngFile = Join-Path $NativeGeometry "default-geometry-$pct.json"
        if ($NativeGeometry -and (Test-Path $ngFile)) {
          $n = Flatten (Get-Content -Raw $ngFile | ConvertFrom-Json)
          $t = Flatten $g
          $eb = [ordered]@{}; $eworst = 0.0; $ewhere = ""; $emissing = @()
          foreach ($k in $t.Keys) {
            $nbx = $n[$k]; $tbx = $t[$k]
            if (-not $nbx) { $emissing += $k; continue }
            $ne = @(($nbx[0] * $fac), ($nbx[1] * $fac), (($nbx[0] + $nbx[2]) * $fac), (($nbx[1] + $nbx[3]) * $fac))
            $te = @(($tbx[0] * $fac), ($tbx[1] * $fac), (($tbx[0] + $tbx[2]) * $fac), (($tbx[1] + $tbx[3]) * $fac))
            $apart = @(0..3 | ForEach-Object { [math]::Round($ne[$_] - $te[$_], 2) })
            foreach ($a in $apart) { if ([math]::Abs($a) -gt $eworst) { $eworst = [math]::Abs($a); $ewhere = $k } }
            $eb[$k] = [ordered]@{ native = @($ne | ForEach-Object { [math]::Round($_, 2) }); today = @($te | ForEach-Object { [math]::Round($_, 2) }); apart = $apart }
          }
          $report.look["boxes$pct"] = [ordered]@{ worstDevicePx = $eworst; worstBox = $ewhere; unmeasured = $emissing; todayBoxes = $t.Count; nativeBoxes = $n.Count; compared = $eb.Count; expected = $YD_DEFAULT_BOX_COUNT; parts = $eb }
        }
      }
      $nb.Dispose()
      if ($scene -in @("restore", "restore-replace", "clear")) { Press "Escape" }
      [void]$pairs.Add($pair)
      Log ("look $pct% $scene ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 6))
    }
  }
  $report.look["your_data$pct"] = $pairs
  $missing = @($pairs | Where-Object { $_.missing })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  Check "L" "your-data-look-$pct" "The Your data page beside today's, at $pct%" (Verdict ($missing.Count -eq 0 -and $pairs.Count -eq 2 * $LOOK_SCENES.Count)) "every scene pictured on both sides ($($pairs.Count) of $(2 * $LOOK_SCENES.Count) pairs, side by side under look-$pct); the shares below are report-only, with no pass line: Chromium's and Slint's text antialiasing differ on every glyph, so a share measures the fonts more than the layout, which the boxes check holds to one device pixel. Share of pixels more than 24 of 255 apart in a channel, per region: $said"
  $boxes = $report.look["boxes$pct"]
  $boxSaid = if ($boxes) { (@($boxes.parts.Keys) | ForEach-Object { "$_ $($boxes.parts[$_].apart -join '/')" }) -join "; " } else { "no boxes measured" }
  $boxesCounted = $boxes -and $boxes.todayBoxes -eq $YD_DEFAULT_BOX_COUNT -and $boxes.compared -eq $YD_DEFAULT_BOX_COUNT
  Check "L" "your-data-boxes-$pct" "Every box of the page within one device pixel of today's, at $pct%" (Verdict ($boxesCounted -and $boxes.unmeasured.Count -eq 0 -and $boxes.worstDevicePx -le 1.05)) "$(if ($boxes) { "$($boxes.compared) of $YD_DEFAULT_BOX_COUNT boxes compared (today's $($boxes.todayBoxes), native $($boxes.nativeBoxes))" } else { "0 of $YD_DEFAULT_BOX_COUNT boxes compared" }); left out: $YD_LEFT_OUT; worst edge $(if ($boxes) { "$($boxes.worstDevicePx) device px ($($boxes.worstBox))" }); per box, left/top/right/bottom apart in device px: $boxSaid$(if ($boxes -and $boxes.unmeasured.Count) { '; not measured: ' + ($boxes.unmeasured -join ', ') })"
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
