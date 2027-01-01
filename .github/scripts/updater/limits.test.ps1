# Checks limits.ps1 with Windows' own ping.exe as the program that never ends.
# Installs nothing and stops only what it started. Run by native-updater.yml
# before the long build. Needs PowerShell 7 on Windows.
#
# Keep this file ASCII.
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "limits.ps1")

$cmd = Join-Path $env:SystemRoot "System32\cmd.exe"
$ping = Join-Path $env:SystemRoot "System32\ping.exe"
$failed = New-Object System.Collections.Generic.List[string]
function Expect([string] $name, [bool] $ok, [string] $detail = "") {
  if ($ok) { Write-Host "  PASS  $name" } else { Write-Host "  FAIL  $name $detail"; $failed.Add($name) }
}
function Pings { @(Get-Process -Name ping -ErrorAction SilentlyContinue | ForEach-Object Id) }
# Whether only the bystander still runs. A program that was stopped is listed
# for a moment more, so this waits for that; one that goes on for 10 seconds was
# not stopped.
function Test-OnlyBystander {
  $waited = [Diagnostics.Stopwatch]::StartNew()
  while ((Pings).Count -gt 1 -and $waited.Elapsed.TotalSeconds -lt 10) { Start-Sleep -Milliseconds 100 }
  (Pings).Count -eq 1
}

# Started before everything else, by this script but by none of the programs
# below: it must survive all of them.
$bystander = Start-Process $ping -ArgumentList "-n 600 127.0.0.1" -PassThru -WindowStyle Hidden
try {
  $result = Invoke-Limited $cmd "/c exit 0"
  Expect "a program that ends with 0 is fine" ($result.Ok -and $result.ExitCode -eq 0) $result.Detail

  $result = Invoke-Limited $cmd "/c exit 3"
  Expect "another exit code is not, and is named" (-not $result.Ok -and $result.ExitCode -eq 3 -and $result.Detail -eq "(was 3)") $result.Detail

  $clock = [Diagnostics.Stopwatch]::StartNew()
  $printed = @(Invoke-Limited $ping "-n 600 127.0.0.1" -seconds 4 6>&1)
  $result = $printed[-1]
  $printed = ($printed | Select-Object -SkipLast 1 | Out-String -Width 1000)
  Write-Host $printed
  Expect "a limit lists the program, its parent and its command line" ($printed -match "(?mi)^    ping\.exe pid \d+, parent $PID \(this test\), started [\d:]+: .*-n 600 127\.0\.0\.1")
  Expect "a program that never ends fails after its limit" (-not $result.Ok -and $null -eq $result.ExitCode -and $result.Detail -like "*did not end within 4 s*ping*") $result.Detail
  Expect "in seconds, not minutes" ($clock.Elapsed.TotalSeconds -lt 60) "(took $($clock.Elapsed.TotalSeconds) s)"
  Expect "and is stopped" (Test-OnlyBystander) "(running: $(Pings))"

  # What Start-Process -Wait would wait for without end: the program is done,
  # but one it started is not.
  $result = Invoke-Limited $cmd "/c start /b ping -n 600 127.0.0.1" -after 4
  Expect "a program left behind is found and named" (-not $result.Ok -and $result.ExitCode -eq 0 -and $result.Detail -like "*ended with 0*still ran*ping*") $result.Detail
  Expect "and is stopped too" (Test-OnlyBystander) "(running: $(Pings))"

  $result = Invoke-Limited $cmd "/c start /b ping -n 4 127.0.0.1" -after 30
  Expect "one that ends a little later is waited for" $result.Ok $result.Detail

  # The watchdog ends its whole script, so it gets one of its own.
  $script = Join-Path ([IO.Path]::GetTempPath()) "limits-watchdog-check.ps1"
  @"
. '$(Join-Path $PSScriptRoot "limits.ps1")'
Start-Watchdog 5
Set-Progress 'the invented check'
`$null = Start-Process '$ping' -ArgumentList '-n 600 127.0.0.1' -PassThru -NoNewWindow
[System.Threading.Thread]::Sleep(300000)
'never reached'
"@ | Set-Content $script -Encoding ascii
  $clock.Restart()
  # Its program shares this output, so reading it to the end also proves that
  # nothing keeps the step open.
  $output = (& (Get-Process -Id $PID).Path -NoProfile -File $script 2>&1 | Out-String)
  $code = $LASTEXITCODE
  Remove-Item $script
  Write-Host (($output -split "`r?`n" | Where-Object { $_ -match "FAIL|started" }) -join "`n")
  Expect "the watchdog ends a blocked script" ($code -ne 0 -and $output -notlike "*never reached*" -and $clock.Elapsed.TotalSeconds -lt 90) "(code $code after $($clock.Elapsed.TotalSeconds) s)"
  Expect "it says what had finished last" ($output -like "*nothing finished for 5 s after: the invented check*")
  Expect "it lists the script's program" ($output -match "(?m)^\s+ping\S* pid \d+, parent \d+ \(this test\), started .*-n 600")
  Expect "and stops it" (Test-OnlyBystander) "(running: $(Pings))"

  Expect "a program the test did not start by those calls still runs" (-not $bystander.HasExited)
} finally {
  if (-not $bystander.HasExited) { Stop-Process -Id $bystander.Id -Force }
}
$global:LASTEXITCODE = 0
if ($failed.Count -gt 0) { throw "$($failed.Count) check(s) failed: $($failed -join '; ')" }
Write-Host "All checks of the time limits passed."
