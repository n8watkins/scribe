# The Stage 4 proofs of the native GitHub backup page (docs/NATIVE-PHASE3.md,
# docs/PARITY.md "GitHub backup, behavior by behavior"), on a hosted Windows
# runner: the release exe's real window driven with real keys and mouse
# (SendInput) and read back through UI Automation and the screen.
#
# NOTHING HERE REACHES GITHUB. The shell runs with `--frame-proof`, which
# gives the page the fixture engine (pages::github_backup::fixtures): the
# account, the settings, the sign-in's code and the last backup are invented
# and kept in memory; a sign-in, a disconnect and a backup never touch
# GitHub, a browser, a token, the network or the credential store. Every
# command the page sends is written, one per line, to
# github-backup-calls.txt in the data folder, so a proof can tell exactly
# what a control did. The page is never run on the real engine here (it
# would read the credential store): the real engine is tested headless
# (tests/github_backup_engine.rs, with the store and the network cut off).
#
#   G  the page as today's on the fixture engine: its cards, rows, switches,
#      badges and health items, the engine asked once for each of its three
#      reads; the switches by mouse and by keyboard, the repository saved
#      when the field is left and cleared (which also turns the backups
#      off); "Sync now" with its result and with a failure; the sign-in
#      (the code to enter, Cancel, authorized, denied); Disconnect; a build
#      without a GitHub App client;
#   K  every control reached by Tab in today's order, each in view, and
#      every control named;
#   N  the shell started no process and opened no connection to another
#      machine, before, during and after the sign-in;
#   M  memory with the page open, after reopening it five times, on another
#      page and with the window closed;
#   P  no sign-in code, device code or token in any evidence, tree or log of
#      the run.
#
# Each action is preceded by a mark (the journal's length) and followed by
# the exact lines it added: a check that counts "at least one" is no check.
#
# With -Look it draws the page in each scene today's page is pictured in
# (-Today\github_backup, from native/gallery/web/frame-capture.mjs
# --github-backup) in Midnight and Daylight instead, beside today's, and
# compares every box named in gallery/web/github_backup-scenes.mjs (BOXES)
# with the native page's (tests/github_backup_pictures.rs with
# SCRIBE_GITHUB_BACKUP_PICTURES and SCRIBE_GITHUB_BACKUP_FONT=system): each
# within one device pixel, as many as the table counts for the scene, a
# missing or zero count failing; a picture taken while the window was still
# changing fails.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\github_backup.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out github_backup-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence), pictures, accessibility trees (a sign-in code replaced by its
# length) and the shell's logs. Exits 1 when a check failed, unless
# -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "github_backup-out",
  [switch]$Look,
  [string]$Today = "",
  [string]$Scale = "1",
  [int]$Width = 1120,
  [int]$Height = 760,
  # With -Look: the native page's exact boxes (tests/github_backup_pictures.rs
  # with SCRIBE_GITHUB_BACKUP_PICTURES and SCRIBE_GITHUB_BACKUP_FONT=system).
  [string]$NativeGeometry = "",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "github_backup.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-github-backup-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "github_backup.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
# What the fixture engine's connected scene shows (pages::github_backup::fixtures).
$GB_REPO = "n8watkins/scribe-notes"
$GB_LOGIN = "n8watkins"
$GB_GROUPS = @("Connection", "What to back up", "Backup status")
$GB_BUTTONS = @("Disconnect", "Sync now")
$GB_SWITCHES = @("Back up notes", "Back up all transcripts")
$GB_HEALTH = @("Readiness: *", "Coverage: *", "Last backup attempt: *")
# Today's Tab order from "Disconnect" on: the repository's "More" link, the
# field, the two switches, "Sync now", then the title bar's Minimize.
$GB_TAB_ORDER = @("Disconnect", "More about Repository", "GitHub repository", "Back up notes", "Back up all transcripts", "Sync now")
$GB_CODE = "WDJB-MJHT"
$GB_URI = "https://github.com/login/device"
$GB_FAILED = "GitHub returned 403 for n8watkins/scribe-notes."
$GB_DENIED = "GitHub said no (invented)"
# What must never be in any evidence of the run: the invented sign-in code
# (shown on screen, never written), the device code the fixture makes, and
# the start of every kind of GitHub token.
$GB_PRIVATE = @($GB_CODE, "invented-device-code", "ghp_", "gho_", "ghu_", "ghs_", "github_pat_")
# The memory ceilings, in MB of private working set, as Home's proof sets
# them for the same shell with one page open and the window closed; the
# reopening may add at most $GB_MEMORY_GROWTH_MB.
$GB_MEMORY_OPEN_MB = 20
$GB_MEMORY_CLOSED_MB = 8
$GB_MEMORY_GROWTH_MB = 2

function Calls { $f = Join-Path $script:dataDir "github-backup-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Mark { (Calls).Count }
# The journal's lines from the mark on.
function Since([int]$mark) { $all = @(Calls); if ($all.Count -gt $mark) { @($all[$mark..($all.Count - 1)]) } else { @() } }
function Count-Since([int]$mark, [string]$prefix) { @(Since $mark | Where-Object { $_ -eq $prefix -or $_.StartsWith("$prefix ") }).Count }
# Whether the engine heard `$prefix` at least `$count` times since the mark
# within 10 s.
function Heard([int]$mark, [string]$prefix, [int]$count = 1) {
  try { [void](Wait-Until "the GitHub backup engine to hear '$prefix'" { (Count-Since $mark $prefix) -ge $count } 10); $true } catch { $false }
}
# The lines since the mark once the journal has been quiet for 800 ms (a
# second, wrongly sent command would show), as one text.
function Quiet-Since([int]$mark) {
  $last = -1
  for ($i = 0; $i -lt 20; $i++) {
    $n = (Calls).Count
    if ($n -eq $last) { break }
    $last = $n; Start-Sleep -Milliseconds 800
  }
  (Since $mark) -join " | "
}
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
# The first Text whose name matches `$pattern` (a -like pattern), else $null.
function Text-Like($h, [string]$pattern) {
  foreach ($e in (Find-All $h "Text")) { try { if ($e.Current.Name -like $pattern) { return $e } } catch {} }
  $null
}
function Within([string]$what, [scriptblock]$test, [int]$seconds) { try { [void](Wait-Until $what $test $seconds); $true } catch { $false } }
function Within-Page($h, [string]$name) { try { [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10); $true } catch { $false } }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
function Enabled($e) { [bool]($e -and $e.Current.IsEnabled) }
# A switch: the control named after its setting (the row with the same name
# is a group, its words a text).
function Switch-El($h, [string]$name) {
  foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -eq $name -and (Type-Name $e) -in @("Button", "CheckBox")) { return $e } } catch {} }
  $null
}
function Is-On($e) {
  $p = $null
  if ($e -and $e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { return $p.Current.ToggleState -eq [Windows.Automation.ToggleState]::On }
  $null
}
function Wait-State($h, [string]$name, $want) { Within "'$name' to be $want" { (Is-On (Switch-El $h $name)) -eq $want } 5 }
function Field-Value($h) { $d = Describe (Find-El $h "GitHub repository" "Edit"); "$($d.value)" }
function Is-Private([string]$text) { foreach ($bit in $GB_PRIVATE) { if ($text -and $text.Contains($bit)) { return $true } }; $false }
# The accessibility tree, as Dump-Tree writes it, with a sign-in code
# replaced by its length.
function Page-Tree($h, $name) {
  $lines = foreach ($e in (All-Els $h)) {
    $d = Describe $e
    $n = if (Is-Private $d.name) { "(a sign-in code, $($d.name.Length) characters)" } else { $d.name }
    "{0} | '{1}' | said as: {2} | focusable: {3} | control view: {4} | {5}" -f $d.type, $n, $d.said, $d.focusable, $d.control, ($d.rect -join ",")
  }
  Set-Content (Join-Path $out "tree-$name.txt") $lines -Encoding utf8
}
function In-Client($rect, $client) { $rect[0] -ge $client.x - 1 -and $rect[1] -ge $client.y - 1 -and ($rect[0] + $rect[2]) -le ($client.x + $client.w + 1) -and ($rect[1] + $rect[3]) -le ($client.y + $client.h + 1) }

# The page in a fixture scene: another page first (the page reads the
# account when it opens), the scene's requests, then the page, once it shows
# what the scene is about.
function GB-Scene($h, [string]$scene) {
  Open-Page $h "Home"
  switch ($scene) {
    "connected" { Request "github-backup account connected" }
    "disconnected" { Request "github-backup account disconnected" }
    "unconfigured" { Request "github-backup account unconfigured" }
    "signing-in" { Request "github-backup account disconnected" }
    "synced" { Request "github-backup account connected" }
    "failed" { Request "github-backup account connected"; Request "github-backup last-failed" }
    "nothing-selected" { Request "github-backup account connected"; Request "github-backup nothing-selected" }
    default { throw "no GitHub backup scene '$scene'" }
  }
  Open-Page $h "GitHub backup"
  switch ($scene) {
    "disconnected" { [void](Wait-Until "Connect GitHub" { Btn $h "Connect GitHub" } 15) }
    "signing-in" {
      [void](Wait-Until "Connect GitHub" { Btn $h "Connect GitHub" } 15)
      Request "github-backup connect"
      [void](Wait-Until "the code to enter" { Find-El $h $GB_CODE "Text" } 15)
    }
    "unconfigured" { [void](Wait-Until "the unconfigured line" { Has-Text $h "This build isn't configured for GitHub sync." } 15) }
    default {
      [void](Wait-Until "the Backup status card" { Find-El $h "Backup status" "Group" } 15)
      [void](Wait-Until "the health items" { Text-Like $h "Last backup attempt: *" } 15)
    }
  }
  switch ($scene) {
    "synced" { Request "github-backup sync"; [void](Wait-Until "the result line" { Text-Like $h "*Backed up*" } 15) }
    "failed" {
      Request "github-backup fail $GB_FAILED"
      Request "github-backup sync"
      [void](Wait-Until "the error line" { Text-Like $h "*$GB_FAILED*" } 15)
    }
    "nothing-selected" { [void](Wait-Until "the hint under Sync now" { Has-Text $h "Choose at least one backup type to run a manual backup." } 15) }
  }
  Mouse-Away
}
# What the shell did on the network and as processes: the processes it
# started, and its TCP connections to another machine.
function Net-Facts {
  $id = $script:proc.Id
  $kids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $id" -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
  $conns = @(Get-NetTCPConnection -OwningProcess $id -ErrorAction SilentlyContinue | Where-Object { $_.RemoteAddress -notin @("127.0.0.1", "::1", "0.0.0.0", "::") })
  [ordered]@{ children = $kids; remote = @($conns | ForEach-Object { "$($_.RemoteAddress):$($_.RemotePort)" }) }
}

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "github-backup"
  $h = Wait-Window; Start-Sleep -Seconds 3
  Request "size 1120 760"
  [void](Bring-Front $h)
  $netBefore = Net-Facts

  # Opening the page: the three reads, each once.
  Open-Page $h "Home"
  Request "github-backup account connected"
  $m = Mark
  Open-Page $h "GitHub backup"
  [void](Wait-Until "the Backup status card" { Find-El $h "Backup status" "Group" } 15)
  [void](Heard $m "activity")
  $opened = Quiet-Since $m
  Mouse-Away

  Try-Check "G" "page" "The cards, rows, switches, badges and health items with today's names and the fixture's values, each read asked once" {
    Page-Tree $h "github-backup-connected"
    Shot-Client $h "github-backup-connected" | ForEach-Object { $_.Dispose() }
    $missing = @()
    foreach ($n in $GB_GROUPS) { if (-not (Find-El $h $n "Group")) { $missing += "group $n" } }
    foreach ($n in $GB_BUTTONS) { if (-not (Btn $h $n)) { $missing += "button $n" } }
    foreach ($n in $GB_SWITCHES) { if (-not (Switch-El $h $n)) { $missing += "switch $n" } }
    foreach ($n in $GB_HEALTH) { if (-not (Text-Like $h $n)) { $missing += "text $n" } }
    foreach ($n in @("GitHub", $GB_LOGIN, "Connected")) { if (-not (Text-Like $h $n)) { $missing += "text $n" } }
    $read = @(@($opened -split " \| ") | Sort-Object) -join ","
    Check-All "page" "The cards, rows, switches, badges and health items with today's names and the fixture's values, each read asked once" ([ordered]@{
      "every group, button, switch, health item and badge named as today's" = @(($missing.Count -eq 0), $(if ($missing.Count) { "missing: " + ($missing -join "; ") } else { "$($GB_GROUPS.Count) groups, $($GB_BUTTONS.Count) buttons, $($GB_SWITCHES.Count) switches, $($GB_HEALTH.Count) health items" }))
      "the repository field holds the fixture's repository" = @(((Field-Value $h) -eq $GB_REPO), "'$(Field-Value $h)'")
      "the notes switch is on and the transcripts switch is off" = @(((Is-On (Switch-El $h "Back up notes")) -eq $true -and (Is-On (Switch-El $h "Back up all transcripts")) -eq $false), "notes $(Is-On (Switch-El $h 'Back up notes')), transcripts $(Is-On (Switch-El $h 'Back up all transcripts'))")
      "opening the page asked the engine for the settings, the connection and the last attempt, once each, and nothing else" = @(($read -eq "activity,settings,status"), "heard: $opened")
      "Sync now is ready" = (Enabled (Btn $h "Sync now"))
    })
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "Group") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check-All "names" "Every control has a name a screen reader reads" ([ordered]@{
      "no control without a name" = @(($nameless.Count -eq 0), $(if ($nameless.Count) { $nameless -join "; " } else { "none nameless" }))
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in today's order, each in view, then leaves the page" {
    GB-Scene $h "connected"
    $client = Client $h
    Press K @("Ctrl"); Press Escape
    [void](Tab-To $h $GB_TAB_ORDER[0])
    $names = New-Object System.Collections.ArrayList; $stops = New-Object System.Collections.ArrayList
    $outOfView = New-Object System.Collections.ArrayList
    $f = Focused
    # One key at a time with the focus read between (lesson 13), each stop's
    # place checked; one Tab past the page.
    for ($i = 0; $i -le $GB_TAB_ORDER.Count; $i++) {
      if ($i -gt 0) { Press Tab; $f = Focused }
      [void]$names.Add($f.name); [void]$stops.Add((Short $f))
      if ($i -lt $GB_TAB_ORDER.Count -and -not (In-Client $f.rect $client)) { [void]$outOfView.Add("$(Short $f) at $($f.rect -join ',')") }
    }
    $back = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt $GB_TAB_ORDER.Count; $i++) { Press Tab @("Shift"); [void]$back.Add((Focused).name) }
    $want = $GB_TAB_ORDER + @("Minimize")
    $backWant = @($GB_TAB_ORDER); [array]::Reverse($backWant)
    Set-Content (Join-Path $out "tab-stops.txt") (@($stops) + @("back:") + @($back)) -Encoding utf8
    Check-All "tab-order" "Tab reaches every control in today's order, each in view, then leaves the page" ([ordered]@{
      "Tab goes through the page in today's order, then to the title bar's Minimize" = @(((@($names) -join "|") -eq ($want -join "|")), (@($stops) -join " > "))
      "Shift+Tab goes back through the same stops" = @(((@($back) -join "|") -eq ($backWant -join "|")), (@($back) -join " > "))
      "every stop in view when focused" = @(($outOfView.Count -eq 0), $(if ($outOfView.Count) { $outOfView -join "; " } else { "all in view" }))
    }) "" "K"
  }

  Try-Check "G" "switches" "Back up notes and Back up all transcripts each send one save, by mouse and by keyboard, and show the answer" {
    GB-Scene $h "connected"
    # Mouse: notes off, then on.
    $m1 = Mark
    Click-El (Switch-El $h "Back up notes"); Mouse-Away
    $off = Wait-State $h "Back up notes" $false
    $l1 = Quiet-Since $m1
    $m2 = Mark
    Click-El (Switch-El $h "Back up notes"); Mouse-Away
    $on = Wait-State $h "Back up notes" $true
    $l2 = Quiet-Since $m2
    # Keyboard: transcripts on with Space, off with Space.
    $m3 = Mark
    $f3 = Tab-To $h "Back up all transcripts"; Press Space
    $on3 = Wait-State $h "Back up all transcripts" $true
    $l3 = Quiet-Since $m3
    $m4 = Mark
    Press Space
    $off4 = Wait-State $h "Back up all transcripts" $false
    $l4 = Quiet-Since $m4
    Check-All "switches" "Back up notes and Back up all transcripts each send one save, by mouse and by keyboard, and show the answer" ([ordered]@{
      "a click turned notes off and sent exactly one save" = @(($off -and $l1 -eq "set githubSyncEnabled=false"), "state $off; journal: $l1")
      "a click turned notes on and sent exactly one save" = @(($on -and $l2 -eq "set githubSyncEnabled=true"), "state $on; journal: $l2")
      "Space on the transcripts switch (reached by Tab) turned it on and sent exactly one save" = @(($on3 -and $l3 -eq "set githubSyncAllTranscripts=true"), "state $on3; journal: $l3; $($f3 -join ' > ')")
      "Space again turned it off and sent exactly one save" = @(($off4 -and $l4 -eq "set githubSyncAllTranscripts=false"), "state $off4; journal: $l4")
    })
  }

  Try-Check "G" "repository" "The repository is saved when the field is left; clearing it also turns the backups off and the switches wait" {
    GB-Scene $h "connected"
    $field = Find-El $h "GitHub repository" "Edit"
    $m1 = Mark
    Click-El $field; Press A @("Ctrl"); Type-Keys "invented/other-notes"
    $before = Quiet-Since $m1
    Press Tab
    [void](Heard $m1 "set")
    $l1 = Quiet-Since $m1
    $kept = (Field-Value $h)
    $m2 = Mark
    Click-El (Find-El $h "GitHub repository" "Edit"); Press A @("Ctrl"); Press Delete
    Press Tab
    [void](Heard $m2 "set")
    $l2 = Quiet-Since $m2
    $waiting = (-not (Enabled (Switch-El $h "Back up notes"))) -and (-not (Enabled (Switch-El $h "Back up all transcripts")))
    Check-All "repository" "The repository is saved when the field is left; clearing it also turns the backups off and the switches wait" ([ordered]@{
      "typing sent nothing until the field was left" = @(($before -eq ""), "journal while typing: '$before'")
      "leaving the field sent exactly one save of the typed repository" = @(($l1 -eq 'set githubRepo="invented/other-notes"'), "journal: $l1")
      "the field kept the saved repository" = @(($kept -eq "invented/other-notes"), "'$kept'")
      "clearing it sent exactly one save: no repository and notes off" = @(($l2 -eq 'set githubRepo="" githubSyncEnabled=false'), "journal: $l2")
      "both switches wait while there is no repository" = @($waiting, "notes enabled $(Enabled (Switch-El $h 'Back up notes')), transcripts enabled $(Enabled (Switch-El $h 'Back up all transcripts'))")
    })
  }

  Try-Check "G" "sync" "Sync now sends one backup and shows its result; a failed one shows the error and is the last attempt" {
    GB-Scene $h "connected"
    $was = (Text-Like $h "Last backup attempt: *").Current.Name
    $m1 = Mark
    Click-El (Btn $h "Sync now"); Mouse-Away
    $changed = Within "the last attempt to change" { $t = Text-Like $h "Last backup attempt: *"; $t -and $t.Current.Name -ne $was } 15
    $l1 = Quiet-Since $m1
    $now = (Text-Like $h "Last backup attempt: *").Current.Name
    Shot-Client $h "github-backup-synced" | ForEach-Object { $_.Dispose() }
    Request "github-backup fail $GB_FAILED"
    $m2 = Mark
    Click-El (Btn $h "Sync now"); Mouse-Away
    $shown = Within "the failure" { Text-Like $h "*$GB_FAILED*" } 15
    $l2 = Quiet-Since $m2
    $last = (Text-Like $h "Last backup attempt: *").Current.Name
    Page-Tree $h "github-backup-failed"
    Check-All "sync" "Sync now sends one backup and shows its result; a failed one shows the error and is the last attempt" ([ordered]@{
      "a click sent exactly one backup, then the page read the last attempt again" = @(($l1 -eq "sync-now | activity"), "journal: $l1")
      "the last attempt changed after it" = @($changed, "'$was' then '$now'")
      "a second click, with the engine told to fail, sent exactly one backup, then the page read the connection and the last attempt again" = @(($l2 -eq "sync-now | status | activity"), "journal: $l2")
      "the failure's words are shown" = $shown
      "the last attempt now says it failed" = @(($last -ne $now), "'$last'")
    })
  }

  Try-Check "G" "sign-in" "Connect GitHub shows the code to enter and waits; Cancel stops it; authorizing connects; denying shows the refusal; Disconnect forgets the account" {
    GB-Scene $h "disconnected"
    $badge = [bool](Text-Like $h "Not connected")
    $m1 = Mark
    Click-El (Btn $h "Connect GitHub"); Mouse-Away
    $code = Within "the code" { Find-El $h $GB_CODE "Text" } 15
    $uri = [bool](Text-Like $h "Go to $GB_URI and enter this code:")
    $waitsText = Has-Text $h "Waiting for authorization$([char]0x2026)"
    Page-Tree $h "github-backup-signing-in"
    Shot-Client $h "github-backup-signing-in" | ForEach-Object { $_.Dispose() }
    $l1 = Quiet-Since $m1
    $m2 = Mark
    Click-El (Btn $h "Cancel"); Mouse-Away
    $back = Within "Connect GitHub again" { Btn $h "Connect GitHub" } 15
    $l2 = Quiet-Since $m2
    $m3 = Mark
    Click-El (Btn $h "Connect GitHub"); Mouse-Away
    [void](Wait-Until "the code" { Find-El $h $GB_CODE "Text" } 15)
    Request "github-backup authorize"
    $connected = Within "Disconnect" { Btn $h "Disconnect" } 15
    $account = Within "the account" { Text-Like $h $GB_LOGIN } 10
    $l3 = Quiet-Since $m3
    $m4 = Mark
    Click-El (Btn $h "Disconnect"); Mouse-Away
    $gone = Within "Connect GitHub after Disconnect" { Btn $h "Connect GitHub" } 15
    $l4 = Quiet-Since $m4
    $m5 = Mark
    Click-El (Btn $h "Connect GitHub"); Mouse-Away
    [void](Wait-Until "the code" { Find-El $h $GB_CODE "Text" } 15)
    Request "github-backup deny $GB_DENIED"
    $denied = Within "the refusal" { Text-Like $h "*$GB_DENIED*" } 15
    $stillOut = [bool](Btn $h "Connect GitHub") -and -not (Btn $h "Disconnect")
    $l5 = Quiet-Since $m5
    Check-All "sign-in" "Connect GitHub shows the code to enter and waits; Cancel stops it; authorizing connects; denying shows the refusal; Disconnect forgets the account" ([ordered]@{
      "before it, the badge says Not connected" = $badge
      "Connect GitHub asked for a code and waited for the user, once each" = @(($l1 -eq "start-sign-in | finish-sign-in" -or $l1 -eq "finish-sign-in | start-sign-in"), "journal: $l1")
      "the page shows the code and the address to go to, and says it waits" = @(($code -and $uri -and $waitsText), "code $code, address $uri, waiting $waitsText")
      "Cancel sent exactly one cancel and the button came back" = @(($l2 -eq "cancel-sign-in" -and $back), "journal: $l2; button back $back")
      "authorizing connected the account: Disconnect and the login show" = @(($connected -and $account), "Disconnect $connected, login $account")
      "authorizing took one start and one finish, no cancel, then read the connection" = @(($l3 -eq "start-sign-in | finish-sign-in | status"), "journal: $l3")
      "Disconnect sent exactly one disconnect, then read the connection, and the page went back to Connect GitHub" = @(($l4 -eq "disconnect | status" -and $gone), "journal: $l4; back $gone")
      "denying showed GitHub's refusal and left the account disconnected; one start, one finish" = @(($denied -and $stillOut -and (Count-Since $m5 "start-sign-in") -eq 1 -and (Count-Since $m5 "finish-sign-in") -eq 1), "journal: $l5")
    })
  }

  Try-Check "G" "unconfigured" "A build without a GitHub App client says so, offers no Connect GitHub and is marked Unavailable" {
    GB-Scene $h "unconfigured"
    Page-Tree $h "github-backup-unconfigured"
    Check-All "unconfigured" "A build without a GitHub App client says so, offers no Connect GitHub and is marked Unavailable" ([ordered]@{
      "the page says this build is not configured" = (Has-Text $h "This build isn't configured for GitHub sync.")
      "the badge says Unavailable" = [bool](Text-Like $h "Unavailable")
      "there is no Connect GitHub and no Disconnect" = @((-not (Btn $h "Connect GitHub") -and -not (Btn $h "Disconnect")), "connect $([bool](Btn $h 'Connect GitHub')), disconnect $([bool](Btn $h 'Disconnect'))")
    })
  }

  Try-Check "N" "no-network" "The shell started no process and opened no connection to another machine, before and after every sign-in and backup of this run" {
    $after = Net-Facts
    Check-All "no-network" "The shell started no process and opened no connection to another machine, before and after every sign-in and backup of this run" ([ordered]@{
      "no child process before the actions" = @(($netBefore.children.Count -eq 0), "children: $($netBefore.children -join ', ')")
      "no child process after the actions" = @(($after.children.Count -eq 0), "children: $($after.children -join ', ')")
      "no connection to another machine before the actions" = @(($netBefore.remote.Count -eq 0), "remote: $($netBefore.remote -join ', ')")
      "no connection to another machine after the actions" = @(($after.remote.Count -eq 0), "remote: $($after.remote -join ', ')")
    }) "" "N"
  }

  Stop-Shell
  Try-Check "M" "memory" "Memory with the page open, after reopening it five times, on another page and with the window closed" {
    # A shell of its own, started fresh, as Home's proof does: the earlier
    # checks' sign-ins and saves are not in the numbers.
    Start-Shell "memory"
    $h = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    Request "size 1120 760"
    [void](Bring-Front $h)
    GB-Scene $h "connected"
    $m0 = Sample "GitHub backup open (fixture engine), first"
    # One round to About and back before the first measure, so the growth
    # counts the page's reopenings, not About's first drawing.
    Open-Page $h "About"; GB-Scene $h "connected"
    Mouse-Away; Start-Sleep -Seconds 2
    $m1 = Sample "GitHub backup open, after About once"
    for ($i = 0; $i -lt 5; $i++) { Open-Page $h "About"; GB-Scene $h "connected" }
    Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "GitHub backup open after five reopenings"
    Open-Page $h "About"; Mouse-Away; Start-Sleep -Seconds 2
    $m3 = Sample "About open (GitHub backup left)"
    Click-El (Btn $h "Close"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    $over = @($m0, $m1, $m2, $m3 | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $GB_MEMORY_OPEN_MB })
    $growth = if ($null -ne $m1.privateWorkingSetMb -and $null -ne $m2.privateWorkingSetMb) { [math]::Round($m2.privateWorkingSetMb - $m1.privateWorkingSetMb, 2) } else { $null }
    Check-All "memory" "Memory with the page open, after reopening it five times, on another page and with the window closed" ([ordered]@{
      "at most $GB_MEMORY_OPEN_MB MB private working set with the window open" = @(($over.Count -eq 0), (($m0, $m1, $m2, $m3 | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB" }) -join "; "))
      "five reopenings added at most $GB_MEMORY_GROWTH_MB MB" = @(($null -ne $growth -and $growth -le $GB_MEMORY_GROWTH_MB), "$growth MB")
      "at most $GB_MEMORY_CLOSED_MB MB with the window closed" = @(($null -ne $m4.privateWorkingSetMb -and $m4.privateWorkingSetMb -le $GB_MEMORY_CLOSED_MB), "$($m4.privateWorkingSetMb) MB")
      "the window was gone after Close" = (-not $m4.windowExists)
    }) (($report.memory | ForEach-Object { "$($_.point): commit $($_.privateBytesMb) MB" }) -join "; ") "M"
  }
  Stop-Shell
}

# No file the run wrote (its log, trees, the shell's logs, the engine's
# journal) nor the report holds a sign-in code or a token.
function Privacy-Check {
  Try-Check "P" "no-secrets" "No sign-in code, device code or token in any evidence, tree or log of the run" {
    $files = @(Get-ChildItem -Recurse -File $out -Include *.txt, *.log, *.json -ErrorAction SilentlyContinue)
    $journals = @(Get-ChildItem -Recurse -File $work -Include github-backup-calls.txt, *.log -ErrorAction SilentlyContinue)
    $holding = @(foreach ($file in ($files + $journals)) { $t = [IO.File]::ReadAllText($file.FullName); if (Is-Private $t) { $file.FullName.Replace($out, "<out>").Replace($work, "<work>") } })
    $inReport = Is-Private ($report | ConvertTo-Json -Depth 12)
    Check-All "no-secrets" "No sign-in code, device code or token in any evidence, tree or log of the run" ([ordered]@{
      "files were read (a check of nothing is no check)" = @((($files + $journals).Count -gt 0), "$(($files + $journals).Count) files read")
      "no file of the run holds one" = @(($holding.Count -eq 0), $(if ($holding.Count) { 'holding them: ' + ($holding -join ', ') } else { "none holds one" }))
      "the report does not hold one" = (-not $inReport)
    }) "" "P"
  }
}

# ---- the look ------------------------------------------------------------------
# The scenes today's page is pictured in (gallery/web/github_backup-scenes.mjs
# WINDOW_SCENES, tests/github_backup_pictures.rs LOOK_SCENES).
$LOOK_SCENES = @("connected", "disconnected", "unconfigured", "signing-in", "synced", "failed", "nothing-selected")
# Waits until the window's picture stops changing: two grabs 150 ms apart
# the same to the pixel. A picture that never settles is noted and fails
# the look. True when it settled.
function GB-Still($h, [string]$what, [int]$seconds = 5) {
  $c = Client $h
  $until = (Get-Date).AddSeconds($seconds)
  $last = [Px]::Grab($c.x, $c.y, $c.w, $c.h)
  try {
    while ($true) {
      Start-Sleep -Milliseconds 150
      $now = [Px]::Grab($c.x, $c.y, $c.w, $c.h)
      $all = [int]([Px]::Diff($last, $now, 0, 0, $c.w, $c.h, 0).Split(",")[0])
      $last.Dispose(); $last = $now
      if ($all -eq 0) { return $true }
      if ((Get-Date) -gt $until) { Note "$what was still changing after $seconds s ($all pixels)"; return $false }
    }
  } finally { $last.Dispose() }
}
function To-Dict($o) {
  $d = [ordered]@{}
  if ($null -ne $o) { foreach ($p in $o.PSObject.Properties) { $d[$p.Name] = @($p.Value) } }
  $d
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int][math]::Round($fac * 100)
  $lookId = @("github_backup-look-$pct", "The GitHub backup page beside today's in every scene, at $pct%, each picture taken once the window had settled")
  $boxIds = @(foreach ($scene in $LOOK_SCENES) { , @("github_backup-boxes-$pct-$scene", "Every box of the $scene scene within one device pixel of today's, as many as github_backup-scenes.mjs counts, at $pct%") })
  $todayDir = Today-Pictures "github_backup" $pct $lookId $boxIds -pkAllScales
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
      GB-Scene $h $scene
      [void](Bring-Front $h); Mouse-Away
      $settled = GB-Still $h "the $scene scene in $theme"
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
  $report.look["github_backup$pct"] = $pairs
  $missing = @($pairs | Where-Object { $_.missing })
  $unsettled = @($pairs | Where-Object { -not $_.settled })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  Check-All $lookId[0] $lookId[1] ([ordered]@{
    "every scene pictured on both sides" = @(($missing.Count -eq 0 -and $pairs.Count -eq 2 * $LOOK_SCENES.Count), "$($pairs.Count) of $(2 * $LOOK_SCENES.Count) pairs, side by side under look-$pct$(if ($missing.Count) { '; ' + (($missing | ForEach-Object { $_.missing }) -join ', ') })")
    "every picture taken once the window had settled" = @(($unsettled.Count -eq 0), $(if ($unsettled.Count) { "not settled: " + (($unsettled | ForEach-Object { "$($_.scene) $($_.theme)" }) -join ", ") } else { "all settled" }))
  }) "share of pixels more than 24 of 255 apart in a channel, per region, report-only (Chromium's and Slint's text antialiasing differ on every glyph, so a share measures the fonts more than the layout, which the boxes hold to one device pixel): $said" "L"

  # Box by box, each scene in Midnight: the native boxes as Slint lays the
  # page out in the shell's own font at this scale and size
  # (tests/github_backup_pictures.rs, SCRIBE_GITHUB_BACKUP_FONT=system),
  # today's from its CSS boxes, both in device pixels; how many from
  # github_backup-scenes.mjs's table.
  $worst = [ordered]@{}
  foreach ($scene in $LOOK_SCENES) {
    $id = "github_backup-boxes-$pct-$scene"; $title = "Every box of the $scene scene within one device pixel of today's, as many as github_backup-scenes.mjs counts, at $pct%"
    $g = $tg.$scene
    $expected = if ($g -and $g.expected) { [int]$g.expected } else { 0 }
    if ($expected -lt 1) {
      Check-All $id $title ([ordered]@{ "today's geometry gives this scene a box count from github_backup-scenes.mjs" = @($false, "count: '$($g.expected)'") }) "" "L"
      continue
    }
    $nf = Join-Path $NativeGeometry "$scene-geometry-$pct.json"
    if (-not $NativeGeometry -or -not (Test-Path $nf)) {
      Check-All $id $title ([ordered]@{ "the native page's boxes were written (tests/github_backup_pictures.rs)" = @($false, "no $nf") }) "" "L"
      continue
    }
    $native = To-Dict (Get-Content -Raw $nf | ConvertFrom-Json)
    $todayBoxes = To-Dict $g.boxes
    $result = Compare-Boxes $native $todayBoxes $fac $Height @{}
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
