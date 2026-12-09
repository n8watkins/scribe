# The update test job's scenarios (.github/workflows/updater.yml,
# docs/NATIVE-PHASE2.md steps 6 and 7). Runs on a throwaway Windows runner:
# it installs and uninstalls Scribe and Scribe Dev (NSIS and MSI), changes
# their settings and the sign-in entry, and serves updates from 127.0.0.1, so
# it must never run on a real PC.
#
#   MSI              an MSI-installed 0.98.0 announces 0.99.0 and links to
#                    the release: no installer starts;
#   the refusals     each goes through the install path and leaves 0.98.0
#                    running and unchanged (a changed byte, another key, no
#                    signed version, another version, Scribe Dev's setup, a
#                    missing file, a stall, a body over the cap); an older
#                    feed is up to date;
#   the fallback     the native download is made to fail, and the plugin
#                    installs 0.99.0;
#   the start guard  0.98.0 crashes during setup twice; the third start
#                    installs 0.99.0 with automatic installs off;
#   new to newer     0.98.0 installs 0.99.0 natively at launch and comes back
#                    with its sign-in argument, everything else untouched;
#   while busy       the same with the Parakeet model loaded, which Scribe
#                    stops before the setup replaces its files;
#   plugin to native main's build (the plugin) updates to 0.98.0, which then
#                    updates natively to 0.99.0: every real install's path;
#   old folders      a start removes download folders older than a day;
#   the beta channel a copy that never opted in never reads the beta feed;
#                    one with "Get beta versions" on installs 0.99.0-rc.1
#                    from it, then the final 0.99.0 from the stable feed;
#                    one that turns it off keeps its beta and goes back to
#                    the stable feed alone, never to an older version; a
#                    beta that cannot start gets the next beta from safe
#                    mode, switch off or not;
#   Scribe Dev       reads only the Dev feed.
#
# A dictation in progress is the end-to-end job's scenario (it has the
# test audio input): app/e2e/windows/run.py, update_waits_for_the_dictation.
param(
  [Parameter(Mandatory)] [string] $Work,        # an empty folder for the feeds
  [Parameter(Mandatory)] [string] $Setup98,     # Scribe 0.98.0, test-updates, signed for 0.98.0
  [Parameter(Mandatory)] [string] $Msi98,       # the same build's MSI
  [Parameter(Mandatory)] [string] $Setup99,     # Scribe 0.99.0, the update
  [Parameter(Mandatory)] [string] $SetupRc,     # Scribe 0.99.0-rc.1, a beta version, signed for it
  [Parameter(Mandatory)] [string] $SetupRc2,    # Scribe 0.99.0-rc.2, the next beta, signed for it
  [Parameter(Mandatory)] [string] $DevSetup98,  # Scribe Dev 0.98.0, test-updates
  [Parameter(Mandatory)] [string] $MainSetup97, # main's build (the plugin installs), 0.97.0
  [Parameter(Mandatory)] [string] $PubKey,      # the job key's public half (.pub file)
  # Each setup below has its signature next to it (<setup>.sig). $Setup99 is
  # signed as release.yml signs: the job key, --app-version 0.99.0.
  [Parameter(Mandatory)] [string] $OtherSigned,   # the same bytes, another key
  [Parameter(Mandatory)] [string] $UnboundSigned, # the job key, no --app-version
  [Parameter(Mandatory)] [string] $DevNamed,      # signed as "Scribe Dev_0.99.0_x64-setup.exe"
  [Parameter(Mandatory)] [string] $ModelDir,      # the Parakeet model, for SCRIBE_MODEL_DIR
  [int] $Port = 47970
)

$ErrorActionPreference = "Stop"
if (-not $env:GITHUB_ACTIONS) { throw "CI only: this script installs and uninstalls Scribe and changes its settings and sign-in entry" }

$failures = New-Object System.Collections.Generic.List[string]
$summary = New-Object System.Collections.Generic.List[string]
$base = "http://127.0.0.1:$Port"
$key = (Get-Content $PubKey -Raw).Trim()
function Signature([string] $setup) { (Get-Content "$setup.sig" -Raw).Trim() }
$sig = Signature $Setup99
$sig98 = Signature $Setup98
$sigOther = Signature $OtherSigned
$sigUnbound = Signature $UnboundSigned
$sigDevNamed = Signature $DevNamed
$sigRc = Signature $SetupRc
$sigRc2 = Signature $SetupRc2

$stable = @{
  Name = "Scribe"
  Exe = Join-Path $env:LOCALAPPDATA "Scribe\Scribe.exe"
  Folder = Join-Path $env:LOCALAPPDATA "Scribe"
  Log = Join-Path $env:LOCALAPPDATA "com.natkins.scribe\logs\Scribe.log"
  Cache = Join-Path $env:LOCALAPPDATA "com.natkins.scribe"
  Data = Join-Path $env:APPDATA "com.natkins.scribe"
}
$dev = @{
  Name = "Scribe Dev"
  Exe = Join-Path $env:LOCALAPPDATA "Scribe Dev\Scribe Dev.exe"
  Folder = Join-Path $env:LOCALAPPDATA "Scribe Dev"
  Log = Join-Path $env:LOCALAPPDATA "com.natkins.scribe.dev\logs\Scribe Dev.log"
  Cache = Join-Path $env:LOCALAPPDATA "com.natkins.scribe.dev"
  Data = Join-Path $env:APPDATA "com.natkins.scribe.dev"
}
$msiExe = Join-Path $env:ProgramFiles "Scribe\Scribe.exe"
$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$msiexec = Join-Path $env:SYSTEMROOT "System32\msiexec.exe"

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
    pub_date = "2026-12-01T00:00:00Z"
    platforms = @{ "windows-x86_64" = @{ url = "$base/$file"; signature = $signature } }
  }
}

# What the updater plugin finds: nothing newer, except where a scenario says.
function Set-PluginFeed($feed) { Write-Json "plugin/latest.json" $feed }

function Scribe-Processes {
  @(Get-CimInstance Win32_Process -Filter "Name = 'Scribe.exe' OR Name = 'Scribe Dev.exe'")
}

function Stop-Scribe {
  foreach ($name in "Scribe", "Scribe Dev") {
    Get-Process -Name $name -ErrorAction SilentlyContinue | Stop-Process -Force
  }
  Start-Sleep -Seconds 2
}

function Version-Of([string] $exe) {
  if (Test-Path $exe) { return (Get-Item $exe).VersionInfo.ProductVersion }
  return "(missing)"
}

function Install-Nsis([string] $setup, [string] $what) {
  Stop-Scribe
  $process = Start-Process $setup -ArgumentList "/S" -Wait -PassThru
  Check "the $what setup exits with 0" ($process.ExitCode -eq 0) "(was $($process.ExitCode))"
}

# `_?=` makes the NSIS uninstaller run in place and wait.
function Uninstall-Nsis([hashtable] $app) {
  Stop-Scribe
  $uninstaller = Join-Path $app.Folder "uninstall.exe"
  if (Test-Path $uninstaller) {
    $process = Start-Process $uninstaller -ArgumentList "/S _?=$($app.Folder)" -Wait -PassThru
    Check "$($app.Name) uninstalls" ($process.ExitCode -eq 0) "(was $($process.ExitCode))"
  }
  Remove-Item $app.Folder -Recurse -Force -ErrorAction SilentlyContinue
}

function Reinstall-98 {
  Uninstall-Nsis $stable
  Remove-Item (Join-Path $stable.Cache "start-count") -ErrorAction SilentlyContinue
  Install-Nsis $Setup98 "0.98.0"
  Check "Scribe 0.98.0 is installed" ((Version-Of $stable.Exe) -like "0.98.0*") "(is $(Version-Of $stable.Exe))"
}

function Set-Settings([hashtable] $app, [hashtable] $patch) {
  Stop-Scribe
  $database = Join-Path $app.Data "scribe.sqlite3"
  if (-not (Test-Path $database)) {
    # A first start (with nothing to install) writes the settings.
    $offset = Log-Length $app.Log
    $null = Start-App $app.Exe "$base/older"
    $null = Wait-Line $app.Log $offset 'Scribe setup complete' 120
    Stop-Scribe
  }
  python "$PSScriptRoot\settings.py" $database ($patch | ConvertTo-Json -Compress)
  if ($LASTEXITCODE -ne 0) { throw "Changing the settings failed" }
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

# The first log line from $offset on that matches $pattern, or $null.
function Wait-Line([string] $log, [long] $offset, [string] $pattern, [int] $seconds = 180) {
  $deadline = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $deadline) {
    foreach ($line in (Read-Log $log $offset) -split "`r?`n") {
      if ($line -match $pattern) { return $line }
    }
    Start-Sleep -Milliseconds 500
  }
  return $null
}

$testVariables = @("SCRIBE_TEST_UPDATE_BASE", "SCRIBE_TEST_UPDATE_KEY", "SCRIBE_TEST_UPDATE_STALL_SECS", "SCRIBE_TEST_UPDATE_MAX_BYTES", "SCRIBE_TEST_UPDATE_FAIL_NATIVE", "SCRIBE_TEST_UPDATE_FAIL_STARTS", "SCRIBE_MODEL_DIR")

# Set in this process and at User scope: the setup's /R relaunch does not
# inherit Scribe's environment, but it does get the user's, so the copy an
# update starts reads the same test feed as a real copy reads its built-in
# one, with no hand restart.
function Set-TestVariable([string] $name, $value) {
  [Environment]::SetEnvironmentVariable($name, $value, "Process")
  [Environment]::SetEnvironmentVariable($name, $value, "User")
}

function Clear-TestVariables {
  foreach ($name in $testVariables) { Set-TestVariable $name $null }
}

# Starts Scribe with the test feed. Each start counts from no failed starts
# unless -KeepStartCount (the start guard scenario counts across starts).
function Start-App([string] $exe, [string] $feedBase, [hashtable] $extra = @{}, [string[]] $arguments = @(), [switch] $KeepStartCount) {
  if (-not $KeepStartCount) {
    foreach ($app in $stable, $dev) { Remove-Item (Join-Path $app.Cache "start-count") -ErrorAction SilentlyContinue }
  }
  Clear-TestVariables
  Set-TestVariable "SCRIBE_TEST_UPDATE_BASE" $feedBase
  Set-TestVariable "SCRIBE_TEST_UPDATE_KEY" $key
  foreach ($name in $extra.Keys) { Set-TestVariable $name $extra[$name] }
  if ($arguments.Count -gt 0) { return Start-Process $exe -ArgumentList $arguments -PassThru }
  return Start-Process $exe -PassThru
}

function Update-Folders { @(Get-ChildItem $env:TEMP -Directory -Filter "n8-update-*" -ErrorAction SilentlyContinue) }

function Installers { @(Get-Process | Where-Object { $_.Path -and ($_.Path -like "*n8-update-*" -or $_.Path -like "*-setup.exe") }) }

# Waits until $exe is at $version and a copy of it runs again; returns that
# process (with its command line), or $null.
function Wait-Relaunched([string] $exe, [string] $version, [int] $seconds = 300) {
  $deadline = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $deadline) {
    Start-Sleep -Seconds 2
    if ((Version-Of $exe) -like "$version*") {
      $running = Scribe-Processes | Where-Object { $_.ExecutablePath -ieq $exe } | Select-Object -First 1
      if ($running) { return $running }
    }
  }
  return $null
}

# Waits up to $seconds for the Parakeet engine started by process $parentId
# and for Windows to report its path: a process that has only just started
# can show an empty ExecutablePath for a moment, so seeing the process is
# not enough. Returns the process (its path filled in), or the last one seen
# with no path, or $null.
function Wait-Engine([int] $parentId, [int] $seconds) {
  $deadline = (Get-Date).AddSeconds($seconds)
  $engine = $null
  while ((Get-Date) -lt $deadline) {
    $engine = Get-CimInstance Win32_Process -Filter "Name = 'scribe-parakeet.exe' AND ParentProcessId = $parentId" | Select-Object -First 1
    if ($engine -and $engine.ExecutablePath) { return $engine }
    Start-Sleep -Milliseconds 500
  }
  return $engine
}

# What Wait-Engine saw, for a failed check's message.
function Describe-Engine($engine, [int] $parentId, [int] $seconds) {
  if ($null -eq $engine) { return "no scribe-parakeet.exe under process $parentId within $seconds s" }
  if (-not $engine.ExecutablePath) { return "scribe-parakeet.exe (process $($engine.ProcessId)) under process $parentId, its path still empty after $seconds s" }
  return "found: $($engine.ExecutablePath)"
}

# Checks a copy that must not have installed anything: still running, still
# at its version, no installer, no download left.
function Check-Unchanged([string] $name, $process, [string] $exe, [string] $versionBefore) {
  Start-Sleep -Seconds 3
  $process.Refresh()
  Check "$name`: Scribe kept running" (-not $process.HasExited)
  Check "$name`: Scribe is still $versionBefore" ((Version-Of $exe) -eq $versionBefore) "(is $(Version-Of $exe))"
  $installers = Installers
  Check "$name`: no installer was started" ($installers.Count -eq 0) "($($installers.Path -join ', '))"
  # A download folder is removed as the attempt ends; a virus scanner can
  # hold a fresh program for a few seconds.
  $deadline = (Get-Date).AddSeconds(15)
  while ((Update-Folders).Count -gt 0 -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 500 }
  $left = Update-Folders
  Check "$name`: the download was deleted" ($left.Count -eq 0) "($($left.Name -join ', '))"
}

# One refusal through the install path: the native updater refuses the
# update with $expect and never hands it to the plugin, even with the
# plugin pointed at the same refused update; 0.98.0 keeps running
# unchanged and no installer starts.
function Refusal([string] $name, [string] $scenario, [string] $expect) {
  Write-Host "Scenario: $name"
  Stop-Scribe
  Set-PluginFeed (Get-Content (Join-Path $Work "$scenario/$stablePath") -Raw | ConvertFrom-Json)
  $versionBefore = Version-Of $stable.Exe
  $offset = Log-Length $stable.Log
  $process = Start-App $stable.Exe "$base/$scenario"
  $native = Wait-Line $stable.Log $offset 'Update install \(native\): \S+ refused: (.*); not installing it'
  $summary.Add("| $name | ``$native`` |")
  Check "$name`: the native path refused it ($expect)" ($null -ne $native -and $native -match $expect) "(was '$native')"
  Start-Sleep -Seconds 5
  $log = Read-Log $stable.Log $offset
  Check "$name`: the plugin was never asked" (-not ($log -match 'using the plugin|Update install \(plugin\)'))
  Check-Unchanged $name $process $stable.Exe $versionBefore
  Set-PluginFeed (Feed "0.0.1" "files/setup.exe" $sig)
  Stop-Scribe
}

# A download that fails (not a refusal): the stable build asks the plugin,
# which finds nothing newer, and 0.98.0 keeps running unchanged.
function Transport-Failure([string] $name, [string] $scenario, [string] $expect, [hashtable] $extra = @{}) {
  Write-Host "Scenario: $name"
  Stop-Scribe
  $versionBefore = Version-Of $stable.Exe
  $offset = Log-Length $stable.Log
  $process = Start-App $stable.Exe "$base/$scenario" $extra
  $native = Wait-Line $stable.Log $offset 'Update install \(native\) failed: (.*); using the plugin'
  $plugin = Wait-Line $stable.Log $offset 'Update install \(plugin\): the plugin found no newer version' 60
  $summary.Add("| $name | ``$native`` |")
  Check "$name`: the native download failed ($expect)" ($null -ne $native -and $native -match $expect) "(was '$native')"
  Check "$name`: the plugin was asked and found nothing" ($null -ne $plugin)
  Check-Unchanged $name $process $stable.Exe $versionBefore
  Stop-Scribe
}

# Checks a native install of 0.99.0 over 0.98.0 at $stable.
function Check-Installed([string] $name, $relaunched, [long] $offset, [string] $path, [string] $marker) {
  Check "$name`: 0.99.0 installed and Scribe started again" ($null -ne $relaunched)
  Check "$name`: Scribe is in the same folder" (Test-Path $stable.Exe)
  $entries = @(Get-ChildItem "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall" | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object { $_.DisplayName -eq "Scribe" })
  Check "$name`: one Installed apps entry for Scribe" ($entries.Count -eq 1) "(found $($entries.Count))"
  if ($entries.Count -ge 1) {
    Check "$name`: the entry is at 0.99.0" ($entries[0].DisplayVersion -like "0.99.0*") "(was $($entries[0].DisplayVersion))"
    Check "$name`: the entry's publisher is n8builds.dev" ($entries[0].Publisher -eq "n8builds.dev") "(was $($entries[0].Publisher))"
  }
  if ($marker) {
    Check "$name`: the user's data is untouched" ((Test-Path $marker) -and ((Get-Content $marker -Raw).Trim() -eq "kept across the update"))
  }
  $installed = Wait-Line $stable.Log $offset "Update installed \($path\): 0\.98\.0 to 0\.99\.0" 120
  Check "$name`: the new version logs that the $path path installed it" ($null -ne $installed)
  $summary.Add("| $name | ``$installed`` |")
}

# ---- The feeds and files -------------------------------------------------
New-Item -ItemType Directory -Force -Path (Join-Path $Work "files") | Out-Null
Copy-Item $Setup99 (Join-Path $Work "files\setup.exe")
Copy-Item $Setup98 (Join-Path $Work "files\setup98.exe")
$tampered = [System.IO.File]::ReadAllBytes($Setup99)
$tampered[[int]($tampered.Length / 2)] = $tampered[[int]($tampered.Length / 2)] -bxor 0x01
[System.IO.File]::WriteAllBytes((Join-Path $Work "files\tampered.exe"), $tampered)
Copy-Item $OtherSigned (Join-Path $Work "files\other.exe")
Copy-Item $UnboundSigned (Join-Path $Work "files\unbound.exe")
Copy-Item $DevNamed (Join-Path $Work "files\devname.exe")
Copy-Item $SetupRc (Join-Path $Work "files\rc.exe")
Copy-Item $SetupRc2 (Join-Path $Work "files\rc2.exe")

$stablePath = "latest/download/latest.json"
$devPath = "download/dev/latest-dev.json"
$betaPath = "download/beta/latest-beta.json"
# The beta channel: the stable feed names an older release, the beta feed
# the candidate. The scenario rewrites the stable feed as the final release
# comes out.
Write-Json "beta/$stablePath" (Feed "0.97.0" "files/setup.exe" $sig)
Write-Json "beta/$betaPath" (Feed "0.99.0-rc.1" "files/rc.exe" $sigRc)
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
# good one. A Dev build that read the stable feed would announce 0.99.5.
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
  # ---- MSI ------------------------------------------------------------------
  Write-Host "Scenario: an MSI install links to the release"
  $code = (Start-Process $msiexec -ArgumentList "/i `"$Msi98`" /quiet /norestart /l*v `"$env:RUNNER_TEMP\msi-install.log`"" -Wait -PassThru).ExitCode
  Check "MSI: msiexec installs 0.98.0" ($code -eq 0) "(exit code $code)"
  Check "MSI: Scribe 0.98.0 is under Program Files" ((Version-Of $msiExe) -like "0.98.0*") "(is $(Version-Of $msiExe))"
  $offset = Log-Length $stable.Log
  $process = Start-App $msiExe "$base/ok"
  # Both signs hold for this install; the upgrade code is the one checked
  # first and named.
  $msi = Wait-Line $stable.Log $offset 'installed from the MSI package \(its upgrade code is registered\)'
  $announced = Wait-Line $stable.Log $offset 'Update check \(native\): 0\.99\.0 available \(this copy does not install updates itself\)'
  $summary.Add("| MSI | ``$announced`` |")
  Check "MSI: Scribe knows it came from the MSI" ($null -ne $msi)
  Check "MSI: 0.99.0 is announced, not installed" ($null -ne $announced)
  Check-Unchanged "MSI" $process $msiExe (Version-Of $msiExe)
  Stop-Scribe
  $code = (Start-Process $msiexec -ArgumentList "/x `"$Msi98`" /quiet /norestart" -Wait -PassThru).ExitCode
  Check "MSI: msiexec uninstalls it" ($code -eq 0) "(exit code $code)"
  # The running MSI copy remembered its folder where the NSIS setup looks
  # for an earlier install (HKCU\Software\<publisher>\Scribe), which would
  # send the NSIS setup to Program Files; a fresh machine has no such key.
  Remove-Item -LiteralPath "HKCU:\Software\n8builds.dev\Scribe" -Recurse -Force -ErrorAction SilentlyContinue

  # ---- Scribe 0.98.0 --------------------------------------------------------
  Write-Host "Installing Scribe 0.98.0"
  Install-Nsis $Setup98 "0.98.0"
  Check "Scribe 0.98.0 is installed" ((Version-Of $stable.Exe) -like "0.98.0*") "(is $(Version-Of $stable.Exe))"

  # The refusals, through the install path (automatic installs are on by
  # default), each followed by the plugin, which finds nothing newer.
  Refusal "signed without a version" "unbound" '^.*the update was signed without a version'
  Refusal "a Scribe Dev setup offered to Scribe" "devfile" 'the update was signed as "Scribe Dev_0\.99\.0_x64-setup\.exe"'
  Refusal "one changed byte" "tampered" 'the signature does not match'
  Refusal "another key's signature" "otherkey" 'the signature'
  Refusal "signed for another version" "mismatch" 'the update was signed for 0\.99\.0, but the feed announces 0\.99\.1'
  Transport-Failure "a missing file" "missing" 'download failed'
  Transport-Failure "a stalled download" "stall" 'the download stalled' @{ SCRIBE_TEST_UPDATE_STALL_SECS = "5" }
  Transport-Failure "larger than the cap" "ok" 'the download is larger than 1048576 bytes' @{ SCRIBE_TEST_UPDATE_MAX_BYTES = "1048576" }

  # The plugin's download passes the plugin's own checks (the job key, the
  # signed version) but is Scribe Dev's setup: the engine refuses it before
  # the plugin may install it.
  Write-Host "Scenario: the plugin gets a Scribe Dev setup"
  Stop-Scribe
  Set-PluginFeed (Get-Content (Join-Path $Work "devfile/$stablePath") -Raw | ConvertFrom-Json)
  $versionBefore = Version-Of $stable.Exe
  $offset = Log-Length $stable.Log
  $process = Start-App $stable.Exe "$base/devfile" @{ SCRIBE_TEST_UPDATE_FAIL_NATIVE = "1" }
  $fellBack = Wait-Line $stable.Log $offset 'Update install \(native\) failed: the test switch made the native download fail; using the plugin'
  $refused = Wait-Line $stable.Log $offset 'Update install \(plugin\): 0\.99\.0 refused: (.*); not installing it' 120
  $summary.Add("| the plugin gets a Scribe Dev setup | ``$refused`` |")
  Check "plugin refusal: the native path fell back" ($null -ne $fellBack)
  Check "plugin refusal: the engine refused the plugin's download" ($null -ne $refused -and $refused -match 'Scribe Dev_0\.99\.0_x64-setup\.exe') "(was '$refused')"
  Check "plugin refusal: the plugin never started its setup" (-not ((Read-Log $stable.Log $offset) -match 'Update install \(plugin\): starting the'))
  Check-Unchanged "plugin refusal" $process $stable.Exe $versionBefore
  Set-PluginFeed (Feed "0.0.1" "files/setup.exe" $sig)
  Stop-Scribe

  Write-Host "Scenario: an older feed"
  Stop-Scribe
  $offset = Log-Length $stable.Log
  $process = Start-App $stable.Exe "$base/older"
  $line = Wait-Line $stable.Log $offset 'Update check \(native\): up to date \(0\.98\.0; the feed names 0\.97\.0\)'
  $summary.Add("| an older feed | ``$line`` |")
  Check "an older feed: up to date" ($null -ne $line)
  Check-Unchanged "an older feed" $process $stable.Exe (Version-Of $stable.Exe)
  Stop-Scribe

  # ---- The fallback ---------------------------------------------------------
  Write-Host "Scenario: the native download fails and the plugin installs"
  $marker = Join-Path $stable.Data "updater-test-marker.txt"
  Set-Content $marker "kept across the update" -Encoding utf8
  Set-PluginFeed (Feed "0.99.0" "files/setup.exe" $sig)
  $offset = Log-Length $stable.Log
  $null = Start-App $stable.Exe "$base/ok" @{ SCRIBE_TEST_UPDATE_FAIL_NATIVE = "1" }
  $fellBack = Wait-Line $stable.Log $offset 'Update install \(native\) failed: the test switch made the native download fail; using the plugin'
  Check "fallback: the native failure is logged" ($null -ne $fellBack)
  Check "fallback: the plugin starts its setup" ($null -ne (Wait-Line $stable.Log $offset 'Update install \(plugin\): starting the 0\.99\.0 setup' 120))
  $relaunched = Wait-Relaunched $stable.Exe "0.99.0"
  Check-Installed "fallback" $relaunched $offset "plugin" $marker
  Set-PluginFeed (Feed "0.0.1" "files/setup.exe" $sig)
  Stop-Scribe

  # ---- The start guard --------------------------------------------------------
  Write-Host "Scenario: two failed starts, then the third installs 0.99.0"
  Reinstall-98
  Set-Settings $stable @{ autoInstallUpdates = $false }
  Remove-Item (Join-Path $stable.Cache "start-count") -ErrorAction SilentlyContinue
  Remove-Item (Join-Path $stable.Cache "safe-mode-tried.txt") -ErrorAction SilentlyContinue
  $offset = Log-Length $stable.Log
  $crash = @{ SCRIBE_TEST_UPDATE_FAIL_STARTS = "2@0.98.0" }
  foreach ($attempt in 1, 2) {
    $process = Start-App $stable.Exe "$base/ok" $crash -KeepStartCount
    $exited = $process.WaitForExit(120000)
    Check "start guard: start $attempt crashes during setup" ($exited -and $process.ExitCode -eq 101) "(exited: $exited, code: $(if ($exited) { $process.ExitCode }))"
  }
  $third = Start-App $stable.Exe "$base/ok" $crash -KeepStartCount
  $safe = Wait-Line $stable.Log $offset 'Safe mode: the last 2 starts of Scribe 0\.98\.0 failed'
  Check "start guard: the third start runs safe mode" ($null -ne $safe)
  Check "start guard: safe mode installs 0.99.0" ($null -ne (Wait-Line $stable.Log $offset 'Safe mode: installing 0\.99\.0' 120))
  Check "start guard: the user is told (a notification)" ($null -ne (Wait-Line $stable.Log $offset 'Showed the "Scribe is updating to fix a problem" notification' 30))
  $exited = $third.WaitForExit(120000)
  Check "start guard: the third start exits for the setup" ($exited -and $third.ExitCode -eq 0) "(exited: $exited)"
  $relaunched = Wait-Relaunched $stable.Exe "0.99.0"
  Check "start guard: 0.99.0 installed and Scribe started again" ($null -ne $relaunched)
  $installed = Wait-Line $stable.Log $offset 'Update installed \(native\): 0\.98\.0 to 0\.99\.0, in safe mode' 120
  Check "start guard: the new version logs the safe mode install" ($null -ne $installed)
  $summary.Add("| start guard | ``$installed`` |")
  Set-Settings $stable @{ autoInstallUpdates = $true }

  # ---- New to newer, natively -------------------------------------------------
  Write-Host "Scenario: 0.98.0 installs 0.99.0 natively at launch"
  Reinstall-98
  Set-Content $marker "kept across the update" -Encoding utf8
  New-Item -Path $runKey -Force | Out-Null
  Set-ItemProperty -LiteralPath $runKey -Name "Scribe" -Value "$($stable.Exe) --minimized"
  $runBefore = (Get-ItemProperty -LiteralPath $runKey).Scribe
  $offset = Log-Length $stable.Log
  $null = Start-App $stable.Exe "$base/ok" @{} @("--minimized")
  $started = Wait-Line $stable.Log $offset 'Update install \(native\): starting the 0\.99\.0 setup'
  Check "new to newer: the native path starts the setup" ($null -ne $started)
  $relaunched = Wait-Relaunched $stable.Exe "0.99.0"
  Check-Installed "new to newer" $relaunched $offset "native" $marker
  if ($relaunched) {
    Check "new to newer: the relaunch kept the sign-in argument" ($relaunched.CommandLine -like "*--minimized*") "(command line: $($relaunched.CommandLine))"
  }
  Check "new to newer: the sign-in entry is unchanged" ((Get-ItemProperty -LiteralPath $runKey).Scribe -eq $runBefore) "(was '$((Get-ItemProperty -LiteralPath $runKey).Scribe)')"
  $statusFile = Join-Path $stable.Cache "status.json"
  $deadline = (Get-Date).AddSeconds(60)
  $statusVersion = $null
  while ((Get-Date) -lt $deadline) {
    try { $statusVersion = (Get-Content $statusFile -Raw | ConvertFrom-Json).appVersion } catch { }
    if ($statusVersion -like "0.99.0*") { break }
    Start-Sleep -Seconds 1
  }
  Check "new to newer: status.json reports 0.99.0" ($statusVersion -like "0.99.0*") "(was '$statusVersion')"
  $engines = @(Get-CimInstance Win32_Process -Filter "Name = 'whisper-server.exe' OR Name = 'scribe-parakeet.exe'" | Where-Object { $_.ParentProcessId -ne $relaunched.ProcessId })
  Check "new to newer: no speech engine is left from 0.98.0" ($engines.Count -eq 0) "($($engines.ProcessId -join ', '))"
  Remove-ItemProperty -LiteralPath $runKey -Name "Scribe" -ErrorAction SilentlyContinue
  Stop-Scribe

  # ---- While busy: a speech model loaded ----------------------------------------
  Write-Host "Scenario: the same with the Parakeet model loaded"
  Reinstall-98
  Set-Settings $stable @{ selectedModelId = "parakeet-tdt-0.6b-v3"; keepParakeetLoaded = $true }
  $flag = Join-Path $Work "busy-go"
  Remove-Item $flag -ErrorAction SilentlyContinue
  $offset = Log-Length $stable.Log
  # The feed waits for the flag, so the update arrives with the model loaded.
  $process = Start-App $stable.Exe "$base/wait/busy-go/ok" @{ SCRIBE_MODEL_DIR = $ModelDir; SCRIBE_TEST_UPDATE_STALL_SECS = "600" }
  $engine = Wait-Engine $process.Id 180
  Check "while busy: Parakeet is loaded by 0.98.0 from its install folder" ($null -ne $engine -and $engine.ExecutablePath -like "$($stable.Folder)\*") "($(Describe-Engine $engine $process.Id 180))"
  # Loaded, not only started: the model is in memory when the update comes.
  Check "while busy: the model finished loading" ($null -ne (Wait-Line $stable.Log $offset 'Loaded parakeet-tdt-0\.6b-v3 in' 180))
  Set-Content $flag "go" -Encoding ascii
  $relaunched = Wait-Relaunched $stable.Exe "0.99.0"
  Check-Installed "while busy" $relaunched $offset "native" $null
  $old = Read-Log $stable.Log $offset
  $stopped = $old.IndexOf("Stopped the speech engine process")
  $setup = $old.IndexOf("Update install (native): starting the 0.99.0 setup")
  Check "while busy: Scribe stopped Parakeet before it started the setup" ($stopped -ge 0 -and $setup -gt $stopped) "(stopped at $stopped, setup at $setup)"
  if ($engine) {
    Check "while busy: 0.98.0's Parakeet is gone" ($null -eq (Get-Process -Id $engine.ProcessId -ErrorAction SilentlyContinue))
  }
  # The copy the setup started loads its own (unlocked, replaced) engine.
  $loaded = $null
  $deadline = (Get-Date).AddSeconds(180)
  while ((Get-Date) -lt $deadline -and -not $loaded) {
    $text = Read-Log $stable.Log $offset
    $at = $text.IndexOf("Update install (native): starting the 0.99.0 setup")
    if ($at -ge 0 -and $text.IndexOf("Loaded parakeet-tdt-0.6b-v3 in", $at) -ge 0) { $loaded = "loaded" }
    else { Start-Sleep -Seconds 1 }
  }
  $engine = $null
  $engineSeen = "no relaunched copy"
  if ($relaunched) {
    $engine = Wait-Engine $relaunched.ProcessId 30
    $engineSeen = Describe-Engine $engine $relaunched.ProcessId 30
  }
  Check "while busy: 0.99.0 loads Parakeet from the updated folder" ($null -ne $loaded -and $engine.ExecutablePath -like "$($stable.Folder)\*") "(loaded: $loaded; engine: $engineSeen)"
  Stop-Scribe
  Set-Settings $stable @{ selectedModelId = "base.en" }

  # ---- The plugin's build to the native build --------------------------------------
  Write-Host "Scenario: main's build (the plugin) updates to 0.98.0, which updates natively to 0.99.0"
  Uninstall-Nsis $stable
  Install-Nsis $MainSetup97 "main 0.97.0"
  Check "main's 0.97.0 build is installed" ((Version-Of $stable.Exe) -like "0.97.0*") "(is $(Version-Of $stable.Exe))"
  Set-Settings $stable @{ autoUpdateCheckEnabled = $true; autoInstallUpdates = $true }
  Set-PluginFeed (Feed "0.98.0" "files/setup98.exe" $sig98)
  $offset = Log-Length $stable.Log
  $null = Start-App $stable.Exe "$base/ok"
  # 0.98.0 may run only seconds before it installs 0.99.0, so its start is
  # read from the log: only it (not main's build) writes this line.
  $middle = Wait-Line $stable.Log $offset 'Update install \(native\): starting the 0\.99\.0 setup' 300
  Check "plugin to native: the plugin installed 0.98.0, which started its own native install" ($null -ne $middle)
  # The copy the plugin's setup started is the first start of 0.98.0: it
  # updates natively from there.
  $relaunched = Wait-Relaunched $stable.Exe "0.99.0" 300
  Check-Installed "plugin to native" $relaunched $offset "native" $null
  Set-PluginFeed (Feed "0.0.1" "files/setup.exe" $sig)
  Stop-Scribe

  # ---- Folders a run left behind ----------------------------------------------
  # A run that ends mid-download leaves its folder in %TEMP%. The next start
  # removes download folders older than a day; make a stand-in look two days
  # old beside a fresh one, start, and check.
  Write-Host "Scenario: the next start removes old download folders"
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
  $null = Start-App $stable.Exe "$base/older"
  Check "old folders: the next start ran" ($null -ne (Wait-Line $stable.Log $offset 'Update check \(native\): up to date'))
  $remaining = @(Update-Folders | Where-Object { $_.Name -ne "n8-update-fresh" })
  Check "old folders: old download folders were removed" ($remaining.Count -eq 0) "($($remaining.Name -join ', '))"
  Check "old folders: a fresh download folder was kept" (Test-Path $fresh)
  Check "old folders: the removal was logged" ((Read-Log $stable.Log $offset) -match 'removed \d+ old download folder')
  Remove-Item $fresh -Recurse -Force -ErrorAction SilentlyContinue
  Stop-Scribe

  # ---- The beta channel ------------------------------------------------------------
  # The feed paths this run asked the server for under /beta/.
  function Beta-Requests { @(Get-Content (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue | Where-Object { $_ -like "/beta/*" }) }
  # status.json's version (the engine's own), once it says $version.
  function Wait-StatusVersion([string] $version, [int] $seconds = 60) {
    $deadline = (Get-Date).AddSeconds($seconds)
    $found = $null
    while ((Get-Date) -lt $deadline) {
      try { $found = (Get-Content (Join-Path $stable.Cache "status.json") -Raw | ConvertFrom-Json).appVersion } catch { }
      if ($found -eq $version) { break }
      Start-Sleep -Seconds 1
    }
    return $found
  }

  Write-Host "Scenario: a copy that never opted in never reads the beta feed"
  Reinstall-98
  Set-Settings $stable @{ betaUpdates = $false; autoUpdateCheckEnabled = $true; autoInstallUpdates = $true }
  Remove-Item (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue
  $offset = Log-Length $stable.Log
  $process = Start-App $stable.Exe "$base/beta"
  $line = Wait-Line $stable.Log $offset 'Update check \(native\): (\S+ available|up to date|check failed|skipped)'
  $summary.Add("| beta: never opted in | ``$line`` |")
  Check "beta, never opted in: up to date on the stable feed" ($line -match 'up to date \(0\.98\.0; the feed names 0\.97\.0\)') "(was '$line')"
  $requests = Beta-Requests
  Check "beta, never opted in: asked for the stable feed" ($requests -contains "/beta/$stablePath") "($($requests -join ', '))"
  Check "beta, never opted in: never asked for the beta feed" (-not ($requests -contains "/beta/$betaPath")) "($($requests -join ', '))"
  Check-Unchanged "beta, never opted in" $process $stable.Exe (Version-Of $stable.Exe)
  Stop-Scribe

  Write-Host "Scenario: opted in, 0.98.0 installs the beta 0.99.0-rc.1, then the final 0.99.0"
  Set-Content $marker "kept across the update" -Encoding utf8
  Set-Settings $stable @{ betaUpdates = $true }
  Remove-Item (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue
  $offset = Log-Length $stable.Log
  $null = Start-App $stable.Exe "$base/beta"
  $started = Wait-Line $stable.Log $offset 'Update install \(native\): starting the 0\.99\.0-rc\.1 setup'
  Check "beta: the native path starts the beta's setup" ($null -ne $started)
  $requests = Beta-Requests
  Check "beta: the opted-in copy read the beta feed" ($requests -contains "/beta/$betaPath") "($($requests -join ', '))"
  # The copy the setup starts is the beta: it logs the install.
  $installed = Wait-Line $stable.Log $offset 'Update installed \(native\): 0\.98\.0 to 0\.99\.0-rc\.1' 300
  $summary.Add("| beta: 0.98.0 to the beta | ``$installed`` |")
  Check "beta: 0.99.0-rc.1 installed and started" ($null -ne $installed)
  $statusVersion = Wait-StatusVersion "0.99.0-rc.1"
  Check "beta: status.json reports 0.99.0-rc.1" ($statusVersion -eq "0.99.0-rc.1") "(was '$statusVersion')"
  $entries = @(Get-ChildItem "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall" | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object { $_.DisplayName -eq "Scribe" })
  Check "beta: one Installed apps entry for Scribe" ($entries.Count -eq 1) "(found $($entries.Count))"
  if ($entries.Count -ge 1) {
    Check "beta: the entry is at 0.99.0-rc.1" ($entries[0].DisplayVersion -like "0.99.0-rc.1*") "(was $($entries[0].DisplayVersion))"
  }
  Check "beta: the user's data is untouched" ((Test-Path $marker) -and ((Get-Content $marker -Raw).Trim() -eq "kept across the update"))
  # The beta, still opted in, is up to date: the beta feed names itself.
  Check "beta: the beta is up to date" ($null -ne (Wait-Line $stable.Log $offset 'Update check \(native\): up to date \(0\.99\.0-rc\.1; the feed names' 120))
  Stop-Scribe
  # The final release is out: the stable feed names 0.99.0, the beta feed
  # still the candidate.
  Write-Json "beta/$stablePath" (Feed "0.99.0" "files/setup.exe" $sig)
  $offset = Log-Length $stable.Log
  $null = Start-App $stable.Exe "$base/beta"
  $started = Wait-Line $stable.Log $offset 'Update install \(native\): starting the 0\.99\.0 setup'
  Check "beta to final: the native path starts the 0.99.0 setup" ($null -ne $started)
  # The copy the setup starts logs the install (the executable's own
  # version field would read "0.99.0*" for the beta too, so the log decides).
  $installed = Wait-Line $stable.Log $offset 'Update installed \(native\): 0\.99\.0-rc\.1 to 0\.99\.0$' 300
  $summary.Add("| beta: the beta to the final release | ``$installed`` |")
  Check "beta to final: the final release logs the install" ($null -ne $installed)
  Check "beta to final: status.json reports 0.99.0" ((Wait-StatusVersion "0.99.0") -eq "0.99.0")
  Stop-Scribe
  # Each setup ran from its download folder, which stays until it is a day
  # old ("old folders" proves that removal); the scenarios below check that
  # their own attempts leave none, so these two go now.
  foreach ($folder in Update-Folders) { Remove-Item $folder.FullName -Recurse -Force -ErrorAction SilentlyContinue }

  Write-Host "Scenario: a beta copy opts out and keeps its version"
  Uninstall-Nsis $stable
  Install-Nsis $SetupRc "beta 0.99.0-rc.1"
  Set-Settings $stable @{ betaUpdates = $false }
  # The stable release is older than the beta: nothing to install, and
  # never a downgrade.
  Write-Json "beta/$stablePath" (Feed "0.98.0" "files/setup98.exe" $sig98)
  Remove-Item (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue
  $versionBefore = Version-Of $stable.Exe
  $offset = Log-Length $stable.Log
  $process = Start-App $stable.Exe "$base/beta"
  $line = Wait-Line $stable.Log $offset 'Update check \(native\): (\S+ available|up to date|check failed|skipped)'
  $summary.Add("| beta: opted out | ``$line`` |")
  Check "beta, opted out: up to date, no downgrade" ($line -match 'up to date \(0\.99\.0-rc\.1; the feed names 0\.98\.0\)') "(was '$line')"
  $requests = Beta-Requests
  Check "beta, opted out: never asked for the beta feed" (-not ($requests -contains "/beta/$betaPath")) "($($requests -join ', '))"
  Check-Unchanged "beta, opted out" $process $stable.Exe $versionBefore
  Check "beta, opted out: still 0.99.0-rc.1" ((Wait-StatusVersion "0.99.0-rc.1") -eq "0.99.0-rc.1")
  Stop-Scribe

  # The rescue: the beta that cannot start (two failed starts on record)
  # finds the next beta through safe mode, even with the switch off, since a
  # copy running a beta reads the beta feed in safe mode. The stable feed
  # still names the older 0.98.0.
  Write-Host "Scenario: a beta that cannot start is repaired by the next beta"
  Write-Json "beta/$betaPath" (Feed "0.99.0-rc.2" "files/rc2.exe" $sigRc2)
  Remove-Item (Join-Path $stable.Cache "safe-mode-tried.txt") -ErrorAction SilentlyContinue
  Set-Content (Join-Path $stable.Cache "start-count") "2" -Encoding ascii
  Remove-Item (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue
  $offset = Log-Length $stable.Log
  $null = Start-App $stable.Exe "$base/beta" -KeepStartCount
  $safe = Wait-Line $stable.Log $offset 'Safe mode: the last 2 starts of Scribe 0\.99\.0-rc\.1 failed'
  Check "beta rescue: the start runs safe mode" ($null -ne $safe)
  Check "beta rescue: safe mode installs 0.99.0-rc.2" ($null -ne (Wait-Line $stable.Log $offset 'Safe mode: installing 0\.99\.0-rc\.2' 120))
  $requests = Beta-Requests
  Check "beta rescue: safe mode read the beta feed" ($requests -contains "/beta/$betaPath") "($($requests -join ', '))"
  $installed = Wait-Line $stable.Log $offset 'Update installed \(native\): 0\.99\.0-rc\.1 to 0\.99\.0-rc\.2, in safe mode' 300
  $summary.Add("| beta: safe mode repairs a beta | ``$installed`` |")
  Check "beta rescue: 0.99.0-rc.2 installed in safe mode" ($null -ne $installed)
  Check "beta rescue: status.json reports 0.99.0-rc.2" ((Wait-StatusVersion "0.99.0-rc.2") -eq "0.99.0-rc.2")
  Stop-Scribe
  foreach ($folder in Update-Folders) { Remove-Item $folder.FullName -Recurse -Force -ErrorAction SilentlyContinue }
  Write-Json "beta/$stablePath" (Feed "0.97.0" "files/setup.exe" $sig)
  Write-Json "beta/$betaPath" (Feed "0.99.0-rc.1" "files/rc.exe" $sigRc)

  # ---- Scribe Dev ----------------------------------------------------------------
  Write-Host "Scenario: Scribe Dev reads only the Dev feed"
  Install-Nsis $DevSetup98 "Dev 0.98.0"
  Check "Scribe Dev 0.98.0 is installed" ((Version-Of $dev.Exe) -like "0.98.0*") "(is $(Version-Of $dev.Exe))"
  # A first start (up to date) makes its settings; then installs are off, so
  # the stable-bytes test setup named for Dev is only announced.
  $offset = Log-Length $dev.Log
  $null = Start-App $dev.Exe "$base/older"
  $null = Wait-Line $dev.Log $offset 'Scribe setup complete'
  Set-Settings $dev @{ autoInstallUpdates = $false }
  Remove-Item (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue
  $offset = Log-Length $dev.Log
  $process = Start-App $dev.Exe "$base/devscen"
  $line = Wait-Line $dev.Log $offset 'Update check \(native\): (\S+ available|up to date|check failed|skipped)'
  $summary.Add("| Scribe Dev reads the Dev feed | ``$line`` |")
  Check "Scribe Dev: 0.99.0 from the Dev feed is announced" ($line -match '0\.99\.0 available \(automatic installs are off\)') "(was '$line')"
  $requests = @(Get-Content (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue | Where-Object { $_ -like "/devscen/*" })
  Check "Scribe Dev asked for the Dev feed" ($requests -contains "/devscen/$devPath") "($($requests -join ', '))"
  Check "Scribe Dev never asked for the stable feed" (-not ($requests -contains "/devscen/$stablePath")) "($($requests -join ', '))"
  Check-Unchanged "Scribe Dev" $process $dev.Exe (Version-Of $dev.Exe)
  Stop-Scribe
} finally {
  Stop-Scribe
  Clear-TestVariables
  if ($server -and -not $server.HasExited) { Stop-Process -Id $server.Id -Force }
  if ($env:GITHUB_STEP_SUMMARY) {
    @("## Native updater scenarios", "", "| Scenario | Outcome |", "|---|---|") + $summary | Add-Content $env:GITHUB_STEP_SUMMARY
  }
}

if ($failures.Count -gt 0) {
  throw "$($failures.Count) check(s) failed: $($failures -join '; ')"
}
Write-Host "All native updater checks passed."
