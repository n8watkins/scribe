# Several pages' Stage 4 proofs on one machine, one after the other
# (native-proofs.yml, the page job): for each page of -Pages its own script,
# native\scripts\<page>.ps1, in a process and an output folder of its own.
#
# - Every page runs, whatever became of the one before it. Its script gets a
#   time limit a little under -PageLimitMinutes (-LimitSeconds), at which it
#   leaves its remaining checks out and writes its report. A page that takes
#   longer than -PageLimitMinutes is stopped with everything it started: the
#   script's own limit cannot end a call that never comes back.
# - After each page, what it left behind is cleared away for the next one:
#   programs from the exe's folder, and a key or mouse button still held.
# - Every page that failed has an error of its own, which names its failed
#   checks, and the job's summary has a line for each page. Both are written
#   right after the page, so they are there even when the job itself is
#   stopped at its time limit later.
#
# A page fails when its script says so (its exit code), stopped early or left
# no report.json, and when a check in the report failed or did not run. A page
# listed before its script exists (its golden pictures and tests, which the
# shell and kit jobs run, come first) has nothing to run yet: a notice says
# so, and it does not fail.
#
# For a throwaway CI runner only, as the scripts it starts. It refuses to run
# anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\pages.ps1 `
#     -Exe native\target\release\scribe-native.exe -Pages models,about -Out pages-out
#
# Writes to -Out a folder per page, with what the page's script writes. Exits 1
# when a page failed. Its self-test is pages.selftest.ps1.
param(
  [Parameter(Mandatory)] [string]$Exe,
  # Comma-separated NATIVE_PAGES names.
  [Parameter(Mandatory)] [string]$Pages,
  [string]$Out = "pages-out",
  # Where the pages' scripts are, when not beside this one: the self-test's.
  [string]$Scripts = "",
  # About three times what the longest page takes.
  [double]$PageLimitMinutes = 20
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "pages.ps1 starts scripts that take the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$outPath = (Resolve-Path $Out).Path
# Not the parameter's default: Windows PowerShell has no $PSScriptRoot yet
# when it fills in the defaults of a script started with -File.
if (-not $Scripts) { $Scripts = $PSScriptRoot }
$names = @($Pages -split "," | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if (-not $names.Count) { throw "-Pages names no page" }
# The release exe, and the proof programs built beside it.
$programs = @(Get-ChildItem (Split-Path -Parent $exePath) -Filter *.exe | ForEach-Object { $_.BaseName })
# The scripts' own limit: three minutes less, a little more than the longest
# check takes, and with a page limit too short for that (the self-test's)
# half of it.
$limitSeconds = [int][math]::Max($PageLimitMinutes * 60 - 180, $PageLimitMinutes * 30)

Add-Type -Namespace Pages -Name Held -MemberDefinition @"
[DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vk);
[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
"@

# A page's script, on this console, so that the job's log has its lines as it
# writes them. Gives its exit code, or $null when it was stopped at the limit.
function Run-Script([string]$file, [string]$folder) {
  $psi = New-Object Diagnostics.ProcessStartInfo "powershell.exe"
  $psi.UseShellExecute = $false
  $psi.Arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$file`" -Exe `"$exePath`" -Out `"$folder`" -LimitSeconds $limitSeconds"
  $run = [Diagnostics.Process]::Start($psi)
  if ($run.WaitForExit([int]($PageLimitMinutes * 60000))) { return $run.ExitCode }
  Write-Host "not done after $PageLimitMinutes minutes: stopping it and what it started"
  taskkill /PID $run.Id /T /F | Out-Host
  [void]$run.WaitForExit(10000)
  $null
}

function Clear-Away {
  foreach ($left in @(Get-Process -Name $programs -ErrorAction SilentlyContinue)) {
    Write-Host "still running: $($left.ProcessName) ($($left.Id)); stopping it"
    Stop-Process -Id $left.Id -Force -ErrorAction SilentlyContinue
    [void]$left.WaitForExit(10000)
  }
  foreach ($key in @(@{ name = "Shift"; vk = 0x10 }, @{ name = "Ctrl"; vk = 0x11 }, @{ name = "Alt"; vk = 0x12 })) {
    if ([Pages.Held]::GetAsyncKeyState($key.vk) -lt 0) {
      Write-Host "still held: $($key.name); releasing it"
      [Pages.Held]::keybd_event([byte]$key.vk, 0, 2, [UIntPtr]::Zero)
    }
  }
  if ([Pages.Held]::GetAsyncKeyState(1) -lt 0) {
    Write-Host "still held: the left mouse button; releasing it"
    [Pages.Held]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
  }
}

# How many checks a page's report has, and what is wrong with its run: nothing
# when it passed.
function Judge([string]$folder, $code) {
  $ended = if ($null -eq $code) { "it was stopped after $PageLimitMinutes minutes" } elseif ($code -ne 0) { "its script exited with $code" } else { "" }
  $file = Join-Path $folder "report.json"
  if (-not (Test-Path $file)) { return @{ checks = 0; faults = @(@("it left no report", $ended) | Where-Object { $_ }) } }
  $read = Get-Content -Raw -Encoding UTF8 $file | ConvertFrom-Json
  $checks = @($read.checks | Where-Object { $_ })
  $faults = @($checks | Where-Object { $_.result -in @("fail", "not-run") } | ForEach-Object { "$($_.id) ($($_.result)): $($_.evidence)" })
  if ($read.stopped) { $faults += "it stopped early: $($read.stopped)" }
  if (-not $checks.Count) { $faults += "its report has no check" }
  # An exit code of 1 says no more than the faults above.
  if ($ended -and ($null -eq $code -or -not $faults.Count)) { $faults += $ended }
  @{ checks = $checks.Count; faults = $faults }
}

# A text as part of a workflow command, which is one line, cut to a length
# that is still read.
function One-Line([string]$text) {
  if ($text.Length -gt 300) { $text = $text.Substring(0, 300) + "..." }
  $text.Replace("%", "%25").Replace("`r", "%0D").Replace("`n", "%0A")
}

# Plain ASCII, with no -Encoding: utf8 would begin the file with a byte order
# mark, in front of the table.
function Summary([string]$line) { if ($env:GITHUB_STEP_SUMMARY) { Add-Content $env:GITHUB_STEP_SUMMARY $line } }

Summary "| Page | Result | Checks | Minutes |"
Summary "| --- | --- | --- | --- |"
$failed = 0
foreach ($name in $names) {
  $file = Join-Path $Scripts "$name.ps1"
  if (-not (Test-Path $file)) {
    Write-Host "::notice::native/scripts/$name.ps1 does not exist yet: no proof for this page"
    Summary "| $name | no proof yet | 0 | 0 |"
    continue
  }
  $folder = Join-Path $outPath $name
  New-Item -ItemType Directory -Force $folder | Out-Null
  $began = Get-Date
  Write-Host "::group::The $name page"
  $judged = try {
    $code = Run-Script $file $folder
    Clear-Away
    Judge $folder $code
  } catch { @{ checks = 0; faults = @("pages.ps1 could not finish it: $($_.Exception.Message)") } }
  Write-Host "::endgroup::"
  $faults = @($judged.faults)
  $says = if ($faults.Count) { "FAILED" } else { "passed" }
  $minutes = [math]::Round(((Get-Date) - $began).TotalMinutes, 1)
  Write-Host "${name}: $says, $($judged.checks) checks, $minutes minutes"
  Summary "| $name | $says | $($judged.checks) | $minutes |"
  if ($faults.Count) {
    $failed++
    $some = @($faults | Select-Object -First 8 | ForEach-Object { One-Line $_ })
    if ($faults.Count -gt 8) { $some += "and $($faults.Count - 8) more" }
    Write-Host "::error title=The $name page failed::${name}: $($some -join '; ')"
  }
}

Write-Host "$($names.Count) pages, $failed failed"
if ($failed) { exit 1 }
exit 0
