# The Stage 3 proofs of the native shell's main window frame
# (docs/NATIVE-PHASE3.md), on a hosted Windows runner: the release exe's
# real window, driven with real keys and mouse (SendInput) and read back
# through UI Automation (what Narrator reads) and the screen.
#
#   T  the title bar: drag, double click, minimize, maximize, close, and a
#      resize from the window's edge;
#   S  the sidebar: every entry reached and opened by keyboard and by mouse,
#      the focus ring, the Developer entry;
#   Q  the settings search: Ctrl+K, typing, the arrow keys, Enter, a click
#      on a result, Escape;
#   D  the dialogs: the focus on the confirm button, kept inside, Escape, a
#      click on the scrim, Enter;
#   C  closing to the tray: the window destroyed and its memory measured,
#      reopened where it was and how it was (maximized), and brought back
#      on screen from a place no monitor shows;
#   F  the foreground: a start that nobody asked for leaves the focus where
#      it was;
#   U  the update screens in the frame (Stage 5's, on the fixture update
#      engine a proof run gets): the "What's new" line and the update
#      button with their actions, by mouse and by Tab; the full-window
#      screen in every state, blocking the pointer and keeping the
#      keyboard, Escape and Continue as today; closing to the tray with an
#      update installing; memory with and without an update pending;
#   X  the frame at 125 and 150 percent, and in High Contrast.
#
# With -Look it draws the frame in every theme at today's size instead and
# compares each picture with today's (-Today, from
# native/gallery/web/frame-capture.mjs), and the update screens in the frame
# beside today's (-Today\update, from its --update-states).
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground, changes the display resolution and turns High Contrast on and
# off. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\frame.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out frame-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and
# its evidence), pictures, accessibility trees and the shell's logs. Exits
# 1 when a check failed, after the report is written, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "frame-out",
  [switch]$Look,
  [string]$Today = "",
  [string]$Scale = "1",
  [int]$Width = 1120,
  [int]$Height = 760,
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800,
  # With -Look: the themes to draw, comma-separated (all seven by default;
  # a pull request that changes no theme, kit or frame file draws Midnight
  # and Daylight).
  [string]$Themes = "midnight,ocean,slate,emerald,violet,daylight,custom"
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "frame.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-frame-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
# A Dev build's window title (ui/frame/frame.slint).
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")

# The helpers every proof of the main window shares: the Windows calls,
# the report, keys and mouse, the shell, UI Automation and memory.
$LOG_NAME = "frame.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  frame = [ordered]@{}
  memory = [ordered]@{}
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# The default size of a first opening on a work area (logical), as
# native/src/placement.rs works it out.
function Expected-Size([double]$aw, [double]$ah) {
  $presets = @(@(1320, 880), @(1120, 760), @(960, 660))
  $want = @(960, 660)
  foreach ($p in $presets) { if ($p[0] + 40 -le $aw -and $p[1] + 40 -le $ah) { $want = $p; break } }
  if ($want[0] -le $aw -and $want[1] -le $ah) { return $want }
  foreach ($p in $presets) { if ($p[0] -le $want[0] -and $p[1] -le $want[1] -and $p[0] -le $aw -and $p[1] -le $ah) { return $p } }
  @([math]::Max(820, [math]::Min($want[0], $aw - 24)), [math]::Max(540, [math]::Min($want[1], $ah - 24)))
}

# ---- the update screens --------------------------------------------------------
# A proof run's update engine is the fixture one (`--frame-proof`,
# window::REQUEST_FILE): `update <state>` and `whats-new on|off` set what it
# says, and it writes every command it hears to update-calls.txt.
$ELLIPSIS = [string][char]0x2026
$UPDATE_TITLES = [ordered]@{
  "overlay-preparing" = "Updating Scribe$ELLIPSIS"
  "overlay-downloading" = "Updating Scribe$ELLIPSIS"
  "overlay-downloading-unsized" = "Updating Scribe$ELLIPSIS"
  "overlay-restarting" = "Restarting Scribe$ELLIPSIS"
  "overlay-failed" = "Update paused"
}
# Edge-Check, looked at again 1.5 s later when it finds a mismatch, both
# looks in the evidence and their pictures kept: something passing over the
# screen for a moment is not the frame's (run 48223317283 found six white
# pixels at the maximized window's right edge, which the same state at 100%
# did not show minutes later). A fault of the frame is there both times.
function Steady-Edges($hw, [string]$shot, [double]$scaleOf) {
  $look1 = Edge-Check $hw $shot $scaleOf
  if ($look1.ok) { return $look1 }
  Start-Sleep -Milliseconds 1500
  $look2 = Edge-Check $hw "$shot-again" $scaleOf
  if ($look2.ok) { Note "edges $shot passed only on the second look, 1.5 s after the first (edges-$shot.png): $($look1.said)" }
  [ordered]@{ ok = $look2.ok; said = "first look: $($look1.said); looked again 1.5 s later: $($look2.said)" }
}
function Update-Calls { $f = Join-Path $script:dataDir "update-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Wait-Call([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the update engine to hear '$call'" { @(Update-Calls | Where-Object { $_ -eq $call }).Count -ge $count } 10); $true } catch { $false }
}

# The update screens in the window beside today's (frame-capture.mjs
# --update-states, in -Today\update): the "What's new" line and the update
# button in the top bar, and each full-window screen, in Midnight and
# Daylight, with the share of differing pixels per region and where the
# parts are.
function Look-Update($hw, [double]$fac, $pctText, $lookDir) {
  $todayDir = Join-Path $Today "update"
  $todayGeoFile = Join-Path $todayDir "geometry.json"
  if (-not (Test-Path $todayGeoFile)) { Check "L" "update-look-$pctText" "The update screens in the frame beside today's, at $pctText%" "fail" "no pictures of today's update screens in $todayDir"; return }
  $tg = Get-Content -Raw $todayGeoFile | ConvertFrom-Json
  $scenes = @("topbar") + @($UPDATE_TITLES.Keys)
  $pairsU = New-Object System.Collections.ArrayList
  # A box of today's (CSS px) in device pixels, `pad` CSS px larger.
  $toPx = { param($b, [double]$pad) if (-not $b) { return $null }; @([int][math]::Floor(($b[0] - $pad) * $fac), [int][math]::Floor(($b[1] - $pad) * $fac), [int][math]::Ceiling(($b[2] + 2 * $pad) * $fac), [int][math]::Ceiling(($b[3] + 2 * $pad) * $fac)) }
  foreach ($theme in @("midnight", "daylight")) {
    Request "theme $theme"
    foreach ($scene in $scenes) {
      if ($scene -eq "topbar") { Request "update available"; Request "whats-new on" } else { Request "whats-new off"; Request "update $scene" }
      [void](Bring-Front $hw); Mouse-Away; Start-Sleep -Milliseconds 900
      $nb = Shot-Client $hw "look-$pctText\native-update-$scene-$theme"
      $tf = Join-Path $todayDir "$scene-$theme.png"
      $pairU = [ordered]@{ scene = $scene; theme = $theme; scale = $pctText; native = @($nb.Width, $nb.Height) }
      if (Test-Path $tf) {
        $tb = [Drawing.Bitmap]::FromFile($tf)
        $pairU.today = @($tb.Width, $tb.Height)
        $g = $tg.$scene
        $tw = $tb.Width; $th = $tb.Height
        $barU = [int][math]::Round(32 * $fac); $sideU = [int][math]::Round(190 * $fac); $topU = [int][math]::Round(52 * $fac)
        $regionsU = [ordered]@{ whole = @(0, 0, $tw, $th) }
        if ($scene -eq "topbar") {
          $regionsU.titleBar = @(0, 0, $tw, $barU)
          $regionsU.sidebar = @(0, $barU, $sideU, ($th - $barU))
          $regionsU.topBar = @($sideU, $barU, ($tw - $sideU), $topU)
          $regionsU.page = @($sideU, ($barU + $topU), ($tw - $sideU), ($th - $barU - $topU))
          $regionsU.banner = & $toPx $g.banner 2
          $regionsU.updateButton = & $toPx $g.updateButton 2
        } else {
          $regionsU.card = & $toPx $g.card 0
          $regionsU.logo = & $toPx $g.logo 6
          $regionsU.title = & $toPx $g.title 2
          if ($g.progress) { $regionsU.progressBar = & $toPx $g.progress 4 }
          if ($g.notes) { $regionsU.notes = & $toPx $g.notes 2 }
          if ($g.continueButton) { $regionsU.continueButton = & $toPx $g.continueButton 4 }
          # The screen around the card: its background and glows.
          $regionsU.backgroundAbove = @(0, 0, $tw, [math]::Max(1, $regionsU.card[1]))
        }
        $pairU.differing = [ordered]@{}
        foreach ($k in $regionsU.Keys) {
          $r = $regionsU[$k]; if (-not $r) { continue }
          $d = [Px]::Diff($tb, $nb, $r[0], $r[1], $r[2], $r[3], 24).Split(",")
          $pairU.differing[$k] = [ordered]@{ pixels = [int]$d[0]; of = [int]$d[1]; percent = if ([int]$d[1]) { [math]::Round(100.0 * [int]$d[0] / [int]$d[1], 2) } else { 0 }; maxChannelDelta = [int]$d[2] }
        }
        [Px]::SideBySide($tb, $nb, 24, (Join-Path $lookDir "pair-update-$scene-$theme.png"))
        Copy-Item $tf (Join-Path $lookDir "today-update-$scene-$theme.png")
        $tb.Dispose()
      } else { $pairU.missing = "no picture of today's $scene in $theme" }
      # Where the parts are (Midnight), in logical pixels, beside today's.
      if ($theme -eq "midnight") {
        $cU = Client $hw
        $where = { param($e) if (-not $e) { return $null }; $r = Rect-Of $e; @([math]::Round(($r.x - $cU.x) / $fac, 2), [math]::Round(($r.y - $cU.y) / $fac, 2), [math]::Round($r.w / $fac, 2), [math]::Round($r.h / $fac, 2)) }
        $pairU.positions = [ordered]@{}
        if ($scene -eq "topbar") {
          $pairU.positions.banner = [ordered]@{ native = (& $where (Find-El $hw "What's new in 0.19" "Group")); today = $g.banner }
          $pairU.positions.updateButton = [ordered]@{ native = (& $where (Find-El $hw "Update v0.20.0" "Button")); today = $g.updateButton }
        } elseif ($scene -eq "overlay-failed") {
          $pairU.positions.continueButton = [ordered]@{ native = (& $where (Find-El $hw "Continue" "Button")); today = $g.continueButton }
        }
      }
      $nb.Dispose()
      [void]$pairsU.Add($pairU)
      Log ("look $pctText% update ${scene} ${theme}: " + ($pairU | ConvertTo-Json -Compress -Depth 6))
    }
  }
  Request "whats-new off"; Request "update idle"
  $report.look["update$pctText"] = $pairsU
  $missingU = @($pairsU | Where-Object { $_.missing })
  $saidU = ($pairsU | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  Check "L" "update-look-$pctText" "The update screens in the frame beside today's, at $pctText%" (Verdict ($missingU.Count -eq 0 -and $pairsU.Count -eq 12)) "share of pixels more than 24 of 255 apart in a channel, per region: $saidU"
}

# U: the update screens in the frame, on the fixture engine.
function Run-Update-Proofs {
  Start-Shell "update" "" @("--minimized")
  Start-Sleep -Seconds 12
  if ($script:proc.HasExited) { throw "the shell exited with $($script:proc.ExitCode)" }
  $mem = New-Object System.Collections.ArrayList
  [void]$mem.Add((Sample "update run: window never opened (12 s after a sign-in start)"))
  Second-Launch
  $script:h = Wait-Window; $hw = $script:h
  Start-Sleep -Seconds 3
  Mouse-Away; Start-Sleep -Seconds 2
  [void]$mem.Add((Sample "update run: window open, nothing on offer"))
  $longEllipsis = $ELLIPSIS

  Try-Check "U" "topbar" "The What's new line and the update button in the top bar, and what they do" {
    [void](Bring-Front $hw)
    $focusCheck = Wait-Call "check background"
    Request "page Home"; Request "update available"; Request "whats-new on"
    $line = Find-El $hw "What's new in 0.19" "Group"
    $upd = Find-El $hw "Update v0.20.0" "Button"; $start = Find-El $hw "Start" "Button"; $head = Find-El $hw "Home" "Text"
    $placed = $false; $said = "line found: $([bool]$line), button found: $([bool]$upd)"
    if ($line -and $upd -and $start -and $head) {
      $lr = Rect-Of $line; $ur = Rect-Of $upd; $sr = Rect-Of $start; $hr = Rect-Of $head
      $placed = ($lr.x -gt ($hr.x + $hr.w)) -and ([math]::Abs($lr.y - $hr.y) -le 2) -and (($ur.x + $ur.w) -lt $sr.x) -and ($ur.y -eq $sr.y) -and (($lr.x + $lr.w) -lt $ur.x)
      $said = "the line at $(Rect-Text $lr) after the page's name at $(Rect-Text $hr); the button at $(Rect-Text $ur) before Start at $(Rect-Text $sr); the button says '$((Describe $upd).help)'"
    }
    [void](Shot-Client $hw "update-topbar")
    $x = Find-El $hw "Dismiss what's new" "Button"; $p = Center $x; Click-At $p[0] $p[1]; Mouse-Away
    $gone1 = -not (Find-El $hw "What's new in 0.19" "Group"); $heard1 = Wait-Call "dismiss-whats-new 0.19.0" 1; $page1 = Page-Title $hw
    Request "whats-new on"
    $see = Find-El $hw "See what changed" "Button"; $p = Center $see; Click-At $p[0] $p[1]; Mouse-Away
    $page2 = Page-Title $hw; $gone2 = -not (Find-El $hw "What's new in 0.19" "Group"); $heard2 = Wait-Call "dismiss-whats-new 0.19.0" 2
    $upd = Find-El $hw "Update v0.20.0" "Button"; $p = Center $upd; Click-At $p[0] $p[1]; Mouse-Away
    $page3 = Page-Title $hw
    $ok = $placed -and $gone1 -and $heard1 -and ($page1 -eq "Home") -and ($page2 -eq "About") -and $gone2 -and $heard2 -and ($page3 -eq "General") -and $focusCheck
    Check "U" "topbar" "The What's new line and the update button in the top bar, and what they do" (Verdict $ok) "$said; placed as today: $placed. A real click on the line's close button removed it ($gone1), told the engine ($heard1) and left the page on '$page1'; shown again, a click on 'See what changed' opened '$page2', removed the line ($gone2) and told the engine ($heard2); a click on the update button opened '$page3'. The window coming to the front asked the engine for a check: $focusCheck"
  }

  Try-Check "U" "topbar-keyboard" "Tab reaches the line's buttons and the update button after the sidebar, before Start" {
    [void](Bring-Front $hw)
    Request "page Home"; Request "whats-new on"
    Press K @("Ctrl"); Press Escape
    for ($i = 0; $i -lt (4 + $PAGES.Count); $i++) { Press Tab }
    $stopsU = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt 4; $i++) { Press Tab; [void]$stopsU.Add((Focused).name) }
    $order = ($stopsU -join " | ") -eq "See what changed | Dismiss what's new | Update v0.20.0 | Start"
    Press Tab @("Shift"); $back = (Focused).name
    Press Enter; $pageK = Page-Title $hw
    Check "U" "topbar-keyboard" "Tab reaches the line's buttons and the update button after the sidebar, before Start" (Verdict ($order -and $back -eq "Update v0.20.0" -and $pageK -eq "General")) "after the window's buttons, the search and the $($PAGES.Count) entries, Tab stopped on: $($stopsU -join ', '); Shift+Tab went back to '$back' and Enter opened '$pageK'"
    Request "whats-new off"
  }

  Try-Check "U" "overlay-states" "The full-window screen in each state, over everything" {
    [void](Bring-Front $hw)
    Request "page Home"
    $histP = Center (Entry $hw "History"); $minP = Center (Find-El $hw "Minimize" "Button")
    $rows = New-Object System.Collections.ArrayList; $okS = $true
    foreach ($st in $UPDATE_TITLES.Keys) {
      Request "update $st"; Mouse-Away
      $title = $UPDATE_TITLES[$st]
      $grp = Find-El $hw $title "Group"
      $prog = [bool](Find-El $hw "Update progress" "ProgressBar"); $cont = [bool](Find-El $hw "Continue" "Button")
      $failedSt = $st -eq "overlay-failed"
      $bmp = Shot-Client $hw "update-$st"; $colors = [Px]::Colors($bmp); $bmp.Dispose()
      # The pointer reaches nothing under it: the sidebar, the title bar.
      Click-At $histP[0] $histP[1]; $pageS = Page-Title $hw
      Click-At $minP[0] $minP[1]; Start-Sleep -Milliseconds 400; $iconic = [W]::IsIconic($hw)
      if ($iconic) { Second-Launch; Start-Sleep -Milliseconds 500 }
      Mouse-Away
      $rowOk = $grp -and ($prog -ne $failedSt) -and ($cont -eq $failedSt) -and ($pageS -eq "Home") -and (-not $iconic) -and ($colors -gt 12)
      if (-not $rowOk) { $okS = $false }
      [void]$rows.Add("${st}: '$title' shown $([bool]$grp), progress bar $prog, Continue $cont, a click on History left '$pageS', a click on Minimize minimized it: $iconic")
    }
    # Its background drags the window, as the title bar does.
    $before = Outer $hw; $c = Client $hw
    Drag-From ($c.x + 60) ($c.y + [int]($c.h / 2)) -120 50
    $after = Outer $hw
    $moved = ([math]::Abs(($after.x - $before.x) + 120) -le 2) -and ([math]::Abs(($after.y - $before.y) - 50) -le 2)
    $c = Client $hw; Drag-From ($c.x + 60) ($c.y + [int]($c.h / 2)) 120 -50
    Check "U" "overlay-states" "The full-window screen in each state, over everything" (Verdict ($okS -and $moved)) "$($rows -join '; '); a drag on its background moved the window from $(Rect-Text $before) to $(Rect-Text $after): $moved"
  }

  Try-Check "U" "overlay-keyboard" "The keyboard stays in the screen; Escape does nothing; one Tab reaches Continue" {
    [void](Bring-Front $hw)
    Request "page Home"
    Press K @("Ctrl"); Type-Keys "mic"
    Request "update overlay-downloading"
    $behind = @($PAGES) + @("Search settings", "Minimize", "Maximize", "Close", "Start", "Update v0.20.0", "See what changed", "Dismiss what's new")
    $stopsK = New-Object System.Collections.ArrayList
    $f = Focused; [void]$stopsK.Add("at first $(Short $f)")
    for ($i = 0; $i -lt 5; $i++) { Press Tab; [void]$stopsK.Add((Short (Focused))) }
    for ($i = 0; $i -lt 3; $i++) { Press Tab @("Shift"); [void]$stopsK.Add((Short (Focused))) }
    $leaked = @($stopsK | Where-Object { $n = $_; @($behind | Where-Object { $n -like "* '$_'" }).Count -gt 0 })
    Press K @("Ctrl"); Type-Keys "zz"; $fk = Focused; $sv = Search-Value $hw
    Press Enter; Press Escape; $pageK = Page-Title $hw
    $still = [bool](Find-El $hw "Updating Scribe$longEllipsis" "Group")
    Request "update overlay-failed"
    $f0 = Focused
    Press Escape; Press Enter
    $stay = [bool](Find-El $hw "Update paused" "Group")
    Press Tab; $f1 = Focused
    [void](Shot-Client $hw "update-failed-continue-focused")
    Press Tab; $f2 = Focused; Press Tab @("Shift"); $f3 = Focused
    Press Enter; Start-Sleep -Milliseconds 300
    $goneK = -not (Find-El $hw "Update paused" "Group"); $pageAfter = Page-Title $hw
    Press K @("Ctrl"); $fs = Focused; Press Escape
    # A second failure, dismissed with a real click.
    Request "update overlay-failed-again"
    $again = [bool](Find-El $hw "Update paused" "Group")
    $cb = Find-El $hw "Continue" "Button"; $p = Center $cb; Click-At $p[0] $p[1]; Mouse-Away; Start-Sleep -Milliseconds 300
    $goneClick = -not (Find-El $hw "Update paused" "Group")
    $ok = ($leaked.Count -eq 0) -and ($fk.name -ne "Search settings") -and ($sv -notlike "*zz*") -and ($pageK -eq "Home") -and $still -and ($f0.name -ne "Continue") -and $stay -and ($f1.name -eq "Continue") -and ($f2.name -eq "Continue") -and ($f3.name -eq "Continue") -and $goneK -and ($pageAfter -eq "Home") -and ($fs.name -eq "Search settings") -and $again -and $goneClick
    Check "U" "overlay-keyboard" "The keyboard stays in the screen; Escape does nothing; one Tab reaches Continue" (Verdict $ok) "downloading, with the search focused before it showed: the focus $($stopsK -join ' -> ') (behind the screen: $($leaked.Count)); Ctrl+K and typing left the focus on $(Short $fk) and the search '$sv'; Enter and Escape left the page on '$pageK' and the screen up: $still. Failed: at first $(Short $f0); Escape and Enter left it up: $stay; Tab reached $(Short $f1), Tab again $(Short $f2), Shift+Tab $(Short $f3); Enter on it removed the screen: $goneK (page '$pageAfter'), and Ctrl+K reached $(Short $fs) again. A second failure ($again) went with a real click on Continue: $goneClick"
  }

  Try-Check "U" "close-with-update" "With an update installing, the window still closes to the tray and opens on the screen again" {
    [void](Bring-Front $hw)
    Request "update overlay-restarting"
    Press F4 @("Alt")
    $destroyed = $true
    try { [void](Wait-Until "the window to be destroyed" { [W]::Find([uint32]$script:proc.Id, $WINDOW_TITLE) -eq [IntPtr]::Zero } 15) } catch { $destroyed = $false }
    $alive = -not $script:proc.HasExited
    Second-Launch; $script:h = Wait-Window; $hw = $script:h; Start-Sleep -Seconds 1
    $back = [bool](Find-El $hw "Restarting Scribe$longEllipsis" "Group")
    Check "U" "close-with-update" "With an update installing, the window still closes to the tray and opens on the screen again" (Verdict ($destroyed -and $alive -and $back)) "Alt+F4 over the 'Restarting Scribe' screen destroyed the window: $destroyed, the shell kept running: $alive; a second launch opened it again on the screen: $back"
  }
  $hw = $script:h

  Try-Check "U" "memory" "Memory with the window open, with and without an update pending" {
    [void](Bring-Front $hw)
    Request "update idle"; Request "whats-new off"; Mouse-Away; Start-Sleep -Seconds 3
    [void]$mem.Add((Sample "update run: window open, nothing on offer (after the proofs)"))
    Request "update available"; Request "whats-new on"; Start-Sleep -Seconds 3
    [void]$mem.Add((Sample "update run: window open, an update on offer (line and button)"))
    Request "update overlay-downloading"; Start-Sleep -Seconds 3
    [void]$mem.Add((Sample "update run: window open, an update installing (the full-window screen)"))
    Request "update idle"; Request "whats-new off"; Start-Sleep -Seconds 3
    [void]$mem.Add((Sample "update run: window open, nothing on offer again"))
    $report.memory.update = $mem
    $never = $mem[0].privateWorkingSetMb
    $okM = ($null -ne $never) -and ($never -le 2.7) -and (@($mem | Where-Object { $null -eq $_.privateWorkingSetMb }).Count -eq 0)
    Check "U" "memory" "Memory with the window open, with and without an update pending" (Verdict $okM) "private working set in MB: $(($mem | ForEach-Object { "$($_.point) $($_.privateWorkingSetMb)" }) -join '; '). The window never opened: $never MB (Stage 3 measured 2.35; this check fails above 2.7)"
  }
  Stop-Shell
}

# =============================================================================
function Run-Look {
  # Every theme at today's size, beside today's picture.
  $factor = [double]$Scale
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
  Request "size $Width $Height"
  # Today's pictures are of a window without the "DEV" badge (the fixture
  # says Scribe).
  Request "badge off"
  $wantW = [int][math]::Round($Width * $factor); $wantH = [int][math]::Round($Height * $factor)
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 600
  $c = Client $h
  Log "the native window's client area is $($c.w)x$($c.h) (want $($wantW)x$($wantH))"
  $pct = [int]($factor * 100)
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $themes = @($Themes -split "," | ForEach-Object { $_.Trim() } | Where-Object { $_ })
  $pairs = New-Object System.Collections.ArrayList
  foreach ($theme in $themes) {
    if ($theme -eq "custom") { Request "custom #1a1410 #2a2018 #f59e0b #fef3c7 #d6b98c" }
    Request "theme $theme"
    [void](Bring-Front $h); Mouse-Away; Start-Sleep -Milliseconds 700
    $native = Shot-Client $h "look-$pct\native-$theme"
    $todayFile = Join-Path $Today "$theme.png"
    $pair = [ordered]@{ theme = $theme; scale = $pct; native = @($native.Width, $native.Height) }
    if (Test-Path $todayFile) {
      $todayBmp = [Drawing.Bitmap]::FromFile($todayFile)
      $pair.today = @($todayBmp.Width, $todayBmp.Height)
      # (A comma binds tighter than a minus in PowerShell: every sum is in
      # parentheses.)
      $bar = [int][math]::Round(32 * $factor); $side = [int][math]::Round(190 * $factor); $top = [int][math]::Round(52 * $factor)
      $tw = $todayBmp.Width; $th = $todayBmp.Height
      $regions = [ordered]@{
        whole = @(0, 0, $tw, $th)
        titleBar = @(0, 0, $tw, $bar)
        sidebar = @(0, $bar, $side, ($th - $bar))
        topBar = @($side, $bar, ($tw - $side), $top)
        page = @($side, ($bar + $top), ($tw - $side), ($th - $bar - $top))
      }
      $pair.differing = [ordered]@{}
      foreach ($k in $regions.Keys) {
        $r = $regions[$k]; $d = [Px]::Diff($todayBmp, $native, $r[0], $r[1], $r[2], $r[3], 24).Split(",")
        $pair.differing[$k] = [ordered]@{ pixels = [int]$d[0]; of = [int]$d[1]; percent = if ([int]$d[1]) { [math]::Round(100.0 * [int]$d[0] / [int]$d[1], 2) } else { 0 }; maxChannelDelta = [int]$d[2] }
      }
      [Px]::SideBySide($todayBmp, $native, 24, (Join-Path $dir "pair-$theme.png"))
      Copy-Item $todayFile (Join-Path $dir "today-$theme.png")
      $todayBmp.Dispose()
    } else { $pair.missing = "no picture of today's app for $theme" }
    $native.Dispose()
    [void]$pairs.Add($pair)
    Log ("look $pct% ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 5))
  }
  $report.look["scale$pct"] = $pairs
  Look-Update $h $factor $pct $dir
  # Where the frame's parts are, in logical pixels from the client area's
  # top left, for the comparison with today's (geometry.json).
  $geo = [ordered]@{ entries = @(); windowButtons = @() }
  foreach ($label in $PAGES) { $e = Entry $h $label; if ($e) { $r = Rect-Of $e; $geo.entries += [ordered]@{ label = $label; box = @((($r.x - $c.x) / $factor), (($r.y - $c.y) / $factor), ($r.w / $factor), ($r.h / $factor)) } } }
  foreach ($label in @("Minimize", "Maximize", "Close")) { $e = Find-El $h $label "Button"; if ($e) { $r = Rect-Of $e; $geo.windowButtons += [ordered]@{ label = $label; box = @((($r.x - $c.x) / $factor), (($r.y - $c.y) / $factor), ($r.w / $factor), ($r.h / $factor)) } } }
  $s = Find-El $h "Search settings" "Edit"; if ($s) { $r = Rect-Of $s; $geo.searchInput = @((($r.x - $c.x) / $factor), (($r.y - $c.y) / $factor), ($r.w / $factor), ($r.h / $factor)) }
  $st = Find-El $h "Start" "Button"; if ($st) { $r = Rect-Of $st; $geo.start = @((($r.x - $c.x) / $factor), (($r.y - $c.y) / $factor), ($r.w / $factor), ($r.h / $factor)) }
  $report.look["geometry$pct"] = $geo
  $todayGeo = Join-Path $Today "geometry.json"
  if (Test-Path $todayGeo) {
    $tg = Get-Content -Raw $todayGeo | ConvertFrom-Json
    $deltas = New-Object System.Collections.ArrayList
    foreach ($n in $geo.entries) {
      $t = $tg.entries | Where-Object { $_.label -eq $n.label } | Select-Object -First 1
      if ($t) { [void]$deltas.Add([ordered]@{ part = "entry $($n.label)"; today = $t.box; native = @($n.box | ForEach-Object { [math]::Round($_, 2) }); dx = [math]::Round($n.box[0] - $t.box[0], 2); dy = [math]::Round($n.box[1] - $t.box[1], 2); dw = [math]::Round($n.box[2] - $t.box[2], 2); dh = [math]::Round($n.box[3] - $t.box[3], 2) }) }
    }
    foreach ($n in $geo.windowButtons) {
      $t = $tg.windowButtons | Where-Object { $_.label -eq $n.label } | Select-Object -First 1
      if ($t) { [void]$deltas.Add([ordered]@{ part = "button $($n.label)"; today = $t.box; native = @($n.box | ForEach-Object { [math]::Round($_, 2) }); dx = [math]::Round($n.box[0] - $t.box[0], 2); dy = [math]::Round($n.box[1] - $t.box[1], 2); dw = [math]::Round($n.box[2] - $t.box[2], 2); dh = [math]::Round($n.box[3] - $t.box[3], 2) }) }
    }
    if ($geo.start -and $tg.start) { $n = $geo.start; $t = $tg.start; [void]$deltas.Add([ordered]@{ part = "Start button"; today = $t; native = @($n | ForEach-Object { [math]::Round($_, 2) }); dx = [math]::Round($n[0] - $t[0], 2); dy = [math]::Round($n[1] - $t[1], 2); dw = [math]::Round($n[2] - $t[2], 2); dh = [math]::Round($n[3] - $t[3], 2) }) }
    $report.look["deltas$pct"] = $deltas
    $worst = ($deltas | ForEach-Object { [math]::Max([math]::Max([math]::Abs($_.dx), [math]::Abs($_.dy)), [math]::Max([math]::Abs($_.dw), [math]::Abs($_.dh))) } | Measure-Object -Maximum).Maximum
    Log "look $pct%: the frame's parts are at most $worst logical px from today's"
  }
  # The sidebar's text, measured the same way on both pictures (Midnight):
  # each line's ink extent, how many pixels are ink and how bright they
  # are; then the same for a few widths of the text stroke
  # (`Theme.text-stroke`), to choose the one closest to today's.
  $todayMid = Join-Path $Today "midnight.png"
  if ((Test-Path $todayGeo) -and (Test-Path $todayMid)) {
    $tg = Get-Content -Raw $todayGeo | ConvertFrom-Json
    $todayBmp = [Drawing.Bitmap]::FromFile($todayMid)
    $rowsToMeasure = @()
    foreach ($e in $tg.entries) { $rowsToMeasure += ,@($e.label, $e.box, 30) }
    foreach ($g in $tg.groups) { $rowsToMeasure += ,@("group $($g.label)", $g.box, 2) }
    $rowsToMeasure += ,@("search placeholder", $tg.search, 26)
    $measure = {
      param($bmp)
      $out = [ordered]@{}
      foreach ($row in $rowsToMeasure) {
        $b = $row[1]
        $x = [int][math]::Round($b[0] * $factor); $y = [int][math]::Round($b[1] * $factor)
        $w = [int][math]::Round($b[2] * $factor); $hh = [int][math]::Round($b[3] * $factor)
        $s = [Px]::Ink($bmp, $x, $y, $w, $hh, ($x + [int][math]::Round($row[2] * $factor)))
        if ($s) { $p = $s.Split(","); $out[$row[0]] = @([int]$p[0], [int]$p[1], [int]$p[2], [double]$p[3]) }
      }
      $out
    }
    $todayInk = & $measure $todayBmp
    $sweep = New-Object System.Collections.ArrayList
    $sideW = [int][math]::Round(190 * $factor); $barH = [int][math]::Round(32 * $factor)
    foreach ($stroke in @("0", "0.25", "0.375", "0.5")) {
      Request "theme midnight"; Request "stroke $stroke"
      [void](Bring-Front $h); Mouse-Away; Start-Sleep -Milliseconds 700
      $nb = Shot-Client $h "look-$pct\native-midnight-stroke-$stroke"
      $nativeInk = & $measure $nb
      $d = [Px]::Diff($todayBmp, $nb, 0, $barH, $sideW, ($todayBmp.Height - $barH), 24).Split(",")
      $runs = New-Object System.Collections.ArrayList
      $inkToday = 0; $inkNative = 0; $worstWidth = 0; $entryToday = 0; $entryNative = 0
      foreach ($k in $todayInk.Keys) {
        if (-not $nativeInk.Contains($k)) { continue }
        $t = $todayInk[$k]; $n = $nativeInk[$k]
        $dw = ($n[1] - $n[0]) - ($t[1] - $t[0]); $dl = $n[0] - $t[0]
        $inkToday += $t[2]; $inkNative += $n[2]
        if (-not $k.StartsWith("group") -and $k -ne "search placeholder") { $entryToday += $t[2]; $entryNative += $n[2] }
        if ([math]::Abs($dw) -gt [math]::Abs($worstWidth)) { $worstWidth = $dw }
        [void]$runs.Add([ordered]@{ line = $k; todayLeft = $t[0]; todayWidth = ($t[1] - $t[0] + 1); nativeLeft = $n[0]; nativeWidth = ($n[1] - $n[0] + 1); widthDelta = $dw; leftDelta = $dl; todayInkPixels = $t[2]; nativeInkPixels = $n[2]; todayInkBrightness = $t[3]; nativeInkBrightness = $n[3] })
      }
      $entry = [ordered]@{ stroke = [double]$stroke; sidebarDifferingPercent = [math]::Round(100.0 * [int]$d[0] / [int]$d[1], 2); inkPixelsNativeOverToday = if ($inkToday) { [math]::Round($inkNative / $inkToday, 3) } else { 0 }; entryInkNativeOverToday = if ($entryToday) { [math]::Round($entryNative / $entryToday, 3) } else { 0 }; widestRunDelta = $worstWidth; runs = $runs }
      [void]$sweep.Add($entry)
      Log "look $pct% text, stroke $stroke logical px: sidebar $($entry.sidebarDifferingPercent)% of pixels differ; native ink pixels / today's $($entry.inkPixelsNativeOverToday) (entries $($entry.entryInkNativeOverToday)); widest run difference $worstWidth px"
      $nb.Dispose()
    }
    $todayBmp.Dispose()
    $report.look["text$pct"] = $sweep
  }
  $missing = @($pairs | Where-Object { $_.missing })
  $said = ($pairs | ForEach-Object { if ($_.missing) { "$($_.theme): $($_.missing)" } else { "$($_.theme): $($_.differing.whole.percent)% of pixels differ (title bar $($_.differing.titleBar.percent)%, sidebar $($_.differing.sidebar.percent)%, top bar $($_.differing.topBar.percent)%, page $($_.differing.page.percent)%)" } }) -join "; "
  Check "L" "look-$pct" "The frame in every theme asked for beside today's, at $pct%" (Verdict ($missing.Count -eq 0 -and $pairs.Count -eq $themes.Count -and $themes.Count -gt 0)) "$($pairs.Count) of $($themes.Count) themes asked for drawn ($($themes -join ', ')), by more than 24 of 255 in a channel; $said"
  Stop-Shell
}

function Run-Proofs {
  # ---- C, first part: started as at sign-in, then opened ----------------------
  Start-Shell "frame" "" @("--minimized")
  Start-Sleep -Seconds 12
  if ($script:proc.HasExited) { throw "the shell exited with $($script:proc.ExitCode)" }
  $points = New-Object System.Collections.ArrayList
  Try-Check "C" "no-window-at-sign-in" "Started as at sign-in: no window" {
    $wins = [W]::Windows([uint32]$script:proc.Id)
    [void]$points.Add((Sample "idle, window never opened (12 s after a sign-in start)"))
    Check "C" "no-window-at-sign-in" "Started as at sign-in: no window" (Verdict (-not (Window-Shown))) "the process's top-level windows: $($wins -join '; ')"
  }
  Second-Launch
  $h = Wait-Window
  Start-Sleep -Seconds 3
  $script:logicalW = 0
  Try-Check "C" "opens-in-front" "A second launch opens the window in front" {
    $front = [W]::GetForegroundWindow() -eq $h
    $c = Client $h; $wa = [W]::WorkArea()
    $want = Expected-Size ($wa.R - $wa.L) ($wa.B - $wa.T)
    $script:logicalW = $c.w
    $o = Outer $h
    # What is seen (the client area) is centered; the window's rectangle
    # also holds its invisible borders.
    $centered = ([math]::Abs(($c.x - $wa.L) - (($wa.R - $wa.L) - $c.w) / 2) -le 2) -and ([math]::Abs(($c.y - $wa.T) - (($wa.B - $wa.T) - $c.h) / 2) -le 2)
    $report.frame.firstOpening = [ordered]@{ client = @($c.w, $c.h); outer = $o; workArea = @($wa.L, $wa.T, $wa.R, $wa.B); expected = $want }
    $ok = $front -and ($c.w -eq $want[0]) -and ($c.h -eq $want[1]) -and $centered
    Check "C" "opens-in-front" "A second launch opens the window in front" (Verdict $ok) "foreground: $front; client area $($c.w)x$($c.h) (a first opening on a $($wa.R - $wa.L)x$($wa.B - $wa.T) work area wants $($want -join 'x')); outer $(Rect-Text $o), centered in the work area: $centered"
  }
  if (-not $script:logicalW) { $script:logicalW = (Client $h).w }
  Start-Sleep -Seconds 2
  [void]$points.Add((Sample "window open (5 s after it opened)"))
  Dump-Tree $h "open"
  [void](Shot-Client $h "open")

  # ---- T: the title bar --------------------------------------------------------
  Try-Check "T" "drag" "Dragging the title bar moves the window" {
    [void](Bring-Front $h)
    $before = Outer $h; $c = Client $h
    # Left and down: a drag up to the screen's top edge would snap the
    # window to maximized, as Windows does.
    Drag-From ($c.x + 400) ($c.y + 16) -150 60
    $after = Outer $h
    $dx = $after.x - $before.x; $dy = $after.y - $before.y
    $moved = ([math]::Abs($dx + 150) -le 2) -and ([math]::Abs($dy - 60) -le 2) -and $after.w -eq $before.w
    # And back, so the window is where it opened.
    $c = Client $h
    Drag-From ($c.x + 400) ($c.y + 16) 150 -60
    $back = Outer $h
    Check "T" "drag" "Dragging the title bar moves the window" (Verdict ($moved -and $back.x -eq $before.x -and $back.y -eq $before.y)) "a real drag of 150 px left and 60 px down from the title bar moved the window from $(Rect-Text $before) to $(Rect-Text $after) ($dx, $dy); a drag back put it at $(Rect-Text $back)"
  }
  Try-Check "T" "double-click" "A double click on the title bar maximizes and restores" {
    $c = Client $h
    Click-At ($c.x + 400) ($c.y + 16) 2; Start-Sleep -Milliseconds 700
    $max = [W]::IsZoomed($h); $cm = Client $h
    $wa = [W]::WorkArea()
    $fills = ($cm.w -eq ($wa.R - $wa.L)) -and ($cm.h -eq ($wa.B - $wa.T))
    [void](Shot-Client $h "maximized")
    $c2 = Client $h
    Click-At ($c2.x + 400) ($c2.y + 16) 2; Start-Sleep -Milliseconds 700
    $restored = -not [W]::IsZoomed($h); $cr = Client $h
    Check "T" "double-click" "A double click on the title bar maximizes and restores" (Verdict ($max -and $fills -and $restored -and $cr.w -eq $c.w)) "after a double click: maximized $max, client $($cm.w)x$($cm.h) (the work area is $($wa.R - $wa.L)x$($wa.B - $wa.T): fills it $fills); after another: restored $restored at $($cr.w)x$($cr.h)"
  }
  Try-Check "T" "buttons" "Minimize, maximize and the hover look of the title bar's buttons" {
    [void](Bring-Front $h)
    $max = Find-El $h "Maximize" "Button"; $p = Center $max
    Click-At $p[0] $p[1]; Start-Sleep -Milliseconds 700
    $zoomed = [W]::IsZoomed($h)
    $max = Find-El $h "Maximize" "Button"; $p = Center $max
    Click-At $p[0] $p[1]; Start-Sleep -Milliseconds 700
    $unzoomed = -not [W]::IsZoomed($h)
    # Under the mouse the close button turns red (#e11d48).
    $close = Find-El $h "Close" "Button"; $p = Center $close; $r = Rect-Of $close
    [K]::MouseTo($p[0], $p[1]); Start-Sleep -Milliseconds 500
    $bmp = [Px]::Grab($r.x, $r.y, $r.w, $r.h); $bmp.Save((Join-Path $out "close-hover.png"), [Drawing.Imaging.ImageFormat]::Png)
    $red = [Px]::CountNear($bmp, 225, 29, 72, 6); $bmp.Dispose()
    $min = Find-El $h "Minimize" "Button"; $p = Center $min
    Click-At $p[0] $p[1]; Start-Sleep -Milliseconds 800
    $iconic = [W]::IsIconic($h)
    Second-Launch; Start-Sleep -Seconds 1
    $back = (-not [W]::IsIconic($h)) -and [W]::IsWindowVisible($h) -and ([W]::GetForegroundWindow() -eq $h)
    $ok = $zoomed -and $unzoomed -and $iconic -and $back -and ($red -gt (0.6 * $r.w * $r.h))
    Check "T" "buttons" "Minimize, maximize and the hover look of the title bar's buttons" (Verdict $ok) "a click on Maximize maximized the window: $zoomed, another restored it: $unzoomed; under the mouse $red of the close button's $($r.w * $r.h) pixels are #e11d48; a click on Minimize minimized it: $iconic; a second launch brought it back in front: $back"
  }
  Try-Check "T" "resize" "The window is resized from its edge" {
    [void](Bring-Front $h)
    $before = Client $h
    Drag-From ($before.x + $before.w - 2) ($before.y + [int]($before.h / 2)) 80 0
    $after = Client $h
    Check "T" "resize" "The window is resized from its edge" (Verdict ([math]::Abs($after.w - $before.w - 80) -le 2 -and $after.h -eq $before.h)) "a drag of 80 px right from 2 px inside the right edge changed the client area from $($before.w)x$($before.h) to $($after.w)x$($after.h)"
    Drag-From ($after.x + $after.w - 2) ($after.y + [int]($after.h / 2)) -80 0
  }

  Try-Check "T" "frame-edges" "Every edge of the window is the frame's own, restored and maximized" {
    [void](Bring-Front $h)
    # Named apart from the scale check's (X scale-100 pictures 100-restored
    # and 100-maximized again later), so a failure's pictures are kept.
    $restored = Steady-Edges $h "frame-restored" 1
    $max = Find-El $h "Maximize" "Button"; $p = Center $max; Click-At $p[0] $p[1]; Start-Sleep -Milliseconds 800
    $c = Client $h; $wa = [W]::WorkArea()
    $fills = ($c.x -eq $wa.L) -and ($c.y -eq $wa.T) -and ($c.w -eq ($wa.R - $wa.L)) -and ($c.h -eq ($wa.B - $wa.T))
    $o = Outer $h
    $maxEdges = Steady-Edges $h "frame-maximized" 1
    $max = Find-El $h "Maximize" "Button"; $p = Center $max; Click-At $p[0] $p[1]; Start-Sleep -Milliseconds 800
    $back = Client $h
    Check "T" "frame-edges" "Every edge of the window is the frame's own, restored and maximized" (Verdict ($restored.ok -and $maxEdges.ok -and $fills)) "restored at $($back.w)x$($back.h): $($restored.said); maximized, the client area is $($c.x),$($c.y) $($c.w)x$($c.h) and the work area $($wa.L),$($wa.T) to $($wa.R),$($wa.B) (equal: $fills; the window's rectangle $(Rect-Text $o)): $($maxEdges.said)"
  }

  # ---- S: the sidebar ----------------------------------------------------------
  Try-Check "S" "keyboard" "Every sidebar entry is reached and opened by keyboard" {
    # A fresh focus: Escape in the search gives the window its own focus.
    Second-Launch; [void](Bring-Front $h); Mouse-Away
    Press K @("Ctrl"); Press Escape
    $stops = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt 4; $i++) { Press Tab; [void]$stops.Add((Short (Focused))) }
    $headOk = ($stops[0] -eq "Button 'Minimize'") -and ($stops[1] -eq "Button 'Maximize'") -and ($stops[2] -eq "Button 'Close'") -and ($stops[3] -eq "Edit 'Search settings'")
    $walk = New-Object System.Collections.ArrayList; $ok = $headOk
    $i = 0
    foreach ($label in $PAGES) {
      Press Tab; $f = Focused
      if ($i % 2 -eq 0) { Press Enter } else { Press Space }
      $title = Page-Title $h
      [void]$walk.Add("$(Short $f) -> $title")
      if ($f.type -ne "TabItem" -or $f.name -ne $label -or $title -ne $label) { $ok = $false }
      $i++
    }
    Press Tab; $after = Focused
    $report.frame.keyboardWalk = [ordered]@{ firstStops = $stops; entries = $walk; afterLast = (Short $after) }
    Check "S" "keyboard" "Every sidebar entry is reached and opened by keyboard" (Verdict ($ok -and $after.name -eq "Start")) "the first four Tab stops: $($stops -join ', '); then one Tab per entry, Enter and Space in turn: $($walk -join '; '); one more Tab reaches $(Short $after)"
  }
  Try-Check "S" "focus-ring" "The focused entry shows the focus ring" {
    Press Tab @("Shift"); Press Tab @("Shift")
    $f = Focused
    $e = Entry $h $f.name; $r = Rect-Of $e
    $with = [Px]::Grab($r.x - 2, $r.y - 2, $r.w + 4, $r.h + 4); $with.Save((Join-Path $out "focus-entry.png"), [Drawing.Imaging.ImageFormat]::Png)
    Press Tab @("Shift")
    $without = [Px]::Grab($r.x - 2, $r.y - 2, $r.w + 4, $r.h + 4)
    $white = [Px]::CountNear($with, 255, 255, 255, 12) - [Px]::CountNear($without, 255, 255, 255, 12)
    $with.Dispose(); $without.Dispose()
    Check "S" "focus-ring" "The focused entry shows the focus ring" (Verdict ($white -ge 2 * ($r.w + $r.h))) "the entry '$($f.name)' is $($r.w)x$($r.h); focused, $white more of its pixels are the ring's white than when the focus moved on (a 2 px ring is about $(4 * ($r.w + $r.h)))"
  }
  Try-Check "S" "mouse" "Every sidebar entry opens its page with a real click" {
    $walk = New-Object System.Collections.ArrayList; $ok = $true
    foreach ($label in ($PAGES | Sort-Object { Get-Random })) {
      $e = Entry $h $label
      if (-not $e) { [void]$walk.Add("$label MISSING"); $ok = $false; continue }
      $p = Center $e; Click-At $p[0] $p[1]
      $title = Page-Title $h
      [void]$walk.Add("$label -> $title")
      if ($title -ne $label) { $ok = $false }
    }
    Mouse-Away
    Check "S" "mouse" "Every sidebar entry opens its page with a real click" (Verdict $ok) "clicked in a random order: $($walk -join '; ')"
  }
  Try-Check "S" "developer" "The Developer entry comes with developer settings, before About" {
    Request "developer on"
    $dev = Entry $h "Developer"; $about = Entry $h "About"; $general = Entry $h "General"
    $placed = $dev -and $about -and $general -and ((Rect-Of $general).y -lt (Rect-Of $dev).y) -and ((Rect-Of $dev).y -lt (Rect-Of $about).y)
    $p = Center $dev; Click-At $p[0] $p[1]; $title = Page-Title $h
    [void](Shot-Client $h "developer")
    Request "developer off"
    $gone = -not (Entry $h "Developer"); $titleAfter = Page-Title $h
    Mouse-Away
    Check "S" "developer" "The Developer entry comes with developer settings, before About" (Verdict ($placed -and $title -eq "Developer" -and $gone -and $titleAfter -eq "Home")) "with developer settings on, Developer is between General and About: $placed, and a click opens '$title'; turned off, the entry is gone: $gone, and the window went to '$titleAfter'"
  }

  # ---- Q: the settings search --------------------------------------------------
  Try-Check "Q" "keyboard" "The search finds a setting and goes to it by keyboard" {
    [void](Bring-Front $h)
    Press K @("Ctrl"); $f = Focused
    Type-Keys "tray"
    $list = Find-El $h "Settings found" "List"
    $items = @(Find-All $h "ListItem" | ForEach-Object { $_.Current.Name })
    [void](Shot-Client $h "search-tray")
    Press Enter
    $title = Page-Title $h; $help = Page-Help $h; $value = Search-Value $h
    $ok = ($f.name -eq "Search settings") -and $list -and ($items[0] -eq "Minimize to tray, General") -and ($title -eq "General") -and ($help -eq "Search went to: Minimize to tray") -and ($value -eq "")
    Check "Q" "keyboard" "The search finds a setting and goes to it by keyboard" (Verdict $ok) "Ctrl+K focused $(Short $f); typing 'tray' listed $($items.Count) results ($($items -join ' | ')); Enter went to '$title' ('$help'), and the field emptied ('$value')"
  }
  Try-Check "Q" "arrows" "The arrow keys pick another result" {
    Press K @("Ctrl"); Type-Keys "retention"; Press Down; $sel = @(Find-All $h "ListItem" | Where-Object { (Describe $_).selected } | ForEach-Object { $_.Current.Name })
    Press Enter
    $title = Page-Title $h; $help = Page-Help $h
    Check "Q" "arrows" "The arrow keys pick another result" (Verdict ($title -eq "Your data" -and $help -eq "Search went to: Keep notes for")) "'retention', Down (selected: $($sel -join ', ')), Enter went to '$title' ('$help')"
  }
  Try-Check "Q" "mouse" "A click on a result goes to it" {
    Press K @("Ctrl"); Type-Keys "theme"
    $first = Find-All $h "ListItem" | Select-Object -First 1
    $name = $first.Current.Name; $p = Center $first; Click-At $p[0] $p[1]
    $title = Page-Title $h
    Mouse-Away
    Check "Q" "mouse" "A click on a result goes to it" (Verdict ($name -eq "Color theme, Appearance" -and $title -eq "Appearance")) "typed 'theme'; a click on the first result ('$name') went to '$title'"
  }
  Try-Check "Q" "escape" "Escape empties the search and leaves it" {
    Press K @("Ctrl"); Type-Keys "zz"; $none = Find-El $h "No setting matches" "Text"
    [void](Shot-Client $h "search-none")
    Press Escape; $value = Search-Value $h; $f = Focused
    $results = @(Find-All $h "ListItem").Count
    Check "Q" "escape" "Escape empties the search and leaves it" (Verdict ($value -eq "" -and $f.name -ne "Search settings" -and $results -eq 0)) "'zz' found nothing (the list says so: $([bool]$none)); Escape left '$value' in the field, the focus on $(Short $f), and $results results listed"
  }

  # ---- D: the dialogs ----------------------------------------------------------
  Try-Check "D" "focus-trap" "A dialog takes the focus, keeps it, and Escape cancels" {
    [void](Bring-Front $h)
    Request "dialog confirm"
    $panel = Find-El $h "Combine 2 dictations?" "Group"
    $first = Focused
    [void](Shot-Client $h "dialog")
    Dump-Tree $h "dialog"
    $stops = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt 4; $i++) { Press Tab; [void]$stops.Add((Focused).name) }
    for ($i = 0; $i -lt 3; $i++) { Press Tab @("Shift"); [void]$stops.Add((Focused).name) }
    Press K @("Ctrl"); $afterK = Focused
    $inside = @($stops | Where-Object { $_ -ne "Combine" -and $_ -ne "Cancel" }).Count -eq 0
    Press Escape; Start-Sleep -Milliseconds 400
    $answer = Answer; $gone = -not (Find-El $h "Combine 2 dictations?" "Group")
    $ok = $panel -and ($first.name -eq "Combine") -and $inside -and ($afterK.name -eq "Combine" -or $afterK.name -eq "Cancel") -and ($answer -eq "cancel") -and $gone
    Check "D" "focus-trap" "A dialog takes the focus, keeps it, and Escape cancels" (Verdict $ok) "opened with the focus on $(Short $first); Tab four times and Shift+Tab three times stopped on: $($stops -join ', '); Ctrl+K left it on $(Short $afterK); Escape answered '$answer' and closed it: $gone"
  }
  Try-Check "D" "enter-and-scrim" "Enter confirms; a click on the panel keeps it; a click on the scrim cancels" {
    Request "dialog danger"
    $first = Focused; Press Enter; Start-Sleep -Milliseconds 300; $a1 = Answer
    Request "dialog confirm"
    $panel = Find-El $h "Combine 2 dictations?" "Group"; $r = Rect-Of $panel
    Click-At ($r.x + 30) ($r.y + [int]($r.h / 2)); $still = [bool](Find-El $h "Combine 2 dictations?" "Group")
    $c = Client $h
    Click-At ($c.x + 40) ($c.y + $c.h - 40); Start-Sleep -Milliseconds 300; $a2 = Answer
    Request "dialog info"
    $info = Focused; [void](Shot-Client $h "dialog-info")
    Press Escape; Start-Sleep -Milliseconds 300; $a3 = Answer
    Mouse-Away
    $ok = ($first.name -eq "Delete") -and ($a1 -eq "confirm") -and $still -and ($a2 -eq "cancel") -and ($info.name -eq "Close") -and ($a3 -eq "confirm")
    Check "D" "enter-and-scrim" "Enter confirms; a click on the panel keeps it; a click on the scrim cancels" (Verdict $ok) "the danger dialog opened on $(Short $first) and Enter answered '$a1'; a click on the panel left it open: $still; a click on the scrim answered '$a2'; the information dialog opened on $(Short $info) and Escape answered '$a3'"
  }

  # ---- C: closing to the tray --------------------------------------------------
  Try-Check "C" "close-to-tray" "Closing hides to the tray and destroys the window" {
    [void](Bring-Front $h)
    # Somewhere else than where a first opening puts it, and smaller, so the
    # reopening shows it was remembered.
    $c = Client $h
    Drag-From ($c.x + 400) ($c.y + 16) -170 40
    $c = Client $h
    Drag-From ($c.x + $c.w - 2) ($c.y + [int]($c.h / 2)) -120 0
    $page = Page-Title $h
    $before = Outer $h
    $close = Find-El $h "Close" "Button"; $p = Center $close; Click-At $p[0] $p[1]
    [void](Wait-Until "the window to be destroyed" { [W]::Find([uint32]$script:proc.Id, $WINDOW_TITLE) -eq [IntPtr]::Zero } 15)
    $alive = -not $script:proc.HasExited
    Start-Sleep -Seconds 5
    [void]$points.Add((Sample "window closed with the title bar's X (5 s after)"))
    Second-Launch
    $script:h = Wait-Window; $h = $script:h; Start-Sleep -Seconds 1
    $after = Outer $h; $pageAfter = Page-Title $h; $front = [W]::GetForegroundWindow() -eq $h
    $same = ($after.x -eq $before.x) -and ($after.y -eq $before.y) -and ($after.w -eq $before.w) -and ($after.h -eq $before.h)
    $wa = [W]::WorkArea(); $firstX = [int](($wa.R - $wa.L - $before.w) / 2)
    Check "C" "close-to-tray" "Closing hides to the tray and destroys the window" (Verdict ($alive -and $same -and $pageAfter -eq $page -and $front -and $before.x -ne $firstX)) "moved and resized by real drags, then a real click on the title bar's X destroyed the window (no window of that title is left) and the shell kept running: $alive; a second launch opened it again in front ($front) at $(Rect-Text $after) (it was at $(Rect-Text $before)) on '$pageAfter' (it showed '$page')"
  }
  $h = $script:h
  Try-Check "C" "maximized" "A window closed maximized opens maximized" {
    [void](Bring-Front $h)
    $max = Find-El $h "Maximize" "Button"; $p = Center $max; Click-At $p[0] $p[1]; Start-Sleep -Milliseconds 600
    $was = [W]::IsZoomed($h)
    Press F4 @("Alt")
    [void](Wait-Until "the window to be destroyed" { [W]::Find([uint32]$script:proc.Id, $WINDOW_TITLE) -eq [IntPtr]::Zero } 15)
    Second-Launch; $script:h = Wait-Window; $h = $script:h; Start-Sleep -Seconds 1
    $is = [W]::IsZoomed($h)
    $max = Find-El $h "Maximize" "Button"; $p = Center $max; Click-At $p[0] $p[1]; Start-Sleep -Milliseconds 600
    $restored = -not [W]::IsZoomed($h); $o = Outer $h
    Mouse-Away
    Check "C" "maximized" "A window closed maximized opens maximized" (Verdict ($was -and $is -and $restored)) "maximized before Alt+F4: $was; opened again maximized: $is; restored by the Maximize button to $(Rect-Text $o): $restored"
  }
  $h = $script:h
  Try-Check "C" "off-screen" "A window last on a monitor that is gone comes back on screen" {
    # Windows lets a window sit where no monitor is; a monitor unplugged
    # while Scribe ran leaves it there.
    [void][W]::SetWindowPos($h, [IntPtr]::Zero, 4200, 2600, 0, 0, 0x0001 -bor 0x0004 -bor 0x0010)
    Start-Sleep -Milliseconds 500
    $gone = Outer $h
    [void][W]::PostMessage($h, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
    [void](Wait-Until "the window to be destroyed" { [W]::Find([uint32]$script:proc.Id, $WINDOW_TITLE) -eq [IntPtr]::Zero } 15)
    Second-Launch; $script:h = Wait-Window; $h = $script:h; Start-Sleep -Seconds 1
    $o = Outer $h; $wa = [W]::WorkArea()
    $inside = ($o.x -ge $wa.L) -and ($o.y -ge $wa.T) -and ($o.x + $o.w -le $wa.R) -and ($o.y + $o.h -le $wa.B)
    $centered = ([math]::Abs(($o.x - $wa.L) - (($wa.R - $wa.L) - $o.w) / 2) -le 2)
    Check "C" "off-screen" "A window last on a monitor that is gone comes back on screen" (Verdict ($inside -and $centered -and $o.w -eq $gone.w)) "moved to $(Rect-Text $gone), where no monitor is, and closed (WM_CLOSE, as Windows closes it); opened again at $(Rect-Text $o), inside the work area $($wa.L),$($wa.T) to $($wa.R),$($wa.B): $inside, centered: $centered, same size: $($o.w -eq $gone.w)"
  }
  $h = $script:h
  Try-Check "M" "memory" "Memory with the window never opened, open and closed" {
    for ($cycle = 1; $cycle -le 3; $cycle++) {
      [void](Bring-Front $h); Mouse-Away
      $e = Entry $h $PAGES[$cycle * 3]; $p = Center $e; Click-At $p[0] $p[1]; Mouse-Away; Start-Sleep -Seconds 3
      [void]$points.Add((Sample "window open, cycle $cycle"))
      [void](Bring-Front $h); Press F4 @("Alt")
      [void](Wait-Until "the window to be destroyed" { [W]::Find([uint32]$script:proc.Id, $WINDOW_TITLE) -eq [IntPtr]::Zero } 15)
      Start-Sleep -Seconds 5
      [void]$points.Add((Sample "window closed, cycle $cycle (5 s after)"))
      if ($cycle -lt 3) { Second-Launch; $script:h = Wait-Window; $h = $script:h; Start-Sleep -Seconds 1 }
    }
    Start-Sleep -Seconds 20
    [void]$points.Add((Sample "idle, 25 s after the last close"))
    $report.memory.points = $points
    $idle = $points[0]; $open = $points[1]; $closed = $points[2]
    $opens = @($points | Where-Object { $_.point -like "window open*" } | ForEach-Object { $_.privateWorkingSetMb })
    $closes = @($points | Where-Object { $_.point -like "window closed*" } | ForEach-Object { $_.privateWorkingSetMb })
    $destroyed = @($points | Where-Object { $_.point -like "window closed*" -and $_.windowExists }).Count -eq 0
    $last = $points[$points.Count - 1]
    $report.memory.summary = [ordered]@{ idle = $idle.privateWorkingSetMb; open = $opens; closed = $closes; final = $last.privateWorkingSetMb; idleCommit = $idle.privateBytesMb; openCommit = $open.privateBytesMb; closedCommit = $closed.privateBytesMb; finalCommit = $last.privateBytesMb; destroyed = $destroyed }
    Check "M" "memory" "Memory with the window never opened, open and closed" (Verdict ($destroyed -and $null -ne $idle.privateWorkingSetMb)) "private working set (Task Manager's Memory column) in MB: never opened $($idle.privateWorkingSetMb); open $($opens -join ', '); closed $($closes -join ', '); 25 s after the last close $($last.privateWorkingSetMb). Private bytes (commit): never opened $($idle.privateBytesMb), first open $($open.privateBytesMb), first closed $($closed.privateBytesMb), last $($last.privateBytesMb). Every close destroyed the window: $destroyed"
  }
  Stop-Shell

  # ---- U: the update screens in the frame ----------------------------------------
  Save-Report
  Run-Update-Proofs
  if ($script:proc) { Stop-Shell }

  # ---- F: a start nobody asked to see takes no focus ---------------------------
  Try-Check "F" "no-focus-steal" "Starting the shell leaves the focus where it was" {
    $other = Start-Process notepad -PassThru
    $nh = Wait-Until "Notepad's window" { $other.Refresh(); if ($other.MainWindowHandle -ne [IntPtr]::Zero) { $other.MainWindowHandle } } 20
    [void](Bring-Front $nh)
    $before = [W]::GetForegroundWindow()
    Start-Shell "focus"
    $h = Wait-Window; Start-Sleep -Seconds 3
    $after = [W]::GetForegroundWindow()
    $shown = [W]::IsWindowVisible($h)
    Stop-Shell
    $other.Kill()
    Check "F" "no-focus-steal" "Starting the shell leaves the focus where it was" (Verdict ($before -eq $nh -and $after -eq $nh -and $shown)) "with Notepad in front, a plain start of the shell showed its window ($shown) and Notepad kept the foreground: $($after -eq $nh)"
  }

  # ---- X: scaling and High Contrast ---------------------------------------------
  $wa = [W]::WorkArea()
  $base = $null
  foreach ($s in @(@("100", "1"), @("125", "1.25"), @("150", "1.5"))) {
    $pct = $s[0]; $factor = [double]$s[1]
    Try-Check "X" "scale-$pct" "The frame at $pct%" {
      Start-Shell "scale-$pct" $s[1]
      $h = Wait-Window; Start-Sleep -Seconds 3
      [void](Bring-Front $h)
      $c = Client $h
      $want = Expected-Size (($wa.R - $wa.L) / $factor) (($wa.B - $wa.T) / $factor)
      $sizeOk = ([math]::Abs($c.w - [math]::Round($want[0] * $factor)) -le 1) -and ([math]::Abs($c.h - [math]::Round($want[1] * $factor)) -le 1)
      $bmp = Shot-Client $h "scale-$pct"; $colors = [Px]::Colors($bmp); $bmp.Dispose()
      # The parts in logical pixels.
      $parts = [ordered]@{}
      foreach ($label in @("Home", "About", "General")) { $e = Entry $h $label; if ($e) { $r = Rect-Of $e; $parts[$label] = @((($r.x - $c.x) / $factor), (($r.y - $c.y) / $factor), ($r.w / $factor), ($r.h / $factor)) } }
      foreach ($label in @("Minimize", "Close")) { $e = Find-El $h $label "Button"; if ($e) { $r = Rect-Of $e; $parts[$label] = @((($r.x - $c.x - $c.w) / $factor), (($r.y - $c.y) / $factor), ($r.w / $factor), ($r.h / $factor)) } }
      $off = 0.0
      if ($pct -eq "100") { $script:baseParts = $parts } elseif ($script:baseParts) {
        foreach ($k in $parts.Keys) { for ($i = 0; $i -lt 4; $i++) { $off = [math]::Max($off, [math]::Abs($parts[$k][$i] - $script:baseParts[$k][$i])) } }
      }
      Press K @("Ctrl"); Press Escape
      Press Tab -times 5; Press Enter; $t1 = Page-Title $h
      $e = Entry $h "Hotkeys"; $p = Center $e; Click-At $p[0] $p[1]; $t2 = Page-Title $h
      $edges = Steady-Edges $h "$pct-restored" $factor
      $max = Find-El $h "Maximize" "Button"; $p = Center $max; Click-At $p[0] $p[1]; Start-Sleep -Milliseconds 800
      $mc = Client $h
      $fills = ($mc.x -eq $wa.L) -and ($mc.y -eq $wa.T) -and ($mc.w -eq ($wa.R - $wa.L)) -and ($mc.h -eq ($wa.B - $wa.T))
      $maxEdges = Steady-Edges $h "$pct-maximized" $factor
      Mouse-Away
      Stop-Shell
      $ok = $sizeOk -and ($parts.Count -eq 5) -and ($off -le 1.5) -and ($t1 -eq "Home") -and ($t2 -eq "Hotkeys") -and ($colors -gt 12) -and $edges.ok -and $maxEdges.ok -and $fills
      Check "X" "scale-$pct" "The frame at $pct%" (Verdict $ok) "client $($c.w)x$($c.h) (a first opening wants $($want -join 'x') logical, $([math]::Round($want[0] * $factor))x$([math]::Round($want[1] * $factor)) pixels); the parts measured are at most $([math]::Round($off, 2)) logical px from where they are at 100%; Tab five times and Enter opened '$t1', a click on Hotkeys '$t2'; edges restored: $($edges.said); maximized the client area is $($mc.x),$($mc.y) $($mc.w)x$($mc.h) (the work area: $fills), edges: $($maxEdges.said)"
    }
    if ($script:proc) { Stop-Shell }
  }
  # The report so far, in case changing a system setting takes the run down.
  Save-Report
  Try-Check "X" "high-contrast" "High Contrast does not break the frame" {
    $set = [W]::HighContrast($true); Start-Sleep -Seconds 3
    $on = [W]::HighContrastOn()
    try {
      Start-Shell "high-contrast"
      $h = Wait-Window; Start-Sleep -Seconds 3
      [void](Bring-Front $h)
      $bmp = Shot-Client $h "high-contrast"; $colors = [Px]::Colors($bmp); $bmp.Dispose()
      Press K @("Ctrl"); Press Escape
      Press Tab -times 5; Press Enter; $t1 = Page-Title $h
      Press Tab; Press Enter; $t2 = Page-Title $h
      $e = Entry $h "About"; $p = Center $e; Click-At $p[0] $p[1]; $t3 = Page-Title $h
      Request "dialog confirm"; $f = Focused; Press Escape; $a = Answer
      Mouse-Away
      Stop-Shell
    } finally { [void][W]::HighContrast($false); Start-Sleep -Seconds 2 }
    $ok = $on -and ($colors -gt 12) -and ($t1 -eq "Home") -and ($t2 -eq "History") -and ($t3 -eq "About") -and ($f.name -eq "Combine") -and ($a -eq "cancel")
    Check "X" "high-contrast" "High Contrast does not break the frame" (Verdict $ok) "High Contrast Black turned on: $on (asked: $set); the window drew ($colors colors in its picture; the frame keeps its own theme, it does not take High Contrast's colors); by keyboard Home then History opened ('$t1', '$t2'), a click opened '$t3', and a dialog took the focus ($(Short $f)) and Escape answered '$a'"
  }
}

try {
  $os = Get-CimInstance Win32_OperatingSystem
  $report.machine.os = "$($os.Caption) $($os.Version)"
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null; Start-Sleep -Seconds 2 } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
  $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $report.machine.screen = "$($screen.Width)x$($screen.Height)"
  $wa = [W]::WorkArea(); $report.machine.workArea = @($wa.L, $wa.T, $wa.R, $wa.B)
  $report.machine.monitors = [Windows.Forms.Screen]::AllScreens.Count
  $report.machine.doubleClickMs = [W]::GetDoubleClickTime()
  Log "machine: $($report.machine.os), screen $($report.machine.screen), work area $($report.machine.workArea -join ',')"
  if ($Look) { Run-Look } else { Run-Proofs }
}
catch {
  Note "the run stopped: $($_.Exception.Message) at $($_.InvocationInfo.PositionMessage)"
  $report.stopped = "$($_.Exception.Message)"
  try { if ($script:proc) { Stop-Shell } } catch {}
}
finally {
  try { if ([W]::HighContrastOn()) { [void][W]::HighContrast($false) } } catch {}
  Save-Report
}

$failed = @($report.checks | Where-Object { $_.result -eq "fail" })
$notRun = @($report.checks | Where-Object { $_.result -eq "not-run" })
Log "$($report.checks.Count) checks: $(@($report.checks | Where-Object { $_.result -eq 'pass' }).Count) passed, $($failed.Count) failed, $($notRun.Count) not run"
foreach ($f in $failed) { Log "FAILED $($f.proof) $($f.id): $($f.evidence)" }
if ($report.stopped) { Log "the run stopped early: $($report.stopped)"; if (-not $ReportOnly) { exit 1 } }
if ($failed.Count -and -not $ReportOnly) { exit 1 }
exit 0
