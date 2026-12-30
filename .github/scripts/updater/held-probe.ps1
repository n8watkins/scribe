# TEMPORARY, removed before this branch is reviewed: what a silent update does
# when something opens Scribe.exe (neither write nor delete sharing) in the
# moment between the setup's last look at who has the file open and its writing
# it, as a scanner can. To hit that moment on purpose, three programs hold the
# file in turn, each taking it when the one before is ended: today's setup ends
# the first two itself, in its two checks for a running app.
#
# Keep this file ASCII.
param([Parameter(Mandatory)] [string] $OldSetup, [Parameter(Mandatory)] [string] $NewSetup)

$ErrorActionPreference = "Stop"
if (-not $env:GITHUB_ACTIONS) { throw "CI only" }
$folder = Join-Path $env:LOCALAPPDATA "Scribe"
$exe = Join-Path $folder "Scribe.exe"

if (-not ("Next" -as [type])) {
  Add-Type @"
using System; using System.Diagnostics; using System.IO; using System.Threading;
public static class Next {
  public static FileStream Held;
  // Takes the file as soon as the program with this id has ended.
  public static void TakeAfter(int id, string file) {
    var before = Process.GetProcessById(id); var handle = before.SafeHandle;
    new Thread(() => {
      before.WaitForExit();
      for (int i = 0; i < 100000 && Held == null; i++) {
        try { Held = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.Read); } catch (IOException) { }
      }
    }) { IsBackground = true, Priority = ThreadPriority.Highest }.Start();
  }
}
"@
}

function State {
  $entry = @(Get-ChildItem "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall" | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object { $_.DisplayName -eq "Scribe" })
  $version = if (Test-Path $exe) { (Get-Item $exe).VersionInfo.ProductVersion } else { "missing" }
  "Scribe.exe is $version; Installed apps says $($entry.DisplayVersion -join ', '); running: $(@(Get-Process Scribe -ErrorAction SilentlyContinue).Count)"
}

function Run([string] $file, [string] $arguments) {
  $process = Start-Process $file -ArgumentList $arguments -PassThru
  [void]$process.Handle
  $ended = $process.WaitForExit(120000)
  if (-not $ended) { $process | Stop-Process -Force }
  "$(Split-Path $file -Leaf) $arguments`: exit code $(if ($ended) { $process.ExitCode } else { 'none after 120 s' }), $([math]::Round(((Get-Date) - $process.StartTime).TotalSeconds, 1)) s"
}

$firstScript = Join-Path $env:RUNNER_TEMP "hold-first.ps1"
$secondScript = Join-Path $env:RUNNER_TEMP "hold-second.ps1"
$ready = Join-Path $env:RUNNER_TEMP "hold-ready"
Set-Content $firstScript @'
param([string] $Target, [string] $Ready)
$held = [IO.File]::Open($Target, "Open", "Read", "Read")
Set-Content "$Ready-1" "1"
Start-Sleep 600
'@
Set-Content $secondScript @'
param([string] $Target, [string] $Ready, [int] $After)
$one = Get-Process -Id $After
[void]$one.Handle
Set-Content "$Ready-2" "1"
$one.WaitForExit()
$held = $null
while (-not $held) { try { $held = [IO.File]::Open($Target, "Open", "Read", "Read") } catch { } }
Start-Sleep 600
'@

foreach ($round in 1..3) {
  Write-Host "=== round $round"
  Get-Process Scribe -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep -Seconds 2
  if (Test-Path "$folder\uninstall.exe") { [void](Run "$folder\uninstall.exe" "/S _?=$folder") }
  Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
  Write-Host "  $(Run $OldSetup '/S')"
  Write-Host "  before: $(State)"
  $one = $null; $two = $null; [Next]::Held = $null
  try {
    Remove-Item "$ready-*" -ErrorAction SilentlyContinue
    $one = Start-Process pwsh -ArgumentList "-NoProfile", "-File", $firstScript, "-Target", $exe, "-Ready", $ready -PassThru
    [void]$one.Handle
    $two = Start-Process pwsh -ArgumentList "-NoProfile", "-File", $secondScript, "-Target", $exe, "-Ready", $ready, "-After", $one.Id -PassThru
    [void]$two.Handle
    [Next]::TakeAfter($two.Id, $exe)
    $since = Get-Date
    while (-not ((Test-Path "$ready-1") -and (Test-Path "$ready-2")) -and ((Get-Date) - $since).TotalSeconds -lt 30) { Start-Sleep -Milliseconds 200 }
    Write-Host "  held: $(Test-Path "$ready-1"), next one ready: $(Test-Path "$ready-2")"
    Write-Host "  $(Run $NewSetup '/S /UPDATE /R /ARGS --minimized')"
    Start-Sleep -Seconds 3
    Write-Host "  after: $(State)"
    Write-Host "  ended by the setup: first $($one.HasExited), second $($two.HasExited); the third has the file: $($null -ne [Next]::Held)"
  } finally {
    foreach ($holder in $one, $two) { if ($holder -and -not $holder.HasExited) { $holder | Stop-Process -Force } }
    Start-Sleep -Seconds 1
    if ([Next]::Held) { [Next]::Held.Dispose() }
  }
}
Get-Process Scribe -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 2
Write-Host (Run "$folder\uninstall.exe" "/S _?=$folder")
Remove-Item $folder, (Join-Path $env:LOCALAPPDATA "com.natkins.scribe"), (Join-Path $env:APPDATA "com.natkins.scribe") -Recurse -Force -ErrorAction SilentlyContinue
