# The window half of the carry-over scenario (native/installer/bridge.ps1):
# the installed native Scribe, started as a person starts it (no data folder,
# no proof flag, so it is the installed copy on the real data), must SHOW what
# the user had set in the Tauri release (native/installer/carry-over-plan.json,
# "ui"): every page of the plan opened from the sidebar with a real click and
# read back through UI Automation, the window's size, and then a quit through
# the window's close button (Minimize to tray is off in the plan), which must
# exit with code 0.
#
# Writes -Out\report.json (proof-kit's report: every check with pass or fail
# and its evidence), one accessibility tree per page and pictures. Exits 0
# whatever the checks say: bridge.ps1 reads the report and fails the job.
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground, and the exe runs on the runner's real Scribe data. Keep this
# file ASCII (Windows PowerShell 5 reads it in the system code page).
param(
  [Parameter(Mandatory)] [string]$Exe,
  [Parameter(Mandatory)] [string]$Plan,
  [Parameter(Mandatory)] [string]$Out,
  [int]$LimitSeconds = 600
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "carry-over-show.ps1 runs the installed Scribe on the real data folder: GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = $out
$started = Get-Date
$WINDOW_TITLE = "Scribe"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About", "Developer")
$LOG_NAME = "carry-over-show.log"
$report = [ordered]@{
  exe = $exePath
  started = $started.ToString("s")
  checks = New-Object System.Collections.ArrayList
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "..\scripts\proof-kit.ps1")
$coPlan = Get-Content -Raw $Plan | ConvertFrom-Json
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class HeldKeys {
  [DllImport("user32.dll", SetLastError = true)] static extern bool RegisterHotKey(IntPtr window, int id, uint modifiers, uint key);
  [DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr window, int id);
  // 0 when no program holds the combination (it is given back at once), else
  // RegisterHotKey's error: 1409 when another program has registered it.
  public static int Probe(uint modifiers, uint key) {
    if (RegisterHotKey(IntPtr.Zero, 0x5C01, modifiers | 0x4000, key)) { UnregisterHotKey(IntPtr.Zero, 0x5C01); return 0; }
    return Marshal.GetLastWin32Error();
  }
}
"@

# ---- reading the window ----------------------------------------------------------
function Co-Click($e) { if (-not $e) { throw "nothing to click" }; $c = Center $e; Click-At $c[0] $c[1] }
function Co-Toggle($e) {
  $p = $null
  if ($e -and $e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { return ($p.Current.ToggleState -eq [Windows.Automation.ToggleState]::On) }
  $null
}
function Co-Selected($e) {
  $p = $null
  if ($e -and $e.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref]$p)) { return [bool]$p.Current.IsSelected }
  $null
}
function Co-Value($e) { $p = $null; if ($e -and $e.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$p)) { "$($p.Current.Value)" } else { $null } }
# A control by its name: of `$coTypes` (any type when empty), not the row
# group a setting's words make.
function Co-Named($h, [string]$coName, [string[]]$coTypes) {
  foreach ($e in (All-Els $h)) {
    try {
      if ($e.Current.Name -ne $coName) { continue }
      $t = Type-Name $e
      if ($coTypes.Count -and $t -notin $coTypes) { continue }
      if (-not $coTypes.Count -and $t -in @("Group", "Text")) { continue }
      return $e
    } catch {}
  }
  $null
}
# Any element whose name or value holds the text (case ignored).
function Co-Holding($h, [string]$coText) {
  foreach ($e in (All-Els $h)) {
    try {
      if ($e.Current.Name -and $e.Current.Name.IndexOf($coText, [StringComparison]::OrdinalIgnoreCase) -ge 0) { return $e }
      $v = Co-Value $e
      if ($v -and $v.IndexOf($coText, [StringComparison]::OrdinalIgnoreCase) -ge 0) { return $e }
    } catch {}
  }
  $null
}
# Slint leaves what a scroll area hides out of the tree (native/README.md,
# lesson 6): look, then scroll the page up to its top a notch at a time,
# then down, looking after each notch.
# The wheel goes over the setting's own row when it is in view (its group,
# named as the setting), so it scrolls the page and not a list inside it
# (Models & language has a scrolling list of models in the middle).
function Co-Find($h, [scriptblock]$coLook, [string]$coRow = "") {
  $found = & $coLook
  if ($found) { return $found }
  $c = Client $h
  foreach ($coDelta in @(360, -360)) {
    for ($i = 0; $i -lt 8; $i++) {
      $row = if ($coRow) { Find-El $h $coRow "Group" } else { $null }
      $at = if ($row) { Center $row } else { @(($c.x + [int]($c.w * 0.6)), ($c.y + [int]($c.h * 0.6))) }
      # Inside the window: a row cut off at the bottom has its middle below it.
      $y = [math]::Max($c.y + 80, [math]::Min($at[1], $c.y + $c.h - 12))
      [K]::MouseTo($at[0], $y); Start-Sleep -Milliseconds 80
      [K]::Wheel($coDelta); Start-Sleep -Milliseconds 400
      $found = & $coLook
      if ($found) { return $found }
    }
  }
  $null
}
# How many pixels of a screen box are within `$coTol` of a "#rrggbb" color.
function Co-Near($coBox, [string]$coHex, [int]$coTol) {
  $r = [Convert]::ToInt32($coHex.Substring(1, 2), 16); $g = [Convert]::ToInt32($coHex.Substring(3, 2), 16); $b = [Convert]::ToInt32($coHex.Substring(5, 2), 16)
  $bmp = [Px]::Grab($coBox.x, $coBox.y, $coBox.w, $coBox.h)
  try { [Px]::CountNear($bmp, $r, $g, $b, $coTol) } finally { $bmp.Dispose() }
}
function Co-Expect($h, $coPage, $x) {
  switch ($x.kind) {
    "toggle" {
      $e = Co-Find $h { Co-Named $h $x.name @("Button", "CheckBox") } $x.name
      $state = Co-Toggle $e
      $title = "$($coPage): '$($x.name)' is $(if ($x.want) { 'on' } else { 'off' })"
      $ok = ($null -ne $state) -and ($state -eq [bool]$x.want)
      $said = if (-not $e) { "no such switch" } elseif ($null -eq $state) { "no toggle state" } else { "it is $(if ($state) { 'on' } else { 'off' })" }
    }
    "selected" {
      $e = Co-Find $h { Co-Named $h $x.name @($x.type) }
      $sel = Co-Selected $e
      $title = "$($coPage): '$($x.name)' is chosen"
      $ok = $sel -eq $true
      $said = if (-not $e) { "no $($x.type) named so" } else { "selected: $sel" }
    }
    "value" {
      $e = Co-Find $h { Co-Named $h $x.name @("Edit", "ComboBox", "Text", "Button") } $x.name
      $v = Co-Value $e
      if ($null -eq $v -and $e) { $v = (Describe $e).name }
      $title = "$($coPage): '$($x.name)' shows '$($x.want)'"
      $ok = $e -and ("$v".Trim() -eq "$($x.want)" -or "$v".IndexOf("$($x.want)", [StringComparison]::OrdinalIgnoreCase) -ge 0)
      $said = if (-not $e) { "no field named so" } else { "it shows '$v'" }
    }
    "text" {
      $e = Co-Find $h { Co-Holding $h $x.want }
      $title = "$($coPage): the page shows '$($x.want)'"
      $ok = [bool]$e
      $said = if ($e) { "in $(Type-Name $e) '$($e.Current.Name)'" } else { "nowhere in the page's accessibility tree" }
    }
    # A color field's swatch, drawn in the stored color (its hex is drawn
    # beside it but is no text in the accessibility tree): the button's
    # box on the screen has enough pixels of that color.
    "swatch" {
      $e = Co-Find $h { Co-Named $h $x.name @("Button") }
      Mouse-Away; Start-Sleep -Milliseconds 300
      $n = if ($e) { Co-Near (Rect-Of $e) $x.want 10 } else { 0 }
      $title = "$($coPage): '$($x.name)' shows the color $($x.want)"
      $ok = $n -ge 40
      $said = if (-not $e) { "no such button" } else { "$n pixels of $($x.want) in its box $(Rect-Text (Rect-Of $e))" }
    }
    # The window drawn in a stored color: a share of its client area.
    "background" {
      $c = Client $h
      Mouse-Away; Start-Sleep -Milliseconds 300
      $n = Co-Near $c $x.want 6
      $share = [math]::Round(100.0 * $n / ($c.w * $c.h), 1)
      $title = "$($coPage): the window is drawn on the background $($x.want)"
      $ok = $share -ge 20
      $said = "$share percent of the window's pixels are $($x.want)"
    }
    default { throw "unknown kind $($x.kind)" }
  }
  Check "S" ("{0}-{1}" -f $coPage, $x.kind) $title (Verdict ([bool]$ok)) $said
}
function Co-Open($h, [string]$coName) {
  $entry = Wait-Until "the sidebar entry $coName" { Entry $h $coName } 15
  Co-Click $entry
  [void](Wait-Until "the $coName page" { (Page-Title $h) -eq $coName } 15)
  Mouse-Away
  # The page reads the engine off the interface thread.
  Start-Sleep -Milliseconds 1500
}

# ---- the run -----------------------------------------------------------------------
try {
  # A hosted runner's screen is 1024 x 768, too small for the Large window
  # the plan saves (the window then fits the work area, as today's does):
  # the screen a person with that setting has, as the page proofs set it.
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null; Start-Sleep -Seconds 2 } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
  $wa = [W]::WorkArea()
  Note "work area $($wa.R - $wa.L) x $($wa.B - $wa.T)"
  $psi = New-Object Diagnostics.ProcessStartInfo $exePath
  $psi.UseShellExecute = $false
  $script:proc = [Diagnostics.Process]::Start($psi)
  [void]$script:proc.Handle
  Log "started the installed native Scribe as a person does (no arguments), pid $($script:proc.Id)"
  $h = Wait-Window
  Start-Sleep -Seconds 4
  [void](Bring-Front $h)

  Try-Check "S" "size" "The window opens at the size set in Appearance" {
    $c = Client $h
    $want = @($coPlan.ui.windowSize)
    $ok = [math]::Abs($c.w - $want[0]) -le 2 -and [math]::Abs($c.h - $want[1]) -le 2
    Check "S" "size" "The window opens at the size set in Appearance ($($want[0]) x $($want[1]))" (Verdict $ok) "client area $($c.w) x $($c.h) at 100 percent"
  }
  Try-Check "S" "developer" "The sidebar has Developer (Developer settings on)" {
    Check "S" "developer" "The sidebar has Developer (Developer settings on)" (Verdict ([bool](Entry $h "Developer"))) "sidebar: $(@(Find-All $h 'TabItem' | ForEach-Object { $_.Current.Name }) -join ', ')"
  }

  # The installed copy takes the global hotkeys with no flag
  # (native/src/this_copy.rs), the user's own: Windows refuses another
  # program's RegisterHotKey for the seeded Paste last transcript and the
  # default Open Scribe, and gives the replaced default Paste key to anyone.
  # Nothing is pressed.
  Try-Check "S" "hotkeys" "Scribe holds the seeded global hotkeys" {
    $held = @{ "Ctrl+Alt+B (Paste last transcript, seeded)" = @(0x42, $true); "Ctrl+Alt+F (Open Scribe)" = @(0x46, $true); "Ctrl+Alt+V (the Paste default the seed replaced)" = @(0x56, $false) }
    foreach ($k in $held.Keys) {
      $code = [HeldKeys]::Probe(3, [uint32]$held[$k][0])
      $want = $held[$k][1]
      $title = if ($want) { "Windows says $k is held by Scribe" } else { "Windows says $k is free" }
      $ok = if ($want) { $code -eq 1409 } else { $code -eq 0 }
      Check "S" ("hotkeys-" + ($k -split ' ')[0]) $title (Verdict $ok) "RegisterHotKey from the check: $(if ($code -eq 0) { 'succeeded, so nobody holds it' } elseif ($code -eq 1409) { 'refused, another program holds it' } else { "error $code" })"
    }
  }

  $i = 0
  foreach ($pg in $coPlan.ui.pages) {
    $i++
    Try-Check "S" $pg.page "The $($pg.page) page shows the carried values" {
      $h = Hwnd
      [void](Bring-Front $h)
      Co-Open $h $pg.page
      if ($pg.tab) {
        Co-Click (Wait-Until "the $($pg.tab) tab" { Find-El $h $pg.tab "TabItem" } 10)
        Mouse-Away; Start-Sleep -Milliseconds 1500
      }
      $name = ("{0:D2}-{1}{2}" -f $i, ($pg.page -replace '[^A-Za-z]', ''), $(if ($pg.tab) { "-" + $pg.tab } else { "" }))
      Dump-Tree $h $name
      Shot-Client $h $name | ForEach-Object { $_.Dispose() }
      foreach ($x in $pg.expect) {
        Co-Expect $h $(if ($pg.tab) { "$($pg.page) ($($pg.tab))" } else { $pg.page }) $x
      }
      if (-not $pg.expect.Count) { Check "S" $pg.page "The $($pg.page) page opens" "pass" "opened from the sidebar" }
    }
  }

  # Minimize to tray is off in the plan: closing the window ends Scribe, as
  # today's does, through the usual exit (the engine stopped, the database
  # closed), so the data compared after it is what a quit leaves.
  Try-Check "S" "quit" "Closing the window quits Scribe (Minimize to tray off) with exit code 0" {
    $h = Hwnd
    [void](Bring-Front $h)
    # WM_CLOSE, what the title bar's close button sends.
    [void][W]::PostMessage($h, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
    $exited = $script:proc.WaitForExit(60000)
    $code = if ($exited) { $script:proc.ExitCode } else { "still running after 60 s" }
    Check "S" "quit" "Closing the window quits Scribe (Minimize to tray off) with exit code 0" (Verdict ($exited -and $script:proc.ExitCode -eq 0)) "exit: $code"
  }
} catch {
  Check "S" "run" "The carry-over window run finished" "fail" "it stopped: $($_.Exception.Message)"
} finally {
  if ($script:proc -and -not $script:proc.HasExited) { $script:proc.Kill(); [void]$script:proc.WaitForExit(10000); Note "the shell was still running and was stopped" }
  Save-Report
}
exit 0
