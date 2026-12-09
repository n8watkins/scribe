# The Stage 4 proofs of the native General page (docs/NATIVE-PHASE3.md,
# docs/PARITY.md "General, behavior by behavior"), on a hosted Windows
# runner: the release exe's real window on the fixture General engine
# (`--frame-proof`: settings kept in memory, every command it hears written
# to general-calls.txt) and the fixture update engine (update-calls.txt),
# driven with real keys and mouse (SendInput) and read back through UI
# Automation and the screen.
#
#   G  the page as today's: the two cards and the six switches with today's
#      values, each switch by mouse and by keyboard reaching the engine with
#      its own setting, a refused save putting the switch back and showing
#      the error line, Refresh by mouse and by keyboard, and the next save
#      clearing the line;
#   U  the Updates card's buttons and switches reaching the update engine,
#      by mouse and by keyboard;
#   K  every control reached by Tab in today's order, each one in view when
#      it has the focus, and every control named for a screen reader.
#
# With -Look it draws the page in each pictured state beside today's
# (-Today\general, from native/gallery/web/frame-capture.mjs) in Midnight
# and Daylight instead, and measures how far apart every box is.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\general.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out general-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence), pictures, accessibility trees and the shell's logs. Exits 1 when
# a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "general-out",
  [switch]$Look,
  [string]$Today = "",
  [string]$Scale = "1",
  [int]$Width = 1120,
  [int]$Height = 760,
  # With -Look: the native page's exact boxes (tests/general_pictures.rs
  # with SCRIBE_GENERAL_PICTURES and SCRIBE_GENERAL_FONT=system).
  [string]$NativeGeometry = "",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "general.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-general-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "general.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
# The "App" card's switches in today's order, their setting keys and the
# fixture engine's values (pages::general::fixtures).
$SWITCHES = [ordered]@{
  "Launch at startup" = @("launchAtStartup", $false)
  "Minimize to tray" = @("minimizeToTray", $true)
  "Open Scribe hotkey hides it" = @("dashboardHotkeyToggles", $true)
  "Notifications" = @("notificationsEnabled", $true)
  "Sounds" = @("soundsEnabled", $true)
  "Developer settings" = @("developerSettingsEnabled", $false)
}
$ERROR_TEXT = "The settings file is busy."
$RELEASES = "https://github.com/n8watkins/scribe/releases"
function Calls { $f = Join-Path $script:dataDir "general-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Heard([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the General engine to hear '$call'" { @(Calls | Where-Object { $_ -eq $call }).Count -ge $count } 10); $true } catch { $false }
}
function Update-Calls { $f = Join-Path $script:dataDir "update-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Heard-Update([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the update engine to hear '$call'" { @(Update-Calls | Where-Object { $_ -eq $call }).Count -ge $count } 10); $true } catch { $false }
}
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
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
function Within([string]$what, [scriptblock]$test, [int]$seconds) {
  try { [void](Wait-Until $what $test $seconds); $true } catch { $false }
}
function Wait-State($h, [string]$name, $want) { Within "'$name' to be $want" { (Is-On (Switch-El $h $name)) -eq $want } 5 }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# General opened fresh (another page first, so its state starts over).
function Fresh-General($h) {
  Open-Page $h "Home"
  Request "update idle"
  Open-Page $h "General"
  [void](Wait-Until "the switches" { Switch-El $h "Launch at startup" } 10)
  Mouse-Away
}
# Tab from the settings search until `$name` has the focus.
function Tab-To($h, [string]$name, [int]$most = 50) {
  Press K @("Ctrl"); Press Escape
  $went = @()
  for ($i = 0; $i -lt $most; $i++) { Press Tab; $f = Focused; if ($f.name -eq $name) { return $f }; $went += (Short $f) }
  throw "Tab never reached '$name'; it went $($went -join ', ')"
}
# An update offered (the fixture engine's "available" state): waits until the
# card shows its install button.
function Offer-Update($h) {
  Request "update available"
  [void](Wait-Until "the card's Install v0.20.0 button" { Btn $h "Install v0.20.0" } 10)
}
# How often the update engine has heard `$call` so far.
function Update-Count([string]$call) { @(Update-Calls | Where-Object { $_ -eq $call }).Count }
# Waits until the window's picture stops changing: two grabs of its client
# area, 150 ms apart, the same to the pixel.
# A picture that never settles is noted, the scene is pictured as it is, and
# the look's verdict fails on it. True when it settled.
function Wait-Still($h, [string]$what, [int]$seconds = 5) {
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
function Inside($r, $box) { $r.x -ge $box.x - 1 -and $r.y -ge $box.y - 1 -and ($r.x + $r.w) -le ($box.x + $box.w + 1) -and ($r.y + $r.h) -le ($box.y + $box.h + 1) }

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "general"
  $h = Wait-Window; Start-Sleep -Seconds 3
  Request "size 1120 760"
  [void](Bring-Front $h)
  Fresh-General $h

  Try-Check "G" "cards" "The App and Updates cards, the six switches with today's names and values" {
    Dump-Tree $h "general-default"
    Shot-Client $h "general-default" | ForEach-Object { $_.Dispose() }
    $cards = @("App", "Updates") | Where-Object { Find-El $h $_ "Group" }
    $seen = @(foreach ($n in $SWITCHES.Keys) { $e = Switch-El $h $n; "${n}: $(if ($e) { Is-On $e } else { 'missing' })" })
    $right = @(foreach ($n in $SWITCHES.Keys) { $e = Switch-El $h $n; if ($e -and (Is-On $e) -eq $SWITCHES[$n][1] -and (Find-El $h $n "Group")) { $n } })
    $read = Heard "settings"
    # The rows' descriptions (Launch at startup's Windows sentence among
    # them) are not exposed as texts to UI Automation, so they are checked
    # headless (tests/general.rs), not here.
    Check "G" "cards" "The App and Updates cards, the six switches with today's names and values" (Verdict ($cards.Count -eq 2 -and $right.Count -eq 6 -and $read)) "cards: $($cards -join ', '); switches: $($seen -join '; '); the engine was asked for the settings: $read; the rows' descriptions are checked headless (tests/general.rs), as UI Automation does not read them"
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "Group") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check "K" "names" "Every control has a name a screen reader reads" (Verdict ($nameless.Count -eq 0)) "$(if ($nameless.Count) { 'nameless: ' + ($nameless -join '; ') } else { 'none nameless' })"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in today's order after the top bar, each in view, then leaves the page" {
    Fresh-General $h
    $client = Client $h
    $first = Tab-To $h "Launch at startup"
    Press Tab @("Shift"); $before = Focused; Press Tab
    $stops = New-Object System.Collections.ArrayList; $outOfView = New-Object System.Collections.ArrayList
    [void]$stops.Add($first.name)
    for ($i = 0; $i -lt 30; $i++) {
      Press Tab; $f = Focused
      [void]$stops.Add($f.name)
      $r = [ordered]@{ x = $f.rect[0]; y = $f.rect[1]; w = $f.rect[2]; h = $f.rect[3] }
      if ($f.name -ne "Minimize" -and -not (Inside $r $client)) { [void]$outOfView.Add("$(Short $f) at $($f.rect -join ',')") }
      if ($f.name -eq "Minimize" -or $f.type -eq "(none)") { break }
    }
    $want = @($SWITCHES.Keys) + @("Check for updates", "View releases", "Automatically check for updates", "Install updates automatically", "Minimize")
    # With an update on offer, the link in its notes and its install button
    # come first in the card. The notes scroll (taller than the box's
    # 180 px) but hold a link, so the box is no stop of its own, as in
    # today's web view (Chromium 148: the link, Install, Check for updates).
    Offer-Update $h
    [void](Tab-To $h "Developer settings")
    $withUpdate = @(); for ($i = 0; $i -lt 4; $i++) { Press Tab; $withUpdate += (Focused).name }
    Request "update idle"
    $ok = (($stops -join "|") -eq ($want -join "|")) -and $before.name -eq "Start" -and $outOfView.Count -eq 0 -and (($withUpdate -join "|") -eq "release|Install v0.20.0|Check for updates|View releases")
    Set-Content (Join-Path $out "tab-stops.txt") (@("before: $(Short $before)") + $stops) -Encoding utf8
    Check "K" "tab-order" "Tab reaches every control in today's order after the top bar, each in view, then leaves the page" (Verdict $ok) "the stop before the page: $(Short $before); then $($stops -join ', '); out of view when focused: $(if ($outOfView.Count) { $outOfView -join '; ' } else { 'none' }); with an update on offer, Tab from Developer settings went $($withUpdate -join ', ')"
  }

  Try-Check "G" "switches-mouse" "A click on each switch flips it at once and saves only that setting" {
    Fresh-General $h
    $rows = New-Object System.Collections.ArrayList; $all = $true
    foreach ($n in $SWITCHES.Keys) {
      $key = $SWITCHES[$n][0]; $was = $SWITCHES[$n][1]
      Click-El (Switch-El $h $n)
      $call = "set $key=$((-not $was).ToString().ToLower())"
      $heard = Heard $call; $shown = Wait-State $h $n (-not $was)
      if (-not ($heard -and $shown)) { $all = $false }
      [void]$rows.Add("${n}: heard '$call' $heard, shows $(-not $was) $shown")
    }
    Mouse-Away
    $sets = @(Calls | Where-Object { $_ -like "set *" }).Count
    Check "G" "switches-mouse" "A click on each switch flips it at once and saves only that setting" (Verdict ($all -and $sets -eq 6)) "$($rows -join '; '); $sets saves in all"
  }

  Try-Check "G" "switches-keyboard" "Space on each switch, reached by Tab, flips it back and saves it" {
    # Continues from the mouse check: every switch is flipped; Space puts
    # each back.
    $rows = New-Object System.Collections.ArrayList; $all = $true
    [void](Tab-To $h "Launch at startup")
    $i = 0
    foreach ($n in $SWITCHES.Keys) {
      if ($i -gt 0) { Press Tab }
      $f = Focused
      $key = $SWITCHES[$n][0]; $want = $SWITCHES[$n][1]
      Press Space
      $call = "set $key=$($want.ToString().ToLower())"
      $heard = Heard $call; $shown = Wait-State $h $n $want
      if (-not ($f.name -eq $n -and $heard -and $shown)) { $all = $false }
      [void]$rows.Add("$(Short $f): heard '$call' $heard, shows $want $shown")
      $i++
    }
    Check "G" "switches-keyboard" "Space on each switch, reached by Tab, flips it back and saves it" (Verdict $all) ($rows -join "; ")
  }

  Try-Check "G" "error" "A refused save puts the switch back and shows the error line; Refresh reads the settings; the next save clears the line" {
    Fresh-General $h
    Request "general-fail $ERROR_TEXT"
    Click-El (Switch-El $h "Launch at startup"); Mouse-Away
    $heard = Heard "set launchAtStartup=true"
    $back = Wait-State $h "Launch at startup" $false
    $said = Within "the error line" { Has-Text $h $ERROR_TEXT } 5
    Shot-Client $h "general-error" | ForEach-Object { $_.Dispose() }
    $reads = @(Calls | Where-Object { $_ -eq "settings" }).Count
    Click-El (Btn $h "Refresh"); Mouse-Away
    $reread = Heard "settings" ($reads + 1)
    $stays = Has-Text $h $ERROR_TEXT
    # By keyboard: Refresh is the stop before the first switch.
    [void](Tab-To $h "Launch at startup"); Press Tab @("Shift"); $f = Focused
    Press Enter
    $rereadKey = Heard "settings" ($reads + 2)
    # The next save clears the line.
    Click-El (Switch-El $h "Sounds"); Mouse-Away
    [void](Heard "set soundsEnabled=false")
    $cleared = Within "the line to go" { -not (Has-Text $h $ERROR_TEXT) } 5
    Click-El (Switch-El $h "Sounds"); Mouse-Away; [void](Heard "set soundsEnabled=true")
    Check "G" "error" "A refused save puts the switch back and shows the error line; Refresh reads the settings; the next save clears the line" (Verdict ($heard -and $back -and $said -and $reread -and $stays -and $f.name -eq "Refresh" -and $rereadKey -and $cleared)) "a click on Launch at startup asked for the save: $heard; refused, the switch went back off: $back and the line said '$ERROR_TEXT': $said; a click on Refresh read the settings again: $reread (the line stays, as today's: $stays); Shift+Tab from the first switch reached $(Short $f) and Enter read them again: $rereadKey; the next save (Sounds) cleared the line: $cleared"
  }

  # Install is pressed last in each Updates check, in a shell of its own: the
  # fixture engine only records it and its state never moves on, so the
  # button stays busy (disabled, out of the Tab order) for the rest of that
  # shell's run, as today's does while an install runs. Each call is counted
  # from what the engine had heard before the key or the click.
  Try-Check "U" "updates-keyboard" "The Updates card's buttons and switches by keyboard reach the update engine; Install then waits" {
    Fresh-General $h
    Offer-Update $h
    Shot-Client $h "general-update" | ForEach-Object { $_.Dispose() }
    $c = "check"; $n = Update-Count $c
    $f1 = Tab-To $h "Check for updates"; Press Enter; $check = Heard-Update $c ($n + 1)
    $c = "open $RELEASES"; $n = Update-Count $c
    $f2 = Tab-To $h "View releases"; Press Space; $open = Heard-Update $c ($n + 1)
    $f3 = Tab-To $h "Install updates automatically"; $was = Is-On (Switch-El $h "Install updates automatically")
    $c = "set autoInstallUpdates $((-not $was).ToString().ToLower())"; $n = Update-Count $c
    Press Space; $set = Heard-Update $c ($n + 1)
    $c = "set autoInstallUpdates $($was.ToString().ToLower())"; $n = Update-Count $c
    Press Space; $setBack = Heard-Update $c ($n + 1)
    $c = "install"; $n = Update-Count $c
    $f4 = Tab-To $h "Install v0.20.0"; Press Enter; $install = Heard-Update $c ($n + 1)
    $busy = Within "the install button to wait" { -not (Btn $h "Install v0.20.0") -or -not (Btn $h "Install v0.20.0").Current.IsEnabled } 5
    Check "U" "updates-keyboard" "The Updates card's buttons and switches by keyboard reach the update engine; Install then waits" (Verdict ($check -and $open -and $set -and $setBack -and $install -and $busy)) "Enter on $(Short $f1), the engine heard 'check': $check; Space on $(Short $f2), the engine heard 'open $RELEASES': $open; Space twice on $(Short $f3) (was $was), it heard the setting set and set back: $set, $setBack; Enter on $(Short $f4), it heard 'install': $install, and the button then waited (gone or disabled): $busy"
  }
  Stop-Shell

  Try-Check "U" "updates-mouse" "The Updates card's buttons and switch by mouse reach the update engine" {
    Start-Shell "general-mouse"
    $h = Wait-Window; Start-Sleep -Seconds 3
    Request "size 1120 760"
    [void](Bring-Front $h)
    Fresh-General $h
    Offer-Update $h
    $c = "check"; $n = Update-Count $c
    Click-El (Btn $h "Check for updates"); $check = Heard-Update $c ($n + 1)
    $c = "open $RELEASES"; $n = Update-Count $c
    Click-El (Btn $h "View releases"); $open = Heard-Update $c ($n + 1)
    $auto = Switch-El $h "Automatically check for updates"; $was = Is-On $auto
    $c = "set autoUpdateCheckEnabled $((-not $was).ToString().ToLower())"; $n = Update-Count $c
    Click-El $auto; $set = Heard-Update $c ($n + 1)
    $c = "set autoUpdateCheckEnabled $($was.ToString().ToLower())"; $n = Update-Count $c
    Click-El (Switch-El $h "Automatically check for updates"); $setBack = Heard-Update $c ($n + 1)
    $c = "install"; $n = Update-Count $c
    Click-El (Btn $h "Install v0.20.0"); $install = Heard-Update $c ($n + 1)
    Mouse-Away
    Check "U" "updates-mouse" "The Updates card's buttons and switch by mouse reach the update engine" (Verdict ($check -and $open -and $set -and $setBack -and $install)) "a click on Check for updates, the engine heard 'check': $check; on View releases, it heard 'open $RELEASES' (the fixture engine records the address, it opens no browser): $open; on Automatically check for updates (was $was) twice, it heard the setting set and set back: $set, $setBack; on Install v0.20.0, it heard 'install': $install"
  }
  Stop-Shell
}

# ---- the look ------------------------------------------------------------------
$LOOK_SCENES = @("default", "update", "error", "compact", "narrow")
function Look-Size([string]$scene) {
  switch ($scene) { "compact" { @(960, 660) } "narrow" { @(860, 660) } default { @($Width, $Height) } }
}
$LOOK_ERROR = "Could not change launch at startup."
# Shows `$scene` and waits until the page shows what the scene is about.
function Look-Scene($h, [string]$scene) {
  Request "page Home"
  Request "update $(if ($scene -eq 'update') { 'available' } else { 'idle' })"
  $size = Look-Size $scene
  Request "size $($size[0]) $($size[1])"
  $reads = @(Calls | Where-Object { $_ -eq "settings" }).Count
  Request "page General"
  [void](Wait-Until "the General page's switches" { (Page-Title $h) -eq "General" -and (Switch-El $h "Launch at startup") } 10)
  # The switches are drawn before the page's opening settings read has
  # answered, and `general-fail` refuses whichever call comes next: wait for
  # that read first, or it takes the refusal and no error line shows (a
  # 125% look stopped on it, run 48281673516).
  [void](Wait-Until "the General page's opening settings read" { @(Calls | Where-Object { $_ -eq "settings" }).Count -gt $reads } 10)
  if ($scene -eq "update") {
    [void](Wait-Until "the card's Install v0.20.0 button" { Btn $h "Install v0.20.0" } 10)
  }
  if ($scene -eq "error") {
    Request "general-fail $LOOK_ERROR"
    Request "general-flip launchAtStartup on"
    [void](Wait-Until "the error line" { Has-Text $h $LOOK_ERROR } 10)
  }
}
# How many boxes each scene compares (`expected`) and today's boxes with no
# native box (`unpaired`) come with today's geometry, from
# gallery/web/general-scenes.mjs (`EXPECTED`, `UNPAIRED`): one source.
# Today's box and the native one (by the name tests/general_pictures.rs
# gives it) for each part, as gallery/web/general-scenes.mjs pairs them.
# With -All, also the parts today's scene does not show (no box of today's).
function Look-Pairs($g, $n, [switch]$All) {
  $p = [ordered]@{
    appCard = @($g.app, $n.'App (Groupbox)')
    updatesCard = @($g.updates, $n.'Updates (Groupbox)')
    notes = @($g.notes, $n.'Release notes (Groupbox)')
    install = @($g.install, $n.'install (Button)')
    checkForUpdates = @($g.check, $n.'Check for updates (Button)')
    viewReleases = @($g.releases, $n.'View releases (Button)')
    autoCheck = @($g.autoCheck, $n.'Automatically check for updates (Switch)')
    autoInstall = @($g.autoInstall, $n.'Install updates automatically (Switch)')
    errorLine = @($g.error, $n.'error line')
    refresh = @($g.refresh, $n.'Refresh (Button)')
  }
  foreach ($label in $SWITCHES.Keys) {
    $p["row $label"] = @($g.rows.$label, $n."$label (Groupbox)")
    $p["switch $label"] = @($g.toggles.$label, $n."$label (Switch)")
  }
  if ($All) { return $p }
  $kept = [ordered]@{}
  foreach ($k in $p.Keys) { if ($p[$k][0]) { $kept[$k] = $p[$k] } }
  $kept
}
# Every box not compared in a scene, with the reason.
function Look-LeftOut($g) {
  $all = Look-Pairs $g ([pscustomobject]@{}) -All
  $out = @(foreach ($k in $all.Keys) { if (-not $all[$k][0]) { "${k}: not shown in this scene" } })
  if ($g.unpaired) { foreach ($p in $g.unpaired.PSObject.Properties) { $out += "$($p.Name): $($p.Value)" } }
  $out
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int]($fac * 100)
  $todayDir = Join-Path $Today "general"
  $geoFile = Join-Path $todayDir "geometry.json"
  if (-not (Test-Path $geoFile)) {
    # frame-capture.mjs writes why it could not capture the page.
    $why = Join-Path $todayDir "capture-failed.txt"
    Check "L" "general-look-$pct" "The General page beside today's, at $pct%" "fail" "no pictures of today's page in $todayDir$(if (Test-Path $why) { ': ' + (Get-Content -Raw $why) })"
    return
  }
  $tg = Get-Content -Raw $geoFile | ConvertFrom-Json
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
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
      [void](Bring-Front $h); Mouse-Away; $settled = Wait-Still $h "the $scene scene in $theme"
      $nb = Shot-Client $h "look-$pct\native-$scene-$theme"
      $tf = Join-Path $todayDir "$scene-$theme.png"
      $pair = [ordered]@{ scene = $scene; theme = $theme; scale = $pct; settled = $settled; native = @($nb.Width, $nb.Height) }
      $g = if ($tg) { $tg.$scene } else { $null }
      if (Test-Path $tf) {
        $tb = [Drawing.Bitmap]::FromFile($tf)
        $pair.today = @($tb.Width, $tb.Height)
        $tw = $tb.Width; $th = $tb.Height
        $regions = [ordered]@{
          whole = @(0, 0, $tw, $th)
          page = @([int][math]::Round(190 * $fac), [int][math]::Round(32 * $fac), ($tw - [int][math]::Round(190 * $fac)), ($th - [int][math]::Round(32 * $fac)))
        }
        if ($g) { foreach ($k in @("app", "updates", "error")) { if ($g.$k) { $regions[$k] = & $toPx $g.$k } } }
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
      # Box by box (Midnight), in device pixels: the native page's boxes as
      # Slint lays it out in the shell's own font at this scale and window
      # size (tests/general_pictures.rs, SCRIBE_GENERAL_FONT=system), today's
      # from its CSS boxes times the scale, and how far each edge is apart.
      if ($theme -eq "midnight" -and $g) {
        $nf = Join-Path $NativeGeometry "$scene-geometry-$pct.json"
        if ($NativeGeometry -and (Test-Path $nf)) {
          $ng = Get-Content -Raw $nf | ConvertFrom-Json
          $parts = Look-Pairs $g $ng
          $eb = [ordered]@{}; $eworst = 0.0; $emissing = @()
          foreach ($k in $parts.Keys) {
            $t = $parts[$k][0]; $nb2 = $parts[$k][1]
            if (-not $nb2) { $emissing += $k; continue }
            $n = @(($nb2[0] * $fac), ($nb2[1] * $fac), (($nb2[0] + $nb2[2]) * $fac), (($nb2[1] + $nb2[3]) * $fac))
            $d = @(($t[0] * $fac), ($t[1] * $fac), (($t[0] + $t[2]) * $fac), (($t[1] + $t[3]) * $fac))
            $apart = @(0..3 | ForEach-Object { [math]::Round($n[$_] - $d[$_], 2) })
            foreach ($a in $apart) { $eworst = [math]::Max($eworst, [math]::Abs($a)) }
            $eb[$k] = [ordered]@{ native = @($n | ForEach-Object { [math]::Round($_, 2) }); today = @($d | ForEach-Object { [math]::Round($_, 2) }); apart = $apart }
          }
          $report.look["boxes-$scene-$pct"] = [ordered]@{ worstDevicePx = $eworst; compared = $eb.Count; expected = $g.expected; unmeasured = $emissing; leftOut = @(Look-LeftOut $g); parts = $eb }
        }
        # UI Automation's boxes of the switches and buttons in the real
        # window (whole pixels, so good to about a pixel), beside them.
        if ($scene -eq "default") {
          $c = Client $h; $ub = [ordered]@{}
          $real = [ordered]@{ checkForUpdates = (Btn $h "Check for updates"); viewReleases = (Btn $h "View releases") }
          foreach ($label in $SWITCHES.Keys) { $real["switch $label"] = Switch-El $h $label }
          $parts = Look-Pairs $g ([pscustomobject]@{})
          foreach ($k in $real.Keys) {
            $e = $real[$k]; $t = if ($parts.Contains($k)) { $parts[$k][0] } else { $null }
            if (-not $e -or -not $t) { continue }
            $r = $e.Current.BoundingRectangle
            $n = @(($r.X - $c.x), ($r.Y - $c.y), ($r.X - $c.x + $r.Width), ($r.Y - $c.y + $r.Height))
            $d = @(($t[0] * $fac), ($t[1] * $fac), (($t[0] + $t[2]) * $fac), (($t[1] + $t[3]) * $fac))
            $ub[$k] = [ordered]@{ native = @($n | ForEach-Object { [math]::Round($_, 2) }); today = @($d | ForEach-Object { [math]::Round($_, 2) }); apart = @(0..3 | ForEach-Object { [math]::Round($n[$_] - $d[$_], 2) }) }
          }
          $report.look["uiaBoxes$pct"] = $ub
        }
      }
      $nb.Dispose()
      [void]$pairs.Add($pair)
      Log ("look $pct% $scene ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 6))
    }
  }
  $report.look["general$pct"] = $pairs
  $missing = @($pairs | Where-Object { $_.missing })
  $said = ($pairs | ForEach-Object { $p = $_; $still = if (-not $p.settled) { " (pictured still changing: it had not settled after 5 s)" } else { "" }; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)$still" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") + $still } }) -join "; "
  # A picture taken while the window was still changing is not a measurement.
  $unsettled = @($pairs | Where-Object { -not $_.settled })
  Check "L" "general-look-$pct" "The General page beside today's, at $pct%, each picture taken once the window had settled" (Verdict ($missing.Count -eq 0 -and $pairs.Count -eq 10 -and $unsettled.Count -eq 0)) "share of pixels more than 24 of 255 apart in a channel, per region: $said$(if ($unsettled.Count) { '; not settled: ' + (($unsettled | ForEach-Object { "$($_.scene) $($_.theme)" }) -join ', ') })"
  $worst = 0.0; $bad = @(); $lines = @()
  foreach ($scene in $LOOK_SCENES) {
    $b = $report.look["boxes-$scene-$pct"]
    if (-not $b) { $bad += "$scene not measured"; continue }
    $worst = [math]::Max($worst, $b.worstDevicePx)
    if ($b.unmeasured.Count) { $bad += "$scene has no native box for $($b.unmeasured -join ', ')" }
    if (-not $b.expected) { $bad += "$scene has no expected box count in today's geometry" }
    elseif ($b.compared -ne $b.expected) { $bad += "$scene compared $($b.compared) boxes, not $($b.expected)" }
    $far = @($b.parts.Keys | Where-Object { @($b.parts[$_].apart | Where-Object { [math]::Abs($_) -gt 1.05 }).Count })
    $lines += "${scene}: $($b.compared) of $($b.expected) boxes ($(@($b.parts.Keys) -join ', ')), worst $($b.worstDevicePx)$(if ($far.Count) { ' (' + (($far | ForEach-Object { "$_ $($b.parts[$_].apart -join '/')" }) -join '; ') + ')' }); left out: $($b.leftOut -join '; ')"
  }
  Check "L" "general-boxes-$pct" "Every box of the page within one device pixel of today's in every scene, at $pct%" (Verdict ($bad.Count -eq 0 -and $worst -le 1.05)) "worst edge $worst device px; per scene (the boxes compared, left/top/right/bottom apart in device px for a box further off, and every box left out with why): $($lines -join ' | ')$(if ($bad.Count) { ' | ' + ($bad -join '; ') })"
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
