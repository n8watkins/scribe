# The update test job's scenarios (.github/workflows/updater.yml,
# docs/NATIVE-PHASE2.md step 6). Runs on a throwaway Windows runner: it
# installs and uninstalls Scribe and Scribe Dev, writes the sign-in entry and
# serves updates from 127.0.0.1, so it must never run on a real PC.
#
#   the shadow run   0.98.0 downloads and verifies 0.99.0 natively, logs it,
#                    starts no installer and keeps running;
#   once per version a second start does not download 0.99.0 again;
#   the refusals     each leaves 0.98.0 running and unchanged (a changed
#                    byte, another key, no signed version, another version,
#                    Scribe Dev's setup, an older feed, a missing file, a
#                    stall, a body over the cap);
#   Scribe Dev       reads only the Dev feed;
#   old folders      the next start removes download folders a run left;
#   the plugin       0.98.0 installs 0.99.0 through tauri-plugin-updater as
#                    today, relaunched with its sign-in argument;
#   a downgrade      the published v0.16.3 setup run by hand with /S /UPDATE
#                    over 0.99.0, recorded, not judged.
param(
  [Parameter(Mandatory)] [string] $Work,        # an empty folder for the feeds
  [Parameter(Mandatory)] [string] $Setup98,     # Scribe 0.98.0, test-updates
  [Parameter(Mandatory)] [string] $Setup99,     # Scribe 0.99.0, the update
  [Parameter(Mandatory)] [string] $DevSetup98,  # Scribe Dev 0.98.0, test-updates
  [Parameter(Mandatory)] [string] $OldSetup,    # the published v0.16.3 setup
  [Parameter(Mandatory)] [string] $PubKey,      # the job key's public half (.pub file)
  # Each setup below has its signature next to it (<setup>.sig). $Setup99 is
  # signed as release.yml signs: the job key, --app-version 0.99.0.
  [Parameter(Mandatory)] [string] $OtherSigned,   # the same bytes, another key
  [Parameter(Mandatory)] [string] $UnboundSigned, # the job key, no --app-version
  [Parameter(Mandatory)] [string] $DevNamed,      # signed as "Scribe Dev_0.99.0_x64-setup.exe"
  [int] $Port = 47970
)

$ErrorActionPreference = "Stop"
if (-not $env:GITHUB_ACTIONS) { throw "CI only: this script installs and uninstalls Scribe and changes its sign-in entry" }

$failures = New-Object System.Collections.Generic.List[string]
$summary = New-Object System.Collections.Generic.List[string]
$base = "http://127.0.0.1:$Port"
$key = (Get-Content $PubKey -Raw).Trim()
function Signature([string] $setup) { (Get-Content "$setup.sig" -Raw).Trim() }
$sig = Signature $Setup99
$sigOther = Signature $OtherSigned
$sigUnbound = Signature $UnboundSigned
$sigDevNamed = Signature $DevNamed

$stable = @{
  Exe = Join-Path $env:LOCALAPPDATA "Scribe\Scribe.exe"
  Log = Join-Path $env:LOCALAPPDATA "com.natkins.scribe\logs\Scribe.log"
  Data = Join-Path $env:APPDATA "com.natkins.scribe"
  # The last version the shadow run verified (updates::VERIFIED_MEMO).
  Memo = Join-Path $env:LOCALAPPDATA "com.natkins.scribe\update-verified.txt"
  Uninstall = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Scribe"
}
$dev = @{
  Exe = Join-Path $env:LOCALAPPDATA "Scribe Dev\Scribe Dev.exe"
  Log = Join-Path $env:LOCALAPPDATA "com.natkins.scribe.dev\logs\Scribe Dev.log"
  Memo = Join-Path $env:LOCALAPPDATA "com.natkins.scribe.dev\update-verified.txt"
}
$outcomePattern = 'Update check \(native\): (?<outcome>.+? verified|.+? refused: .*|check failed: .*|up to date .*|skipped: .*)$'

function Check([string] $name, [bool] $ok, [string] $detail = "") {
  if ($ok) { Write-Host "  PASS  $name" }
  else { Write-Host "  FAIL  $name $detail"; $failures.Add($name) }
}

function Write-Json([string] $path, $value) {
  $full = Join-Path $Work $path
  New-Item -ItemType Directory -Force -Path (Split-Path $full) | Out-Null
  $value | ConvertTo-Json -Depth 5 | Set-Content $full -Encoding utf8
}

function Feed([string] $version, [string] $file, [string] $signature) {
  return [ordered]@{
    version = $version
    notes = "Update test $version"
    pub_date = "2026-11-30T00:00:00Z"
    platforms = @{ "windows-x86_64" = @{ url = "$base/$file"; signature = $signature } }
  }
}

# What the updater plugin finds: nothing newer, except in the plugin scenario.
function Set-PluginFeed($feed) { Write-Json "plugin/latest.json" $feed }

function Stop-Scribe {
  foreach ($name in "Scribe", "Scribe Dev") {
    Get-Process -Name $name -ErrorAction SilentlyContinue | Stop-Process -Force
  }
  Start-Sleep -Seconds 2
}

function Run-Installer([string] $installer, [string] $arguments) {
  Stop-Scribe
  $process = Start-Process $installer -ArgumentList $arguments -Wait -PassThru
  return $process.ExitCode
}

function Log-Length([string] $log) {
  if (Test-Path $log) { return (Get-Item $log).Length } else { return 0 }
}

# The log as text from byte $offset on, read while Scribe writes it.
function Read-Log([string] $log, [long] $offset) {
  if (-not (Test-Path $log)) { return "" }
  $stream = [System.IO.File]::Open($log, "Open", "Read", "ReadWrite, Delete")
  try {
    if ($offset -gt $stream.Length) { $offset = 0 }
    $stream.Seek($offset, "Begin") | Out-Null
    return (New-Object System.IO.StreamReader($stream)).ReadToEnd()
  } finally { $stream.Dispose() }
}

function Wait-Outcome([string] $log, [long] $offset, [int] $seconds = 180) {
  $deadline = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $deadline) {
    foreach ($line in (Read-Log $log $offset) -split "`r?`n") {
      if ($line -match $outcomePattern) { return $Matches.outcome }
    }
    Start-Sleep -Milliseconds 500
  }
  return $null
}

function Start-App([string] $exe, [string] $scenario, [hashtable] $extra = @{}, [string[]] $arguments = @()) {
  $env:SCRIBE_TEST_UPDATE_BASE = "$base/$scenario"
  $env:SCRIBE_TEST_UPDATE_KEY = $key
  foreach ($name in "SCRIBE_TEST_UPDATE_STALL_SECS", "SCRIBE_TEST_UPDATE_MAX_BYTES") {
    Remove-Item "Env:$name" -ErrorAction SilentlyContinue
  }
  foreach ($name in $extra.Keys) { Set-Item "Env:$name" $extra[$name] }
  if ($arguments.Count -gt 0) { return Start-Process $exe -ArgumentList $arguments -PassThru }
  return Start-Process $exe -PassThru
}

function Update-Folders { @(Get-ChildItem $env:TEMP -Directory -Filter "n8-update-*" -ErrorAction SilentlyContinue) }

# One native run: start the app, wait for its outcome line, and check that it
# kept running at its version with no installer started and no file left.
function Native-Scenario([string] $name, [hashtable] $app, [string] $scenario, [string] $expect, [hashtable] $extra = @{}, [switch] $KeepMemo) {
  Write-Host "Scenario: $name"
  Stop-Scribe
  # Each scenario starts from no remembered version, unless it tests that.
  if (-not $KeepMemo) { Remove-Item $app.Memo -ErrorAction SilentlyContinue }
  $versionBefore = (Get-Item $app.Exe).VersionInfo.ProductVersion
  $offset = Log-Length $app.Log
  $process = Start-App $app.Exe $scenario $extra
  $outcome = Wait-Outcome $app.Log $offset
  $summary.Add("| $name | ``$outcome`` |")
  Check "$name`: the log says '$expect'" ($null -ne $outcome -and $outcome -match $expect) "(was '$outcome')"
  Start-Sleep -Seconds 5
  $process.Refresh()
  Check "$name`: Scribe kept running" (-not $process.HasExited)
  Check "$name`: Scribe is still $versionBefore" ((Get-Item $app.Exe).VersionInfo.ProductVersion -eq $versionBefore) "(is $((Get-Item $app.Exe).VersionInfo.ProductVersion))"
  $installers = @(Get-Process | Where-Object { $_.Path -and ($_.Path -like "*n8-update-*" -or $_.Path -like "*-setup.exe") })
  Check "$name`: no installer was started" ($installers.Count -eq 0) "($($installers.Path -join ', '))"
  $left = Update-Folders
  Check "$name`: the download was deleted" ($left.Count -eq 0) "($($left.Name -join ', '))"
  Stop-Scribe
}

# ---- The feeds and files -------------------------------------------------
New-Item -ItemType Directory -Force -Path (Join-Path $Work "files") | Out-Null
Copy-Item $Setup99 (Join-Path $Work "files\setup.exe")
$tampered = [System.IO.File]::ReadAllBytes($Setup99)
$tampered[[int]($tampered.Length / 2)] = $tampered[[int]($tampered.Length / 2)] -bxor 0x01
[System.IO.File]::WriteAllBytes((Join-Path $Work "files\tampered.exe"), $tampered)
Copy-Item $OtherSigned (Join-Path $Work "files\other.exe")
Copy-Item $UnboundSigned (Join-Path $Work "files\unbound.exe")
Copy-Item $DevNamed (Join-Path $Work "files\devname.exe")

$stablePath = "latest/download/latest.json"
$devPath = "download/dev/latest-dev.json"
Write-Json "ok/$stablePath" (Feed "0.99.0" "files/setup.exe" $sig)
Write-Json "tampered/$stablePath" (Feed "0.99.0" "files/tampered.exe" $sig)
Write-Json "otherkey/$stablePath" (Feed "0.99.0" "files/other.exe" $sigOther)
Write-Json "unbound/$stablePath" (Feed "0.99.0" "files/unbound.exe" $sigUnbound)
Write-Json "devfile/$stablePath" (Feed "0.99.0" "files/devname.exe" $sigDevNamed)
Write-Json "mismatch/$stablePath" (Feed "0.99.1" "files/setup.exe" $sig)
Write-Json "older/$stablePath" (Feed "0.97.0" "files/setup.exe" $sig)
Write-Json "missing/$stablePath" (Feed "0.99.0" "files/nope.exe" $sig)
Write-Json "stall/$stablePath" (Feed "0.99.0" "hang/files/setup.exe" $sig)
# Scribe Dev: the stable feed names a newer, broken update; the Dev feed the
# good one. A Dev build that read the stable feed would refuse 0.99.5.
Write-Json "devscen/$stablePath" (Feed "0.99.5" "files/tampered.exe" $sig)
Write-Json "devscen/$devPath" (Feed "0.99.0" "files/devname.exe" $sigDevNamed)
Set-PluginFeed (Feed "0.0.1" "files/setup.exe" $sig)

$server = Start-Process python -ArgumentList @("$PSScriptRoot\server.py", $Work, $Port) -PassThru -NoNewWindow `
  -RedirectStandardError (Join-Path $env:RUNNER_TEMP "updater-server.log")
Start-Sleep -Seconds 2
try {
  $probe = Invoke-WebRequest "$base/ok/$stablePath" -UseBasicParsing
  Check "the feed server answers" ($probe.StatusCode -eq 200)
} catch { Check "the feed server answers" $false $_.Exception.Message }

try {
  # ---- Scribe 0.98.0 ------------------------------------------------------
  Write-Host "Installing Scribe 0.98.0"
  Check "the 0.98.0 setup exits with 0" ((Run-Installer $Setup98 "/S") -eq 0)
  Check "Scribe 0.98.0 is installed" ((Get-Item $stable.Exe).VersionInfo.ProductVersion -like "0.98.0*")

  Native-Scenario "shadow run" $stable "ok" '^0\.99\.0 verified$'
  Remove-Item (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue
  Native-Scenario "once per version" $stable "ok" '^0\.99\.0 already verified$' -KeepMemo
  $again = @(Get-Content (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue | Where-Object { $_ -like "/files/*" })
  Check "once per version: nothing was downloaded again" ($again.Count -eq 0) "($($again -join ', '))"
  Native-Scenario "signed without a version" $stable "unbound" '^0\.99\.0 refused: the update was signed without a version'
  Native-Scenario "a Scribe Dev setup offered to Scribe" $stable "devfile" '^0\.99\.0 refused: the update was signed as "Scribe Dev_0\.99\.0_x64-setup\.exe"'
  Native-Scenario "one changed byte" $stable "tampered" '^0\.99\.0 refused: the signature does not match'
  Native-Scenario "another key's signature" $stable "otherkey" '^0\.99\.0 refused: the signature'
  Native-Scenario "signed for another version" $stable "mismatch" '^0\.99\.1 refused: the update was signed for 0\.99\.0'
  Native-Scenario "an older feed" $stable "older" '^up to date \(0\.98\.0; the feed names 0\.97\.0\)'
  Native-Scenario "a missing file" $stable "missing" '^0\.99\.0 refused: download failed'
  Native-Scenario "a stalled download" $stable "stall" '^0\.99\.0 refused: the download stalled' @{ SCRIBE_TEST_UPDATE_STALL_SECS = "5" }
  Native-Scenario "larger than the cap" $stable "ok" '^0\.99\.0 refused: the download is larger than 1048576 bytes' @{ SCRIBE_TEST_UPDATE_MAX_BYTES = "1048576" }

  # ---- Scribe Dev 0.98.0 --------------------------------------------------
  Write-Host "Installing Scribe Dev 0.98.0"
  Check "the Dev 0.98.0 setup exits with 0" ((Run-Installer $DevSetup98 "/S") -eq 0)
  Check "Scribe Dev 0.98.0 is installed" ((Get-Item $dev.Exe).VersionInfo.ProductVersion -like "0.98.0*")
  Remove-Item (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue
  Native-Scenario "Scribe Dev reads the Dev feed" $dev "devscen" '^0\.99\.0 verified$'
  $requests = @(Get-Content (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue | Where-Object { $_ -like "/devscen/*" })
  Check "Scribe Dev asked for the Dev feed" ($requests -contains "/devscen/$devPath") "($($requests -join ', '))"
  Check "Scribe Dev never asked for the stable feed" (-not ($requests -contains "/devscen/$stablePath")) "($($requests -join ', '))"

  # ---- The plugin, as today -----------------------------------------------
  Write-Host "Scenario: 0.98.0 installs 0.99.0 through the updater plugin"
  Stop-Scribe
  # The shadow run downloads beside the plugin, as on a real first update.
  Remove-Item $stable.Memo -ErrorAction SilentlyContinue
  $marker = Join-Path $stable.Data "updater-test-marker.txt"
  New-Item -ItemType Directory -Force -Path $stable.Data | Out-Null
  Set-Content $marker "kept across the update" -Encoding utf8
  $runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
  New-Item -Path $runKey -Force | Out-Null
  Set-ItemProperty -LiteralPath $runKey -Name "Scribe" -Value "$($stable.Exe) --minimized"
  $runBefore = (Get-ItemProperty -LiteralPath $runKey).Scribe
  Set-PluginFeed (Feed "0.99.0" "files/setup.exe" $sig)
  $offset = Log-Length $stable.Log
  $null = Start-App $stable.Exe "ok" @{} @("--minimized")
  $deadline = (Get-Date).AddSeconds(300)
  $relaunched = $null
  while ((Get-Date) -lt $deadline -and -not $relaunched) {
    Start-Sleep -Seconds 2
    if ((Get-Item $stable.Exe -ErrorAction SilentlyContinue).VersionInfo.ProductVersion -like "0.99.0*") {
      $relaunched = Get-CimInstance Win32_Process -Filter "Name = 'Scribe.exe'" | Where-Object { $_.ExecutablePath -ieq $stable.Exe } | Select-Object -First 1
    }
  }
  Check "the plugin installed 0.99.0 and Scribe started again" ($null -ne $relaunched)
  if ($relaunched) {
    Check "the relaunch kept the sign-in argument" ($relaunched.CommandLine -like "*--minimized*") "(command line: $($relaunched.CommandLine))"
  }
  Check "Scribe is in the same folder" (Test-Path $stable.Exe)
  $entries = @(Get-ChildItem "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall" | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object { $_.DisplayName -eq "Scribe" })
  Check "one Installed apps entry for Scribe" ($entries.Count -eq 1) "(found $($entries.Count))"
  if ($entries.Count -ge 1) {
    Check "the entry is at 0.99.0" ($entries[0].DisplayVersion -like "0.99.0*") "(was $($entries[0].DisplayVersion))"
    Check "the entry's publisher is n8builds.dev" ($entries[0].Publisher -eq "n8builds.dev") "(was $($entries[0].Publisher))"
  }
  Check "the user's data is untouched" ((Test-Path $marker) -and ((Get-Content $marker -Raw).Trim() -eq "kept across the update"))
  Check "the sign-in entry is unchanged" ((Get-ItemProperty -LiteralPath $runKey).Scribe -eq $runBefore) "(was '$((Get-ItemProperty -LiteralPath $runKey).Scribe)')"
  $shadow = $null
  foreach ($line in (Read-Log $stable.Log $offset) -split "`r?`n") {
    if ($line -match $outcomePattern) { $shadow = $Matches.outcome; break }
  }
  $summary.Add("| the plugin installs (the shadow run beside it) | ``$(if ($shadow) { $shadow } else { 'no outcome before the plugin installed' })`` |")
  Set-PluginFeed (Feed "0.0.1" "files/setup.exe" $sig)

  # ---- Folders a run left behind ------------------------------------------
  # When the plugin's install exits Scribe mid-download, the shadow run's
  # folder stays in %TEMP%. The next start removes download folders older
  # than a day; make every leftover (and a stand-in, so the check never runs
  # empty) look two days old, start 0.99.0 and check they are gone.
  Write-Host "Scenario: the next start removes old download folders"
  Stop-Scribe
  $left = Update-Folders
  $summary.Add("| download folders left after the plugin's install | $($left.Count) |")
  $standIn = Join-Path $env:TEMP "n8-update-standin"
  New-Item -ItemType Directory -Force -Path $standIn | Out-Null
  Set-Content (Join-Path $standIn "Scribe-0.99.0-setup.exe") "partial" -Encoding ascii
  $fresh = Join-Path $env:TEMP "n8-update-fresh"
  New-Item -ItemType Directory -Force -Path $fresh | Out-Null
  # By name: %TEMP% can be an 8.3 short path on the runner, so full paths
  # of the same folder need not compare equal.
  foreach ($folder in (Update-Folders | Where-Object { $_.Name -ne "n8-update-fresh" })) {
    (Get-Item $folder.FullName).LastWriteTime = (Get-Date).AddDays(-2)
  }
  $offset = Log-Length $stable.Log
  $process = Start-App $stable.Exe "older"
  $outcome = Wait-Outcome $stable.Log $offset
  Check "the next start ran" ($null -ne $outcome) "(no outcome line)"
  $remaining = @(Update-Folders | Where-Object { $_.Name -ne "n8-update-fresh" })
  Check "old download folders were removed" ($remaining.Count -eq 0) "($($remaining.Name -join ', '))"
  Check "a fresh download folder was kept" (Test-Path $fresh)
  Check "the removal was logged" ((Read-Log $stable.Log $offset) -match 'removed \d+ old download folder')
  Remove-Item $fresh -Recurse -Force -ErrorAction SilentlyContinue
  Stop-Scribe

  # ---- A downgrade by hand, recorded --------------------------------------
  Write-Host "Recording: the published v0.16.3 setup run with /S /UPDATE over 0.99.0"
  $code = Run-Installer $OldSetup "/S /UPDATE"
  $after = (Get-Item $stable.Exe -ErrorAction SilentlyContinue).VersionInfo.ProductVersion
  $verdict = if ($after -like "0.99.0*") { "refused (still $after)" } else { "installed (now $after)" }
  Write-Host "  v0.16.3 /S /UPDATE over 0.99.0: exit code $code, $verdict"
  $summary.Add("| v0.16.3 setup run by hand with ``/S /UPDATE`` over 0.99.0 | exit code $code, $verdict |")
} finally {
  Stop-Scribe
  if ($server -and -not $server.HasExited) { Stop-Process -Id $server.Id -Force }
  if ($env:GITHUB_STEP_SUMMARY) {
    @("## Native updater scenarios", "", "| Scenario | Outcome |", "|---|---|") + $summary | Add-Content $env:GITHUB_STEP_SUMMARY
  }
}

if ($failures.Count -gt 0) {
  throw "$($failures.Count) check(s) failed: $($failures -join '; ')"
}
Write-Host "All native updater checks passed."
