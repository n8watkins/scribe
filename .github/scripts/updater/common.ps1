# What the updater scenarios share: run.ps1 (the Tauri app) and native.ps1
# (the native app) dot-source it after their parameters, which must include
# $Work (the feed server's folder), $PubKey and $Port. CI only.

. (Join-Path $PSScriptRoot "limits.ps1")

# Longer than any one wait below or in a scenario (300 s at most).
$watchdogSeconds = 420

$failures = New-Object System.Collections.Generic.List[string]

$summary = New-Object System.Collections.Generic.List[string]

# The log line that says a start is done; native.ps1 has its own.
$startedLine = 'Scribe setup complete'
$base = "http://127.0.0.1:$Port"
$key = (Get-Content $PubKey -Raw).Trim()

function Signature([string] $setup) { (Get-Content "$setup.sig" -Raw).Trim() }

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

function Check([string] $name, [bool] $ok, [string] $detail = "") {
  if ($ok) { Write-Host "  PASS  $name" }
  else { Write-Host "  FAIL  $name $detail"; $failures.Add($name) }
  Set-Progress $name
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

# Starts the feed server and waits, up to a minute, until it hands out
# $path: Python can take seconds to start on a busy runner. Throws when it
# never does, since every scenario after it would fail for that reason.
function Start-FeedServer([string] $path) {
  $log = Join-Path $env:RUNNER_TEMP "updater-server.log"
  $process = Start-Process python -ArgumentList @((Join-Path $PSScriptRoot "server.py"), $Work, $Port) -PassThru -NoNewWindow -RedirectStandardError $log
  [void]$process.Handle # keeps ExitCode readable after exit
  $started = Get-Date
  $last = ""
  while (((Get-Date) - $started).TotalSeconds -lt 60) {
    if ($process.HasExited) { $last = "it exited with $($process.ExitCode)"; break }
    try {
      if ((Invoke-WebRequest "$base/$path" -UseBasicParsing -TimeoutSec 5).StatusCode -eq 200) {
        Check "the feed server answers" $true
        Write-Host "        after $([int]((Get-Date) - $started).TotalMilliseconds) ms"
        return $process
      }
    } catch { $last = $_.Exception.Message }
    Start-Sleep -Milliseconds 250
  }
  if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force }
  throw "The feed server did not answer for $path within 60 s ($last): $(Get-Content $log -Raw -ErrorAction SilentlyContinue)"
}

function Scribe-Processes {
  @(Get-CimInstance Win32_Process -Filter "Name = 'Scribe.exe' OR Name = 'Scribe Dev.exe'" -OperationTimeoutSec 60)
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
  $result = Invoke-Limited $setup "/S" -folders $stable.Folder, $dev.Folder
  Check "the $what setup exits with 0 and leaves nothing running" $result.Ok $result.Detail
}

# `_?=` makes the NSIS uninstaller run in place and wait.
function Uninstall-Nsis([hashtable] $app) {
  Stop-Scribe
  $uninstaller = Join-Path $app.Folder "uninstall.exe"
  if (Test-Path $uninstaller) {
    $result = Invoke-Limited $uninstaller "/S _?=$($app.Folder)" -folders $app.Folder
    Check "$($app.Name) uninstalls and leaves nothing running" $result.Ok $result.Detail
  }
  Remove-Item $app.Folder -Recurse -Force -ErrorAction SilentlyContinue
}

function Set-Settings([hashtable] $app, [hashtable] $patch) {
  Stop-Scribe
  $database = Join-Path $app.Data "scribe.sqlite3"
  if (-not (Test-Path $database)) {
    # A first start (with nothing to install) writes the settings.
    $offset = Log-Length $app.Log
    $null = Start-App $app.Exe "$base/older"
    $null = Wait-Line $app.Log $offset $startedLine 120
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
  Set-Progress "waiting for the log line $pattern"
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
  Set-Progress "waiting for $version to start again"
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
  Set-Progress "waiting for the speech engine of process $parentId"
  $deadline = (Get-Date).AddSeconds($seconds)
  $engine = $null
  while ((Get-Date) -lt $deadline) {
    $engine = Get-CimInstance Win32_Process -Filter "Name = 'scribe-parakeet.exe' AND ParentProcessId = $parentId" -OperationTimeoutSec 60 | Select-Object -First 1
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
