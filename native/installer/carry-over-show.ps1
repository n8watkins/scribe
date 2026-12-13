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
# lesson 6): look, then scroll the page down a few notches and look again.
function Co-Find($h, [scriptblock]$coLook) {
  $found = & $coLook
  if ($found) { return $found }
  $c = Client $h
  for ($i = 0; $i -lt 8; $i++) {
    [K]::MouseTo($c.x + [int]($c.w * 0.6), $c.y + [int]($c.h * 0.6)); Start-Sleep -Milliseconds 80
    [K]::Wheel(-360); Start-Sleep -Milliseconds 400
    $found = & $coLook
    if ($found) { return $found }
  }
  $null
}
function Co-Expect($h, $coPage, $x) {
  switch ($x.kind) {
    "toggle" {
      $e = Co-Find $h { Co-Named $h $x.name @("Button", "CheckBox") }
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
      $e = Co-Find $h { Co-Named $h $x.name @("Edit", "ComboBox", "Text", "Button") }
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
