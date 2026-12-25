# The self-test of pages.ps1, on pages made up for it, which open no window:
# every page runs whatever became of the one before it, each way a page can
# fail fails the run and is named, and nothing a page started stays behind.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\pages.selftest.ps1
#
# Windows PowerShell 5.1, as the proofs run (native-proofs.yml, the shell
# job), and on a CI runner only, as pages.ps1 itself. Exits 1 when any
# expectation fails, and says which.
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "pages.selftest.ps1 runs pages.ps1, which runs on a GitHub-hosted runner only" }

$scratch = Join-Path ([IO.Path]::GetTempPath()) ("pages-selftest-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
$scripts = Join-Path $scratch "scripts"
New-Item -ItemType Directory -Force $scripts, (Join-Path $scratch "exe") | Out-Null
# The made-up runs' tables stay out of the job's summary.
$env:GITHUB_STEP_SUMMARY = Join-Path $scratch "summary.md"

$FAILED = New-Object System.Collections.ArrayList
$COUNT = 0
function Expect([string]$what, [bool]$ok, [string]$seen = "") {
  $script:COUNT++
  if ($ok) { Write-Host "ok      $what" } else { Write-Host "FAILED  $what$(if ($seen) { ': ' + $seen })"; [void]$FAILED.Add($what) }
}

# In place of the shell: a program that only waits, two minutes at most.
$exe = Join-Path $scratch "exe\pages-selftest-program.exe"
Add-Type -TypeDefinition "public static class PagesSelfTest { public static void Main() { System.Threading.Thread.Sleep(120000); } }" -OutputAssembly $exe -OutputType ConsoleApplication
function Still-Running { @(Get-Process -Name "pages-selftest-program" -ErrorAction SilentlyContinue).Count }

# A page's script: the parameters each of them takes, and the report each
# writes. A check is written "id:result".
$PAGE_HEAD = @'
param([Parameter(Mandatory)] [string]$Exe, [string]$Out, [int]$LimitSeconds)
function Report([string[]]$checks, [string]$stopped = "") {
  $report = [ordered]@{ checks = @($checks | ForEach-Object { $id, $result = $_ -split ":"; [ordered]@{ id = $id; result = $result; evidence = "$id is 50% there" } }) }
  if ($stopped) { $report.stopped = $stopped }
  [IO.File]::WriteAllText((Join-Path $Out "report.json"), ($report | ConvertTo-Json -Depth 4))
}
'@
function New-Page([string]$name, [string]$body) { Set-Content (Join-Path $scripts "$name.ps1") ($PAGE_HEAD + "`r`n" + $body) -Encoding ascii }
New-Page "good" 'Write-Host "the good page speaks"; Write-Host "its limit: $LimitSeconds"; Report @("one:pass", "two:pass"); exit 0'
New-Page "bad" 'Report @("one:pass", "row-menu:fail"); exit 1'
New-Page "unrun" 'Report @("one:pass", "export:not-run"); exit 0'
New-Page "stopped" 'Report @("one:pass") "the window went away"; exit 1'
New-Page "silent" 'exit 3'
New-Page "leaves" 'Start-Process $Exe -WindowStyle Hidden; Report @("one:pass"); exit 0'
New-Page "slow" 'Start-Process $Exe -WindowStyle Hidden; Start-Sleep -Seconds 100; Report @("one:pass"); exit 0'
New-Page "last" 'Report @("one:pass"); exit 0'

# One run of pages.ps1: what it printed, its exit code and its output folder.
function Run-Pages([string]$pages, [double]$minutes = 20) {
  $folder = Join-Path $scratch ("out-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
  $said = @(powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot "pages.ps1") -Exe $exe -Pages $pages -Out $folder -Scripts $scripts -PageLimitMinutes $minutes)
  $code = $LASTEXITCODE
  # Not as they are: the log would take a made-up page's error for its own.
  foreach ($line in $said) { Write-Host "        | $line" }
  [pscustomobject]@{ said = $said; code = $code; folder = $folder; errors = @($said | Where-Object { $_ -like "::error *" }) }
}
function Has-Report($run, [string]$page) { Test-Path (Join-Path $run.folder "$page\report.json") }

$run = Run-Pages "good,bad,unrun,stopped,silent,leaves,unwritten,last"
Expect "a run with failed pages fails" ($run.code -eq 1) "exit code $($run.code)"
$wanted = @(
  "::error title=The bad page failed::bad: row-menu (fail): row-menu is 50%25 there"
  "::error title=The unrun page failed::unrun: export (not-run): export is 50%25 there"
  "::error title=The stopped page failed::stopped: it stopped early: the window went away"
  "::error title=The silent page failed::silent: it left no report; its script exited with 3"
)
Expect "each page that failed has an error of its own, with its failed checks, and no other page has" (($run.errors -join "`n") -eq ($wanted -join "`n")) ($run.errors -join " / ")
$ran = @("good", "bad", "unrun", "stopped", "leaves", "last" | Where-Object { Has-Report $run $_ })
Expect "every page ran, whatever became of the one before it" ($ran.Count -eq 6) "ran: $($ran -join ', ')"
$at = @("::group::The good page", "the good page speaks", "::endgroup::" | ForEach-Object { [array]::IndexOf($run.said, $_) })
Expect "what a page prints is in the log, in the page's group" ($at[0] -ge 0 -and $at[1] -gt $at[0] -and $at[2] -gt $at[1]) "lines $($at -join ', ')"
Expect "a page's script gets a time limit three minutes under the page's" ($run.said -contains "its limit: 1020") "$($run.said -like 'its limit: *')"
$at = @($wanted[0], "::group::The unrun page" | ForEach-Object { [array]::IndexOf($run.said, $_) })
Expect "a page's error is in the log before the next page starts, for a job that is stopped later" ($at[0] -ge 0 -and $at[1] -gt $at[0]) "lines $($at -join ', ')"
Expect "a program a page left running is stopped" ((Still-Running) -eq 0 -and @($run.said | Where-Object { $_ -like "still running: pages-selftest-program *" }).Count -eq 1) "$(Still-Running) running"
Expect "a page whose script does not exist yet is said, and does not fail" ($run.said -contains "::notice::native/scripts/unwritten.ps1 does not exist yet: no proof for this page")
$table = @(Get-Content $env:GITHUB_STEP_SUMMARY)
Expect "the summary has a line for each page" ($table.Count -eq 10 -and @($table | Where-Object { $_ -like "| bad | FAILED | 2 | *" }).Count -eq 1 -and @($table | Where-Object { $_ -like "| last | passed | 1 | *" }).Count -eq 1) ($table -join " / ")

$run = Run-Pages "slow,good" 0.2
Expect "a page that does not end is stopped, and named" ($run.code -eq 1 -and ($run.errors -join "`n") -eq "::error title=The slow page failed::slow: it left no report; it was stopped after 0.2 minutes") ($run.errors -join " / ")
Expect "what it had started is stopped with it" ((Still-Running) -eq 0) "$(Still-Running) running"
Expect "the page after it runs" (Has-Report $run "good")
Expect "with so short a page limit, its script gets half of it" ($run.said -contains "its limit: 6") "$($run.said -like 'its limit: *')"

$run = Run-Pages "good,unwritten,last"
Expect "a run with no failed page passes, without an error" ($run.code -eq 0 -and $run.errors.Count -eq 0) "exit code $($run.code)"

Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
Write-Host ""
Write-Host "$COUNT expectations, $($FAILED.Count) failed (Windows PowerShell $($PSVersionTable.PSVersion))"
if ($FAILED.Count) { foreach ($f in $FAILED) { Write-Host "FAILED  $f" }; exit 1 }
exit 0
