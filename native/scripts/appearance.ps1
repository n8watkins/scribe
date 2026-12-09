# The Stage 4 proofs of the native Appearance page (docs/NATIVE-PHASE3.md,
# docs/PARITY.md "Appearance, behavior by behavior"), on a hosted Windows
# runner: the release exe's real window on the fixture Appearance engine
# (`--frame-proof`: settings in memory, every command it hears written to
# appearance-calls.txt, each save announced through the shell's own event
# path as the real engine's host does), driven with real keys and mouse
# (SendInput) and read back through UI Automation and the screen.
#
#   A  every behavior of today's page: a theme by mouse and by keyboard,
#      the whole window repainted in it, Custom and its five colors, a code
#      typed in a color's palette, a swatch picked, the window size presets
#      by mouse and keyboard (the window takes the size), Keep the current
#      size, and the error line with Refresh;
#   K  every control named for a screen reader, and Tab through the page in
#      today's order.
#
# With -Look it draws the page in each pictured state beside today's
# (-Today\appearance, from native/gallery/web/frame-capture.mjs) instead,
# and measures how far its boxes are from today's, edge by edge.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\appearance.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out appearance-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence), pictures, accessibility trees and the shell's logs. Exits 1
# when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "appearance-out",
  [switch]$Look,
  [string]$Today = "",
  [string]$Scale = "1",
  [int]$Width = 1120,
  [int]$Height = 760,
  # With -Look: the native page's exact boxes (tests/appearance_pictures.rs
  # with SCRIBE_APPEARANCE_PICTURES and SCRIBE_APPEARANCE_FONT=system).
  [string]$NativeGeometry = "",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "appearance.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-appearance-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "appearance.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
function Calls { $f = Join-Path $script:dataDir "appearance-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Heard([string]$call) {
  try { [void](Wait-Until "the Appearance engine to hear '$call'" { @(Calls | Where-Object { $_ -eq $call }).Count -ge 1 } 10); $true } catch { $false }
}
function Heard-Like([string]$pattern) {
  try { [void](Wait-Until "the Appearance engine to hear '$pattern'" { @(Calls | Where-Object { $_ -like $pattern }).Count -ge 1 } 10); $true } catch { $false }
}
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Radio($h, [string]$name) { Find-El $h $name "RadioButton" }
function Checked($e) { $p = $null; if ($e -and $e.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref]$p)) { $p.Current.IsSelected } else { $d = Describe $e; [bool]$d.selected } }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Size-Hint($h) { foreach ($e in (Find-All $h "Text")) { try { $n = $e.Current.Name; if ($n -like "The size Scribe opens at.*") { return $n } } catch {} }; "" }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# How light the window's background is now: the page area's bottom left,
# below every card (0 black to 255 white).
function Background-Light($h) {
  $c = Client $h; $f = $c.w / [double]$script:logicalW
  $bmp = [Px]::Grab($c.x + [int](220 * $f), $c.y + $c.h - [int](12 * $f), 4, 4)
  try { $px = $bmp.GetPixel(1, 1); [int](($px.R + $px.G + $px.B) / 3) } finally { $bmp.Dispose() }
}
# Where a swatch of a color field's open palette is drawn, on the screen:
# the kit's palette (ui/kit/color.slint) 4 px under the field, its swatches
# 28 px apart from 10 px in, 6 a row. At 100 percent (the proof's scale).
function Swatch-Point($field, [int]$index) {
  $r = Rect-Of $field
  @(($r.x + 10 + ($index % 6) * 28 + 11), ($r.y + $r.h + 4 + 10 + [math]::Floor($index / 6) * 28 + 11))
}

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "appearance"
  $h = Wait-Window; Start-Sleep -Seconds 3
  $script:logicalW = 1120
  Request "size 1120 760"
  [void](Bring-Front $h)
  Open-Page $h "Appearance"
  Mouse-Away
  Dump-Tree $h "appearance"

  Try-Check "A" "cards" "The three cards, the seven themes and Midnight chosen, as today's" {
    $cards = @("Color theme", "Pill colors", "Window size" | Where-Object { Find-El $h $_ "Group" })
    $themes = @("Midnight", "Ocean", "Slate", "Emerald", "Violet", "Pewter", "Custom" | Where-Object { Radio $h $_ })
    $mid = Checked (Radio $h "Midnight")
    Check "A" "cards" "The three cards, the seven themes and Midnight chosen, as today's" (Verdict ($cards.Count -eq 3 -and $themes.Count -eq 7 -and $mid -and (Has-Text $h "For this window. The floating pill has its own colors below."))) "cards: $($cards -join ', '); themes: $($themes -join ', '); Midnight chosen: $mid"
  }

  Try-Check "A" "theme-mouse" "A theme clicked is saved and the whole window repaints in it" {
    $before = Background-Light $h
    Click-El (Radio $h "Pewter"); Mouse-Away
    $heard = Heard "set theme=daylight"
    Start-Sleep -Milliseconds 600
    $after = Background-Light $h
    $chosen = Checked (Radio $h "Pewter")
    Shot-Client $h "theme-pewter" | ForEach-Object { $_.Dispose() }
    Check "A" "theme-mouse" "A theme clicked is saved and the whole window repaints in it" (Verdict ($heard -and $chosen -and $before -lt 60 -and $after -gt 160)) "the engine heard 'set theme=daylight': $heard; Pewter said as chosen: $chosen; the window's background $before before and $after after (0 black, 255 white)"
  }

  Try-Check "A" "theme-keys" "A theme picked by keyboard: Shift+Tab, Space; Tab, Enter" {
    Press "Tab" @("Shift"); $f = Focused; Press "Space"
    $violet = Heard "set theme=violet"
    Press "Tab"; Press "Enter"
    $back = (@(Calls | Where-Object { $_ -eq "set theme=daylight" }).Count -ge 2)
    Check "A" "theme-keys" "A theme picked by keyboard: Shift+Tab, Space; Tab, Enter" (Verdict ($violet -and $back -and $f.name -eq "Violet")) "Shift+Tab from Pewter reached $(Short $f); Space saved Violet: $violet; Tab and Enter saved Pewter again: $back"
  }

  Try-Check "A" "custom" "Custom opens its five colors and the line about them" {
    Click-El (Radio $h "Custom"); Mouse-Away
    $heard = Heard "set theme=custom"
    Start-Sleep -Milliseconds 500
    $fields = @("Background", "Surface", "Accent", "Text", "Muted text" | Where-Object { Find-El $h "$_ color" "Group" })
    $line = Has-Text $h "Pick a background, surface, accent, text, and muted-text color. The rest of the palette (borders, secondary text, glows) is derived to match."
    Dump-Tree $h "appearance-custom"
    Check "A" "custom" "Custom opens its five colors and the line about them" (Verdict ($heard -and $fields.Count -eq 5 -and $line)) "the engine heard 'set theme=custom': $heard; color fields: $($fields -join ', '); the line: $line"
  }

  Try-Check "A" "code" "A code typed in a color's palette is saved once it is a color; Enter closes it" {
    Click-El (Btn $h "Background color: choose a color")
    Start-Sleep -Milliseconds 500
    $f = Focused
    Type-Keys "#1a2b3"
    $early = @(Calls | Where-Object { $_ -like "set customTheme=#1a2b3 *" }).Count
    Type-Keys "c"
    $heard = Heard-Like "set customTheme=#1a2b3c *"
    Press "Enter"; Start-Sleep -Milliseconds 400
    $closed = -not (Find-Anywhere $h "Background color" "Edit")
    $back = Focused
    Check "A" "code" "A code typed in a color's palette is saved once it is a color; Enter closes it" (Verdict ($f.type -eq "Edit" -and $early -eq 0 -and $heard -and $closed -and $back.name -eq "Background color: choose a color")) "the palette's code field had the focus: $(Short $f); half a code saved: $early times; '#1a2b3c' saved: $heard; closed by Enter: $closed; then the focus was on $(Short $back)"
  }

  Try-Check "A" "escape" "Escape closes a palette and the swatch keeps the focus" {
    Press "Enter"; Start-Sleep -Milliseconds 400
    $open = [bool](Find-Anywhere $h "Background color" "Edit")
    Press "Escape"; Start-Sleep -Milliseconds 400
    $closed = -not (Find-Anywhere $h "Background color" "Edit")
    $f = Focused
    Check "A" "escape" "Escape closes a palette and the swatch keeps the focus" (Verdict ($open -and $closed -and $f.name -eq "Background color: choose a color")) "Enter on the swatch opened it: $open; Escape closed it: $closed; focus on $(Short $f)"
  }

  Try-Check "A" "swatch" "A swatch picked in the pill's palette is saved at once" {
    $field = Btn $h "Pill color: choose a color"
    Click-El $field; Start-Sleep -Milliseconds 500
    $p = Swatch-Point $field 6
    Click-At $p[0] $p[1]; Mouse-Away
    $heard = Heard "set pillColorNormal=#38bdf8"
    Check "A" "swatch" "A swatch picked in the pill's palette is saved at once" (Verdict $heard) "the engine heard 'set pillColorNormal=#38bdf8': $heard"
  }

  Try-Check "A" "swatch-keys" "The palette's swatches by keyboard, each named by its code" {
    # The focus is back on the swatch button: Enter opens the palette,
    # whose code field has the focus; Tab, Tab is the second swatch.
    Press "Enter"; Start-Sleep -Milliseconds 500
    $named = @("#fbbf24", "#38bdf8", "#000000" | Where-Object { Find-Anywhere $h $_ "Button" })
    Press "Tab"; $first = Focused
    Press "Tab"; $second = Focused
    Press "Space"
    $heard = Heard "set pillColorNormal=#fb923c"
    Start-Sleep -Milliseconds 400
    $closed = -not (Find-Anywhere $h "#fb923c" "Button")
    Check "A" "swatch-keys" "The palette's swatches by keyboard, each named by its code" (Verdict ($named.Count -eq 3 -and $first.name -eq "#fbbf24" -and $second.name -eq "#fb923c" -and $heard -and $closed)) "swatches named: $($named -join ', '); Tab from the code field reached $(Short $first), then $(Short $second); Space saved '#fb923c': $heard; the palette closed: $closed"
  }

  Try-Check "A" "error" "A refused save goes back and says why, with Refresh" {
    Request "appearance-fail The settings could not be saved."
    Click-El (Radio $h "Ocean"); Mouse-Away; Start-Sleep -Milliseconds 600
    $said = Has-Text $h "The settings could not be saved."
    $custom = Checked (Radio $h "Custom")
    $reads = @(Calls | Where-Object { $_ -eq "settings" }).Count
    Click-El (Btn $h "Refresh"); Mouse-Away
    $reread = (Wait-Until "Refresh to read the settings" { @(Calls | Where-Object { $_ -eq "settings" }).Count -gt $reads } 10)
    Click-El (Radio $h "Midnight"); Mouse-Away
    [void](Heard "set theme=midnight"); Start-Sleep -Milliseconds 500
    $gone = -not (Has-Text $h "The settings could not be saved.")
    Check "A" "error" "A refused save goes back and says why, with Refresh" (Verdict ($said -and $custom -and $reread -and $gone)) "the error said: $said; Custom still chosen: $custom; Refresh read the settings: $([bool]$reread); the next save cleared the line: $gone"
  }

  Try-Check "A" "presets" "A size preset resizes the window and is saved, by mouse and by keyboard" {
    $hint1 = Size-Hint $h
    $standard = Checked (Radio $h "Standard 1120 x 760")
    Click-El (Radio $h "Large 1320 x 880"); Mouse-Away
    $large = Heard "window-size 1320x880"
    Start-Sleep -Milliseconds 800
    $c = Client $h; $hint2 = Size-Hint $h
    Press "Tab" @("Shift"); Press "Space"
    $back = Heard "window-size 1120x760"
    Start-Sleep -Milliseconds 800
    $c2 = Client $h
    Check "A" "presets" "A size preset resizes the window and is saved, by mouse and by keyboard" (Verdict ($standard -and $large -and $c.w -eq 1320 -and $c.h -eq 880 -and $hint2 -eq "The size Scribe opens at. Now 1320 x 880." -and $back -and $c2.w -eq 1120 -and $c2.h -eq 760)) "first '$hint1', Standard chosen: $standard; Large saved: $large, the window $($c.w) x $($c.h), '$hint2'; Shift+Tab and Space saved Standard: $back, the window $($c2.w) x $($c2.h)"
  }

  Try-Check "A" "keep" "Keep the current size saves the window's own size; off at a preset" {
    $off = -not (Btn $h "Keep the current size").Current.IsEnabled
    Request "size 1000 700"; Start-Sleep -Milliseconds 600
    $hint = Size-Hint $h
    Press "Tab"; Press "Tab"; $f = Focused; Press "Enter"
    $heard = Heard "window-size 1000x700"
    Request "size 1120 760"
    Check "A" "keep" "Keep the current size saves the window's own size; off at a preset" (Verdict ($off -and $heard -and $hint -eq "The size Scribe opens at. Now 1000 x 700." -and $f.name -eq "Keep the current size")) "off at Standard (UI Automation's IsEnabled false): $off; '$hint'; Tab, Tab reached $(Short $f); Enter saved: $heard"
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "RadioButton", "CheckBox", "ComboBox") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check "K" "names" "Every control has a name a screen reader reads" (Verdict ($nameless.Count -eq 0)) "$(if ($nameless.Count) { 'nameless: ' + ($nameless -join '; ') } else { 'none nameless' })"
  }

  Try-Check "K" "tab-order" "Tab reaches every control of the page in today's order" {
    Click-El (Radio $h "Midnight"); Mouse-Away; Start-Sleep -Milliseconds 400
    $want = @("Ocean", "Slate", "Emerald", "Violet", "Pewter", "Custom", "Pill color: choose a color", "Note pill color: choose a color",
      "Pill background color: choose a color", "Compact 960 x 660", "Standard 1120 x 760", "Large 1320 x 880")
    $got = @(foreach ($i in 1..$want.Count) { Press "Tab"; (Focused).name })
    $ok = ($got -join "|") -eq ($want -join "|")
    Check "K" "tab-order" "Tab reaches every control of the page in today's order" (Verdict $ok) "from Midnight: $($got -join ' > ') (Keep the current size is off at a preset, as today's)"
  }

  Stop-Shell
}

# ---- the look ---------------------------------------------------------------------
# The boxes compared, by name: the native one (from the geometry the tests
# write, keyed by what a screen reader calls each part or the kit
# component's name) and today's (frame-capture.mjs, appearance-scenes.mjs).
function Box-Pairs($n, $g) {
  $pairs = [ordered]@{
    themesCard = @($n.'Color theme (Groupbox)', $g.themesCard); pillCard = @($n.'Pill colors (Groupbox)', $g.pillCard)
    sizeCard = @($n.'Window size (Groupbox)', $g.sizeCard); keep = @($n.'Keep the current size (Button)', $g.keep)
  }
  $names = @("Midnight", "Ocean", "Slate", "Emerald", "Violet", "Pewter", "Custom")
  for ($i = 0; $i -lt $names.Count; $i++) { $pairs["theme $($names[$i])"] = @($n."$($names[$i]) (RadioButton)", $g.themeCards[$i]) }
  $presets = @("Compact 960 x 660", "Standard 1120 x 760", "Large 1320 x 880")
  for ($i = 0; $i -lt 3; $i++) { $pairs["preset $($presets[$i])"] = @($n."$($presets[$i]) (RadioButton)", $g.presets[$i]) }
  for ($i = 0; $i -lt 3; $i++) { $pairs["pill row $i"] = @($n."PillSetting $i", $g.pillRows[$i]) }
  if ($g.customFields) { for ($i = 0; $i -lt $g.customFields.Count; $i++) { $pairs["custom field $i"] = @($n."CustomField $i", $g.customFields[$i]) } }
  $pairs
}

function Run-Look {
  $fac = [double]$Scale
  $pct = [int]($fac * 100)
  $todayDir = Join-Path $Today "appearance"
  if (-not (Test-Path (Join-Path $todayDir "geometry.json"))) {
    if ($pct -eq 125) {
      # The 125 percent baseline pictures History only (today-baseline.ps1).
      Note "no pictures of today's Appearance page at $pct% ($todayDir): not compared at this scale"
      return
    }
    # frame-capture.mjs writes why it could not capture the page.
    $why = Join-Path $todayDir "capture-failed.txt"
    Check "L" "appearance-look-$pct" "The Appearance page beside today's, at $pct%" "fail" "no pictures of today's page in $todayDir$(if (Test-Path $why) { ': ' + (Get-Content -Raw $why) })"
    return
  }
  $geoFile = Join-Path $todayDir "geometry.json"
  $tg = if (Test-Path $geoFile) { Get-Content -Raw $geoFile | ConvertFrom-Json } else { $null }
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
  $script:logicalW = $Width
  Request "size $Width $Height"
  Request "badge off"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 600
  # The custom colors today's pictures are taken in
  # (gallery/web/appearance-scenes.mjs, `CUSTOM`).
  Request "appearance-custom #1a1410 #2a2018 #f59e0b #fef3c7 #d6b98c"
  [void](Bring-Front $h)
  Open-Page $h "Appearance"
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $toPx = { param($b) if (-not $b) { return $null }; @([int][math]::Floor($b[0] * $fac), [int][math]::Floor($b[1] * $fac), [int][math]::Ceiling($b[2] * $fac), [int][math]::Ceiling($b[3] * $fac)) }
  $pairs = New-Object System.Collections.ArrayList
  $shots = @(@("default", "midnight", "Midnight"), @("default", "daylight", "Pewter"), @("custom", "custom", "Custom"))
  foreach ($shot in $shots) {
    $scene = $shot[0]; $theme = $shot[1]
    # The theme chosen on the page itself, as a person chooses it; the
    # window repaints in it.
    Click-El (Radio $h $shot[2])
    [void](Bring-Front $h); Mouse-Away; Start-Sleep -Milliseconds 1500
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
      if ($g) { foreach ($k in @("themesCard", "pillCard", "sizeCard")) { if ($g.$k) { $regions[$k] = & $toPx $g.$k } } }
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
    # Box by box, in device pixels: the page's boxes as Slint lays them out
    # in the shell's own font at this scale and size (tests/
    # appearance_pictures.rs, SCRIBE_APPEARANCE_FONT=system), and today's
    # CSS boxes times the scale.
    $ngFile = Join-Path $NativeGeometry "$scene-geometry-$pct.json"
    if ($theme -ne "daylight" -and $g -and $NativeGeometry -and (Test-Path $ngFile)) {
      $ng = Get-Content -Raw $ngFile | ConvertFrom-Json
      $eb = [ordered]@{}; $eworst = 0.0; $emissing = @(); $excused = @()
      $bp = Box-Pairs $ng $g
      foreach ($k in $bp.Keys) {
        $nb2 = $bp[$k][0]; $t = $bp[$k][1]
        # A box with no edge compared in the custom scene (under the custom
        # fields) can be scrolled out of view at 960 x 660, where Slint
        # leaves it out of its element tree: excused, not unmeasured.
        $underFields = $scene -eq "custom" -and $k -notlike "theme *" -and $k -notlike "custom field *" -and $k -ne "themesCard"
        if (-not $nb2 -or -not $t) { if ($underFields) { $excused += $k } else { $emissing += $k }; continue }
        $n = @(($nb2[0] * $fac), ($nb2[1] * $fac), (($nb2[0] + $nb2[2]) * $fac), (($nb2[1] + $nb2[3]) * $fac))
        $d = @(($t[0] * $fac), ($t[1] * $fac), (($t[0] + $t[2]) * $fac), (($t[1] + $t[3]) * $fac))
        $apart = @(0..3 | ForEach-Object { [math]::Round($n[$_] - $d[$_], 2) })
        # Custom: today's code chip wraps the hex code onto three lines
        # (docs/PARITY.md), so every edge under the custom fields' tops
        # moves by those lines; only the edges above them are measured.
        # A field on a later row (a narrow window wraps them) moves too, so
        # only its left and right are measured.
        $edges = @(0, 1, 2, 3)
        if ($scene -eq "custom" -and $k -notlike "theme *") {
          $edges = if ($k -eq "themesCard") { @(0, 1, 2) }
          elseif ($k -like "custom field *") { if ([math]::Abs($t[1] - $g.customFields[0][1]) -lt 0.5) { @(0, 1, 2) } else { @(0, 2) } }
          else { @() }
          if ($edges.Count -lt 4) { $excused += $k }
        }
        foreach ($i in $edges) { $eworst = [math]::Max($eworst, [math]::Abs($apart[$i])) }
        $eb[$k] = [ordered]@{ native = @($n | ForEach-Object { [math]::Round($_, 2) }); today = @($d | ForEach-Object { [math]::Round($_, 2) }); apart = $apart; compared = $edges }
      }
      $report.look["boxes-$scene-$pct"] = [ordered]@{ worstDevicePx = $eworst; unmeasured = $emissing; movedByTheCodeChip = $excused; parts = $eb }
    }
    $nb.Dispose()
    [void]$pairs.Add($pair)
    Log ("look $pct% $scene ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 6))
  }
  $report.look["appearance$pct"] = $pairs
  $missing = @($pairs | Where-Object { $_.missing })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  Check "L" "appearance-look-$pct" "The Appearance page beside today's, at $pct%" (Verdict ($missing.Count -eq 0 -and $pairs.Count -eq 3)) "share of pixels more than 24 of 255 apart in a channel, per region: $said"
  foreach ($scene in @("default", "custom")) {
    $boxes = $report.look["boxes-$scene-$pct"]
    $boxSaid = if ($boxes) { (@($boxes.parts.Keys) | ForEach-Object { "$_ $($boxes.parts[$_].apart -join '/')" }) -join "; " } else { "no boxes measured" }
    Check "L" "appearance-boxes-$scene-$pct" "Every measured box of the $scene scene within one device pixel of today's, at $pct%" (Verdict ($boxes -and $boxes.unmeasured.Count -eq 0 -and $boxes.worstDevicePx -le 1.05)) "worst edge $(if ($boxes) { $boxes.worstDevicePx }) device px; per box, left/top/right/bottom apart in device px: $boxSaid$(if ($boxes -and $boxes.unmeasured.Count) { '; not measured: ' + ($boxes.unmeasured -join ', ') })$(if ($boxes -and $boxes.movedByTheCodeChip.Count) { '; edges under the custom fields not compared (today''s code chip wraps): ' + ($boxes.movedByTheCodeChip -join ', ') })"
  }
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
