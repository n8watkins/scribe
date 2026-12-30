# TEMPORARY, removed before this branch is reviewed: how long an ordinary
# silent update takes with main's hooks and with this branch's, the same files
# in both setups, taken in turn on one machine. Nothing holds a file.
#
# Keep this file ASCII.
param([Parameter(Mandatory)] [string] $From, [Parameter(Mandatory)] [string] $Before, [Parameter(Mandatory)] [string] $After, [int] $Rounds = 8)

$ErrorActionPreference = "Stop"
if (-not $env:GITHUB_ACTIONS) { throw "CI only" }
$folder = Join-Path $env:LOCALAPPDATA "Scribe"

function Run([string] $file, [string] $arguments) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $process = Start-Process $file -ArgumentList $arguments -PassThru
  [void]$process.Handle
  if (-not $process.WaitForExit(120000)) { throw "$file did not end" }
  if ($process.ExitCode -ne 0) { throw "$file ended with $($process.ExitCode)" }
  $clock.Elapsed.TotalSeconds
}

$times = @{ before = @(); after = @() }
foreach ($round in 1..$Rounds) {
  $order = if ($round % 2) { "before", "after" } else { "after", "before" }
  foreach ($kind in $order) {
    if (Test-Path "$folder\uninstall.exe") { [void](Run "$folder\uninstall.exe" "/S _?=$folder") }
    Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
    [void](Run $From "/S")
    $times[$kind] += Run $(if ($kind -eq "before") { $Before } else { $After }) "/S /UPDATE"
  }
}
foreach ($kind in "before", "after") {
  $sorted = @($times[$kind] | Sort-Object)
  $line = "an ordinary silent update, $kind`: median $([math]::Round(($sorted[[int]($Rounds / 2) - 1] + $sorted[[int]($Rounds / 2)]) / 2, 2)) s, all: $(($sorted | ForEach-Object { [math]::Round($_, 2) }) -join ', ')"
  Write-Host $line
  $line | Add-Content $env:GITHUB_STEP_SUMMARY
}
[void](Run "$folder\uninstall.exe" "/S _?=$folder")
Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
