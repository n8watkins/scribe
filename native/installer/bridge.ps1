# The native installer over the newest published Tauri release, on a
# throwaway GitHub runner (.github/workflows/native-installer.yml). The real
# app, not the bundle bridge spike's stub: the published Tauri Scribe is
# installed and started (so it makes its real data and its WebView2 folder),
# then the native setup or MSI updates it the way the updater plugin runs an
# update, and the native exe (built with the installed-data switch) must
# start from the install folder on the real data and answer on its
# dictation-state interface.
#
# Scenarios:
#   reference      today's footprint: the Tauri release installed, started,
#                  uninstalled; what its uninstall leaves is what the native
#                  uninstall must leave.
#   nsis-closed    the app closed before the update (/S /UPDATE, no /R so
#                  the data folders can be compared byte for byte before the
#                  exe opens them), then started as sign-in does (--minimized)
#                  and asked to exit (--exit-after-ms): it must leave cleanly.
#   nsis-running   the Tauri app and its WebView2 still running when the
#                  setup starts (/S /UPDATE /R /ARGS): the setup stops them,
#                  the WebView data folder still goes.
#   msi            the release's MSI upgraded by the native MSI as the plugin
#                  runs one (AUTOLAUNCHAPP, LAUNCHAPPARGS).
#
# The helpers (Check, Installed-Entries, Run-Value, Shortcut-Target, ...) are
# the bundle bridge spike's (spikes/bundle-bridge/scripts/common.ps1).
# Writes to HKCU, HKLM, Program Files and the user profile: CI only.
# Keep this file ASCII.
param(
  [Parameter(Mandatory)] [string] $Setup,
  [Parameter(Mandatory)] [string] $Msi,
  # The native exe the setup carries, to recognise it once installed.
  [Parameter(Mandatory)] [string] $NativeExe,
  [Parameter(Mandatory)] [string] $OldSetup,
  [Parameter(Mandatory)] [string] $OldMsi,
  [Parameter(Mandatory)] [string] $OldTag,
  [Parameter(Mandatory)] [string] $Version,
  [Parameter(Mandatory)] [string] $ResultsPath,
  # The staged bundle folder (native/installer/stage.ps1): what the native
  # build ships under resources\.
  [Parameter(Mandatory)] [string] $Staged
)

if (-not $env:GITHUB_ACTIONS) { throw "CI only: this script installs and uninstalls Scribe and deletes its data" }
. (Join-Path $PSScriptRoot "..\..\spikes\bundle-bridge\scripts\common.ps1")

$identifier = "com.natkins.scribe"
$localData = Join-Path $env:LOCALAPPDATA $identifier
$roamingData = Join-Path $env:APPDATA $identifier
# Where Tauri 2 points WebView2 on Windows: the app's local data folder.
$webView = Join-Path $localData "EBWebView"
$control = Join-Path $env:USERPROFILE ".scribe\control.json"
$msiexec = Join-Path $env:SYSTEMROOT "System32\msiexec.exe"
$programDir = Join-Path $env:ProgramFiles "Scribe"
$nativeHash = (Get-FileHash $NativeExe -Algorithm SHA256).Hash
# What the native build installs besides Scribe.exe and uninstall.exe
# (native/installer/stage.ps1).
$engineFiles = @(Get-ChildItem (Join-Path $Staged "resources\bin\windows") -File | ForEach-Object { "bin\windows\$($_.Name)" })
if ($engineFiles.Count -lt 9) { throw "The staged bundle ships only $($engineFiles.Count) engine files" }
Note "engine files the native build ships: $($engineFiles -join ', ')"

# Folders beside the one that goes, each with a file that must stay.
$neighbors = @(
  (Join-Path $env:LOCALAPPDATA "$identifier.dev\EBWebView"),   # Scribe Dev's WebView data
  (Join-Path $localData "EBWebViewKeep"),                      # a name that starts the same
  (Join-Path $roamingData "EBWebView")                         # the same name in the roaming folder
)

function Wait-Until([scriptblock] $Condition, [int] $TimeoutSec) {
  $deadline = (Get-Date).AddSeconds($TimeoutSec)
  while ((Get-Date) -lt $deadline) {
    $value = & $Condition
    if ($value) { return $value }
    Start-Sleep -Milliseconds 500
  }
  return $null
}

function WebView-Processes {
  @(Get-CimInstance Win32_Process | Where-Object {
      $_.Name -eq "msedgewebview2.exe" -and (($_.CommandLine -replace '"', '') -like "*--user-data-dir=$webView*")
    })
}

function Stop-All {
  Stop-Scribe
  Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath -like "*\Scribe\bin\*" } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  WebView-Processes | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  [void](Wait-Until { (WebView-Processes).Count -eq 0 } 20)
}

function Clean-All {
  Stop-All
  foreach ($e in (Installed-Entries)) {
    if ($e.UninstallString -match '(\{[0-9A-Fa-f-]+\})') {
      Run-Wait $msiexec "/x $($Matches[1]) /quiet /norestart" | Out-Null
    }
  }
  Reset-Machine
  foreach ($dir in @($programDir, (Join-Path $env:LOCALAPPDATA "$identifier.dev"), (Split-Path $control))) {
    Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
  }
  foreach ($lnk in @((Join-Path $machineStartMenu "Scribe"))) {
    Remove-Item -LiteralPath $lnk -Recurse -Force -ErrorAction SilentlyContinue
  }
}

function Files-Under([string] $folder) {
  if (-not (Test-Path $folder)) { return @() }
  @(Get-ChildItem $folder -Recurse -File | ForEach-Object { $_.FullName.Substring($folder.Length + 1) } | Sort-Object)
}

# Every file of both data folders with its hash, but the WebView folder's.
function Data-Print {
  $lines = foreach ($dir in $roamingData, $localData) {
    if (-not (Test-Path $dir)) { "$dir missing"; continue }
    Get-ChildItem $dir -Recurse -File | Where-Object { -not $_.FullName.StartsWith("$webView\", "OrdinalIgnoreCase") } |
      Sort-Object FullName | ForEach-Object { "{0} {1}" -f $_.FullName, (Get-FileHash $_.FullName -Algorithm SHA256).Hash }
  }
  $lines -join "`n"
}

# Starts the installed Tauri app as a person would, and waits until it has
# made its database and its WebView2 data folder.
function Start-Tauri([string] $exe) {
  $process = Start-Process $exe -PassThru
  $ready = Wait-Until { (Test-Path (Join-Path $roamingData "scribe.sqlite3")) -and (Test-Path $webView) -and (WebView-Processes).Count -gt 0 } 90
  Check "the Tauri app ($OldTag) made its database and its WebView2 folder $webView" ([bool]$ready) "(EBWebView folders under LOCALAPPDATA: $((Get-ChildItem $env:LOCALAPPDATA -Directory -Recurse -Depth 2 -Filter EBWebView -ErrorAction SilentlyContinue).FullName -join ', '))"
  if ($ready) { Note "WebView2 processes for $webView`: $((WebView-Processes).Count); files in it: $((Get-ChildItem $webView -Recurse -File).Count)" }
  return $process
}

function Plant-Neighbors {
  foreach ($dir in $neighbors) {
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Set-Content (Join-Path $dir "keep.txt") "native-installer neighbor" -Encoding ascii
  }
}

function Check-Neighbors {
  foreach ($dir in $neighbors) {
    Check "the neighbor $dir is untouched" (Test-Path (Join-Path $dir "keep.txt"))
  }
}

# The native exe running from $exe, started by the setup or MSI; it must be
# on the real data and answer on its dictation-state interface.
function Check-Answers([string] $exe, [bool] $minimized) {
  $proc = Wait-Until {
    Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and (Same-Path $_.ExecutablePath $exe) } | Select-Object -First 1
  } 60
  Check "the native exe was started from $exe" ([bool]$proc)
  if (-not $proc) { return }
  $hasFlag = $proc.CommandLine -match '(^|\s)--minimized(\s|$)'
  Check "it was started with --minimized=$minimized" ($hasFlag -eq $minimized) "(command line: $($proc.CommandLine))"
  $info = Wait-Until {
    try { $c = Get-Content $control -Raw | ConvertFrom-Json; if ($c.pid -eq $proc.ProcessId) { $c } } catch { $null }
  } 60
  Check "it wrote the dictation-state discovery file $control" ([bool]$info)
  if ($info) {
    try {
      $status = Invoke-RestMethod -Uri ($info.baseUrl + $info.endpoints.status) -Headers @{ Authorization = "Bearer $($info.readToken)" } -TimeoutSec 10
      Check "it answers /v1/status as version $Version" ($status.appVersion -eq $Version) "(appVersion '$($status.appVersion)', status '$($status.status)')"
    } catch {
      Check "it answers /v1/status" $false "($($_.Exception.Message))"
    }
  }
  $log = Join-Path $localData "logs\Scribe.log"
  $text = if (Test-Path $log) { Get-Content $log -Raw } else { "" }
  $line = ([regex]::Matches($text, '[^\n]*\(native shell[^\n]*data folder [^\n]*')) | Select-Object -Last 1
  Check "its log in $log says it runs in $roamingData" ($line -and $line.Value -like "*data folder $roamingData*") "('$line')"
  # The log file is shared with the Tauri app the setup replaced: only what
  # follows the native exe's start line (the one found above) is its own.
  $at = if ($line) { $line.Index } else { 0 }
  $oldPanics = @($text.Substring(0, $at) -split "`n" | Where-Object { $_.Contains("PANIC") } | ForEach-Object { $_.Trim() } | Select-Object -First 3)
  if ($oldPanics.Count) { Note "before the native exe started, the log has: $($oldPanics -join ' | ')" }
  $panics = @($text.Substring($at) -split "`n" | Where-Object { $_.Contains("PANIC") } | ForEach-Object { $_.Trim() } | Select-Object -First 3)
  Check "its log has no panic" ($panics.Count -eq 0) "($($panics -join ' | '))"
  Keep-Log
}

# Kept for the uploaded results: Clean-All empties the data folders.
function Keep-Log {
  $log = Join-Path $localData "logs\Scribe.log"
  if (Test-Path $log) {
    $keep = Join-Path $env:RUNNER_TEMP "logs"
    New-Item -ItemType Directory -Force $keep | Out-Null
    Copy-Item $log (Join-Path $keep "$($script:scenario -replace '[^\w.-]+', '-').log") -Force
  }
}

# The native exe started with --exit-after-ms must leave through its usual
# exit path (main.rs): the engine stopped, exit code 0, nothing of it left
# running from the install folder, and no panic in its part of the log.
function Check-CleanExit([System.Diagnostics.Process] $process, [int] $afterMs, [string] $folder) {
  $exited = $process.WaitForExit($afterMs + 60000)
  Check "it exits by itself through its usual exit path (--exit-after-ms $afterMs)" $exited
  if (-not $exited) { return }
  Check "its exit code is 0" ($process.ExitCode -eq 0) "(was $($process.ExitCode))"
  $log = Join-Path $localData "logs\Scribe.log"
  $text = if (Test-Path $log) { Get-Content $log -Raw } else { "" }
  $line = ([regex]::Matches($text, '[^\n]*\(native shell[^\n]*data folder [^\n]*')) | Select-Object -Last 1
  $own = if ($line) { $text.Substring($line.Index) } else { "" }
  $last = @($own -split "`n" | Where-Object { $_.Trim() } | Select-Object -Last 1) -join ""
  Check "its log says it was asked to exit and exited (0)" ($own.Contains("Exiting after $afterMs ms") -and $own.Contains("The native shell exited (0)")) "(last line: '$($last.Trim())')"
  $panics = @($own -split "`n" | Where-Object { $_.Contains("PANIC") } | ForEach-Object { $_.Trim() } | Select-Object -First 3)
  Check "its log has no panic up to its exit" ($panics.Count -eq 0) "($($panics -join ' | '))"
  $left = @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith("$folder\", "OrdinalIgnoreCase") })
  Check "nothing is left running from $folder" ($left.Count -eq 0) "(running: $(($left | ForEach-Object { $_.ExecutablePath }) -join ', '))"
  Keep-Log
}

function Check-NativeInstall([string] $folder, [string[]] $extraAllowed) {
  $exe = Join-Path $folder "Scribe.exe"
  Check "Scribe.exe is in $folder" (Test-Path $exe)
  if (Test-Path $exe) {
    Check "Scribe.exe is the native build" ((Get-FileHash $exe -Algorithm SHA256).Hash -eq $nativeHash)
  }
  $entries = Installed-Entries
  Check "exactly one Scribe entry in Installed apps" ($entries.Count -eq 1) "(found $($entries.Count))"
  if ($entries.Count -ge 1) {
    Check "Installed apps version is $Version" ($entries[0].DisplayVersion -eq $Version) "(was '$($entries[0].DisplayVersion)')"
    Check "Installed apps publisher is n8builds.dev" ($entries[0].Publisher -eq "n8builds.dev") "(was '$($entries[0].Publisher)')"
  }
  $files = Files-Under $folder
  $expected = @("Scribe.exe") + $engineFiles + @(Get-ChildItem "$folder\models" -File -ErrorAction SilentlyContinue | ForEach-Object { "models\$($_.Name)" }) + $extraAllowed
  $unexpected = @($files | Where-Object { $_ -notin $expected })
  $missing = @(($engineFiles + "Scribe.exe" + "models\ggml-silero-v5.1.2.bin") | Where-Object { $_ -notin $files })
  Check "the install folder holds only the native build's files" ($unexpected.Count -eq 0) "(not the native build's: $($unexpected -join ', '))"
  Check "every engine file and the voice detector model are there" ($missing.Count -eq 0) "(missing: $($missing -join ', '))"
  Note "install folder after the update: $($files -join ', ')"
}

# What an uninstall leaves, as lines to compare.
function Footprint([string] $folder) {
  # EBWebViewKeep is a planted neighbor (Plant-Neighbors), checked on its own.
  $local = if (Test-Path $localData) { @(Get-ChildItem $localData -Name | Where-Object { $_ -notin "EBWebView", "EBWebViewKeep" } | Sort-Object) -join "," } else { "missing" }
  $roaming = if (Test-Path $roamingData) { "kept" } else { "missing" }
  [ordered]@{
    "files in the install folder"     = (Files-Under $folder) -join ","
    "Installed apps entries"          = (Installed-Entries).Count
    "n8builds.dev key"                = Test-Path -LiteralPath $newKey
    "natkins key"                     = Test-Path -LiteralPath $oldKey
    "Run value"                       = $null -ne (Run-Value)
    "Start menu shortcut"             = Test-Path -LiteralPath (Join-Path $userStartMenu "Scribe\Scribe.lnk")
    "desktop shortcut"                = Test-Path -LiteralPath (Join-Path ([Environment]::GetFolderPath("Desktop")) "Scribe.lnk")
    "roaming data folder"             = $roaming
    $localKey                         = $local
  }
}
$localKey = "local data folder (but EBWebView)"

function Uninstall-Nsis([string] $folder) {
  Stop-All
  $code = Run-Wait (Join-Path $folder "uninstall.exe") "/S _?=$folder"
  Check "the uninstaller exit code is 0" ($code -eq 0) "(was $code)"
  # In place (`_?=`) it cannot delete itself; the usual run does.
  Remove-Item -LiteralPath (Join-Path $folder "uninstall.exe") -Force -ErrorAction SilentlyContinue
  if ((Test-Path $folder) -and (Files-Under $folder).Count -eq 0) { Remove-Item -LiteralPath $folder -Recurse -Force }
}

$runner = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
Scenario "Runner"
Note "elevated: $runner; explorer.exe: $(@(Get-Process explorer -ErrorAction SilentlyContinue).Count); old release $OldTag; native $Version"

# ---- reference: what today's uninstall leaves ------------------------------
Scenario "Reference: $OldTag installed, started and uninstalled"
Clean-All
$code = Run-Wait $OldSetup "/S"
Check "$OldTag setup exit code is 0" ($code -eq 0) "(was $code)"
$exe = Join-Path $defaultDir "Scribe.exe"
[void](Start-Tauri $exe)
if ($null -eq (Run-Value)) { Set-ItemProperty -LiteralPath $runKey -Name "Scribe" -Value "`"$exe`" --minimized" }
Uninstall-Nsis $defaultDir
$reference = Footprint $defaultDir
foreach ($k in $reference.Keys) { Note "today's uninstall leaves: $k = $($reference[$k])" }
Check "today's uninstall keeps the WebView data (the delete-data box is off when silent)" (Test-Path $webView)

# ---- NSIS -------------------------------------------------------------------
function Nsis-Scenario([string] $name, [bool] $running, [string] $arguments, [bool] $minimized) {
  Scenario "NSIS $OldTag -> native $Version, $name ($arguments)"
  Clean-All
  $code = Run-Wait $OldSetup "/S"
  Check "$OldTag setup exit code is 0" ($code -eq 0) "(was $code)"
  $exe = Join-Path $defaultDir "Scribe.exe"
  $oldFiles = Files-Under $defaultDir
  Note "$OldTag installed: $($oldFiles -join ', ')"
  [void](Start-Tauri $exe)
  if ($null -eq (Run-Value)) {
    Note "the Tauri app wrote no Run value (Launch at startup off by default); seeding the one it writes"
    Set-ItemProperty -LiteralPath $runKey -Name "Scribe" -Value "`"$exe`" --minimized"
  }
  Plant-Neighbors
  # An engine file a later build might drop, beside the release's own
  # bin\windows\README.md, which the native build does not ship.
  Set-Content (Join-Path $defaultDir "bin\windows\ggml-dropped.dll") "stale" -Encoding ascii
  $startLnk = Join-Path $userStartMenu "Scribe\Scribe.lnk"
  $desktopLnk = Join-Path ([Environment]::GetFolderPath("Desktop")) "Scribe.lnk"
  $hadDesktop = Test-Path -LiteralPath $desktopLnk
  $runBefore = Run-Value
  if (-not $running) {
    Stop-All
    $dataBefore = Data-Print
  } else {
    Note "left running: Scribe.exe pid $(@(Get-Process Scribe -ErrorAction SilentlyContinue).Id -join ','), $((WebView-Processes).Count) WebView2 process(es)"
  }

  $code = Run-Wait $Setup $arguments
  Check "native setup exit code is 0" ($code -eq 0) "(was $code)"
  Check-NativeInstall $defaultDir @("uninstall.exe")
  Check "the release's bin\windows\README.md is gone" (-not (Test-Path (Join-Path $defaultDir "bin\windows\README.md")))
  Check "the stale engine file is gone" (-not (Test-Path (Join-Path $defaultDir "bin\windows\ggml-dropped.dll")))
  Check "the n8builds.dev key records $defaultDir" (Same-Path (Default-Value $newKey) $defaultDir) "(was '$(Default-Value $newKey)')"
  $runAfter = Run-Value
  Check "the Run value is unchanged" ($runAfter -eq $runBefore) "(was '$runAfter', before '$runBefore')"
  Check "the Run value starts the native exe" (Same-Path (Run-Value-Exe $runAfter) $exe)
  Check "the Start menu shortcut points at the native exe" (Same-Path (Shortcut-Target $startLnk) $exe) "('$(Shortcut-Target $startLnk)')"
  if ($hadDesktop) { Check "the desktop shortcut points at the native exe" (Same-Path (Shortcut-Target $desktopLnk) $exe) }
  Check "the WebView2 data folder $webView is gone" (-not (Test-Path $webView))
  Check "no WebView2 process for it is left" ((WebView-Processes).Count -eq 0)
  Check "the app's local data folder itself stays (cache, logs)" (Test-Path $localData)
  Check-Neighbors
  if (-not $running) {
    # Before the native exe opens the database: so this scenario's setup
    # runs without /R, and the exe is started below as sign-in would.
    Check "the data folders are byte for byte unchanged (but the WebView folder)" ((Data-Print) -eq $dataBefore)
  }
  # Started here (no /R): with --exit-after-ms, so it also proves its own
  # clean exit on the real data.
  $started = $null
  $exitAfterMs = 20000
  if ($arguments -notmatch '(^|\s)/R(\s|$)') {
    Check "the setup started no Scribe without /R" (@(Get-Process Scribe -ErrorAction SilentlyContinue).Count -eq 0)
    $startArgs = @("--exit-after-ms", "$exitAfterMs")
    if ($minimized) { $startArgs = @("--minimized") + $startArgs }
    $started = Start-Process $exe -ArgumentList $startArgs -PassThru
    # Taken at once, so the exit code can be read after the process ends.
    [void]$started.Handle
  }
  Check "no Tauri Scribe process is left" (@(Get-CimInstance Win32_Process | Where-Object { $_.Name -eq "Scribe.exe" -and $_.ExecutablePath -and (Get-FileHash $_.ExecutablePath).Hash -ne $nativeHash }).Count -eq 0)

  Check-Answers $exe $minimized
  if ($started) { Check-CleanExit $started $exitAfterMs $defaultDir }

  Uninstall-Nsis $defaultDir
  $after = Footprint $defaultDir
  foreach ($k in $reference.Keys) {
    if ($k -eq $localKey) {
      # The uninstall keeps the app's data, as today's. What the native
      # exe wrote there while it ran (a file the old release never made)
      # stays too: the check is that nothing today's keeps went.
      $kept = @("$($after[$k])" -split ",")
      $gone = @("$($reference[$k])" -split "," | Where-Object { $_ -and $_ -notin $kept })
      Check "after uninstall, as today: $k keeps all today's does" ($gone.Count -eq 0) "(gone: $($gone -join ', '))"
      $extra = @($kept | Where-Object { $_ -and $_ -notin ("$($reference[$k])" -split ",") })
      if ($extra.Count) { Note "the native exe's own files there, kept as data: $($extra -join ', ')" }
      continue
    }
    Check "after uninstall, as today: $k" ("$($after[$k])" -eq "$($reference[$k])") "(native '$($after[$k])', today '$($reference[$k])')"
  }
  Check-Neighbors
}

# /R would start the native exe at once, and it opens the database and
# writes its log before the data folders can be compared. The relaunch is
# proved by the scenario below and by the MSI's AUTOLAUNCHAPP.
Nsis-Scenario "app closed" $false "/S /UPDATE" $true
Nsis-Scenario "app and WebView2 running" $true "/S /UPDATE /R /ARGS" $false

# ---- MSI --------------------------------------------------------------------
Scenario "MSI $OldTag -> native $Version (AUTOLAUNCHAPP, --minimized)"
Clean-All
$code = Run-Wait $msiexec "/i `"$OldMsi`" /qn /norestart"
Check "$OldTag MSI exit code is 0" ($code -eq 0) "(was $code)"
$exe = Join-Path $programDir "Scribe.exe"
Note "$OldTag MSI installed: $((Files-Under $programDir) -join ', ')"
[void](Start-Tauri $exe)
Stop-All
$code = Run-Wait $msiexec "/i `"$Msi`" /quiet /promptrestart AUTOLAUNCHAPP=True LAUNCHAPPARGS=`"--minimized`""
Check "native MSI exit code is 0" ($code -eq 0) "(was $code)"
# The WiX template puts an "Uninstall Scribe" shortcut in the install folder
# (the release's MSI has it too); the major upgrade removes every other file
# of the old product.
Check-NativeInstall $programDir @("Uninstall Scribe.lnk")
Check "the release's bin\windows\README.md is gone" (-not (Test-Path (Join-Path $programDir "bin\windows\README.md")))
Note "the MSI has no hooks: the WebView2 folder is $(if (Test-Path $webView) { 'left' } else { 'gone' }) after the upgrade"
Check-Answers $exe $true
Stop-All
$entry = (Installed-Entries) | Select-Object -First 1
if ($entry -and $entry.UninstallString -match '(\{[0-9A-Fa-f-]+\})') {
  $code = Run-Wait $msiexec "/x $($Matches[1]) /qn /norestart"
  Check "the MSI uninstall exit code is 0" ($code -eq 0) "(was $code)"
}
Check "no Scribe entry in Installed apps" ((Installed-Entries).Count -eq 0)
Check "the Program Files folder is gone" (-not (Test-Path $programDir)) "(left: $((Files-Under $programDir) -join ', '))"

Clean-All
Write-Results $ResultsPath "Native installer over $OldTag"
if ($script:failures.Count -gt 0) {
  throw "$($script:failures.Count) check(s) failed: $($script:failures -join '; ')"
}
Write-Host "All native installer checks passed."
