# The native app's own updater and safe mode on a real install
# (.github/workflows/native-updater.yml). The app that asks, exits, stops its
# engine, starts the setup and is started again is the native one, installed
# by its own setup and run plainly, so it is the installed copy
# (native/src/this_copy.rs) on the user's folders. Runs on a throwaway
# Windows runner: it installs and uninstalls Scribe, changes its settings and
# the sign-in entry, and serves updates from 127.0.0.1, so it must never run
# on a real PC.
#
# One run is one scenario (-Scenario), and the workflow gives each a step of
# its own: GitHub keeps the state of the steps even when the machine drops its
# connection and the log is lost, so the step says where that was. Each starts
# from a fresh install and needs nothing from the ones before it.
#
#   refused        a changed byte: nothing installs and Scribe keeps running
#                    (this app has no backup updater to ask);
#   beta to beta     0.99.0-rc.1, started as sign-in does and with a speech
#                    model loaded, installs 0.99.0-rc.2 from the beta feed;
#   beta to final    0.99.0-rc.1 with its window open installs 0.99.0 from
#                    the stable feed;
#   repair           0.99.0-rc.1 crashes at two starts in a row; the third
#                    installs 0.99.0-rc.2 before Scribe opens, with "Get beta
#                    versions" and automatic installs both off;
#   assistant        0.99.0-rc.1 installs 0.99.0-rc.2, and that the final
#                    0.99.0, while the scribe-mcp.exe of each is open as
#                    Claude or Codex keeps it; both go on answering, and an
#                    uninstall ends and removes them all;
#   held files       another program holds Scribe.exe open as a virus scanner
#                    does. For a few seconds: 0.99.0-rc.1 still installs
#                    0.99.0-rc.2. For longer than the setup waits: the setup
#                    fails, every file and the Installed apps entry stay
#                    0.99.0-rc.1's, and it is started again. The same when a
#                    file is taken while the setup writes the new version.
#                    Programs that have Scribe.exe open but let it be renamed
#                    (Windows itself and Explorer do for a moment now and
#                    then) hold nothing up, and are not closed;
#   going back       the switches off, the beta uninstalled, the newest
#                    published release installed, which stays, with the data
#                    kept. Always the newest one, Tauri or native: this checks
#                    that it finds itself up to date, which an older one would
#                    not. docs/BETA.md gives a user the same steps, but names
#                    the last Tauri release.
#
# Keep this file ASCII.
param(
  [Parameter(Mandatory)] [ValidateSet("refused", "beta to beta", "beta to final", "repair", "assistant", "held files", "going back")] [string] $Scenario,
  [Parameter(Mandatory)] [string] $OldSetup, # the newest published release's own setup
  [Parameter(Mandatory)] [string] $OldVersion,
  # The rest is where the workflow's earlier steps put it.
  [string] $Work = "$env:RUNNER_TEMP\updater-feeds", # the feeds
  # Each native setup has its signature next to it (<setup>.sig), made with
  # the job's key for its own version, as beta.yml and release.yml sign.
  [string] $SetupRc = "$env:RUNNER_TEMP\updater-setups\Scribe_0.99.0-rc.1_x64-setup.exe",  # with test-updates
  [string] $SetupRc2 = "$env:RUNNER_TEMP\updater-setups\Scribe_0.99.0-rc.2_x64-setup.exe", # with test-updates
  [string] $Setup99 = "$env:RUNNER_TEMP\updater-setups\Scribe_0.99.0_x64-setup.exe",       # with test-updates
  [string] $PubKey = "$env:RUNNER_TEMP\updater-keys\test.key.pub", # the job key's public half
  [string] $ModelDir = "$env:RUNNER_TEMP\parakeet-model",          # for SCRIBE_MODEL_DIR
  # The scribe-mcp.exe each setup carries, as <version>.exe, all different.
  [string] $McpDir = "$env:RUNNER_TEMP\updater-setups\mcp",
  [int] $Port = 47971
)

$ErrorActionPreference = "Stop"
if (-not $env:GITHUB_ACTIONS) { throw "CI only: this script installs and uninstalls Scribe and changes its settings and sign-in entry" }
foreach ($path in $SetupRc, $SetupRc2, $Setup99, $OldSetup, $PubKey, $ModelDir, $McpDir) {
  if (-not (Test-Path -LiteralPath $path)) { throw "Missing: $path" }
}

. (Join-Path $PSScriptRoot "common.ps1")
. (Join-Path $PSScriptRoot "../../../native/installer/assistant.ps1")
$startedLine = 'Scribe \S+ started \(native shell'
$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$marker = Join-Path $stable.Data "updater-test-marker.txt"
$stablePath = "latest/download/latest.json"
$betaPath = "download/beta/latest-beta.json"

$sigRc = Signature $SetupRc
$sigRc2 = Signature $SetupRc2
$sig99 = Signature $Setup99

New-Item -ItemType Directory -Force -Path (Join-Path $Work "files") | Out-Null
Copy-Item $SetupRc (Join-Path $Work "files\rc.exe")
Copy-Item $SetupRc2 (Join-Path $Work "files\rc2.exe")
Copy-Item $Setup99 (Join-Path $Work "files\setup.exe")
$tampered = [System.IO.File]::ReadAllBytes($SetupRc2)
$tampered[[int]($tampered.Length / 2)] = $tampered[[int]($tampered.Length / 2)] -bxor 0x01
[System.IO.File]::WriteAllBytes((Join-Path $Work "files\tampered.exe"), $tampered)

# Each feed base is a pair: what the stable feed names and what the beta feed
# names, as the two are on GitHub at that moment.
function Set-Feeds([string] $scenario, $stableFeed, $betaFeed) {
  Write-Json "$scenario/$stablePath" $stableFeed
  Write-Json "$scenario/$betaPath" $betaFeed
}
$oldStable = Feed "0.98.0" "files/setup.exe" $sig99
Set-Feeds "older" $oldStable (Feed "0.99.0-rc.1" "files/rc.exe" $sigRc)
Set-Feeds "tampered" $oldStable (Feed "0.99.0-rc.2" "files/tampered.exe" $sigRc2)
Set-Feeds "nextbeta" $oldStable (Feed "0.99.0-rc.2" "files/rc2.exe" $sigRc2)
Set-Feeds "final" (Feed "0.99.0" "files/setup.exe" $sig99) (Feed "0.99.0-rc.1" "files/rc.exe" $sigRc)

# A fresh 0.99.0-rc.1 (the setup refuses to go back a version, so whatever
# is there is uninstalled first), with these settings.
function Install-Rc1([hashtable] $settings) {
  Uninstall-Nsis $stable
  foreach ($file in "start-count", "safe-mode-tried.txt", "update-last-install.json") {
    Remove-Item (Join-Path $stable.Cache $file) -ErrorAction SilentlyContinue
  }
  foreach ($folder in Update-Folders) { Remove-Item $folder.FullName -Recurse -Force -ErrorAction SilentlyContinue }
  Install-Nsis $SetupRc "0.99.0-rc.1"
  Set-Settings $stable $settings
  Set-Content $marker "kept across the update" -Encoding utf8
}

function Installed-Entries {
  @(Get-ChildItem "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall" | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object { $_.DisplayName -eq "Scribe" })
}

# Checks that $from (rc.1 unless given) became $to by itself: the new copy logs
# the install, runs alone and as the installed copy, and answers with its
# version.
function Check-Updated([string] $name, [string] $to, [long] $offset, [string] $tail = "", [string] $from = "0.99.0-rc.1") {
  $pattern = "Update installed \(native\): $([regex]::Escape($from)) to $([regex]::Escape($to))$tail`$"
  $installed = Wait-Line $stable.Log $offset $pattern 300
  $summary.Add("| $name | ``$installed`` |")
  Check "$name`: $to started and logs the install" ($null -ne $installed)
  $version = Wait-StatusVersion $to
  Check "$name`: status.json reports $to" ($version -eq $to) "(was '$version')"
  $log = Read-Log $stable.Log $offset
  $at = $log.LastIndexOf("Scribe $to started (native shell")
  Check "$name`: it is the installed copy, on the user's folders" ($at -ge 0 -and $log.IndexOf("This is the installed copy", $at) -ge 0)
  Check "$name`: the start is healthy" ($null -ne (Wait-Line $stable.Log $offset 'Scribe started cleanly; the start counter is reset' 60))
  $running = Scribe-Processes
  Check "$name`: one Scribe runs, from the same folder" ($running.Count -eq 1 -and $running[0].ExecutablePath -ieq $stable.Exe) "($($running.ExecutablePath -join ', '))"
  $installers = Installers
  Check "$name`: the setup has ended" ($installers.Count -eq 0) "($($installers.Path -join ', '))"
  $entries = Installed-Entries
  Check "$name`: one Installed apps entry, at $to" ($entries.Count -eq 1 -and $entries[0].DisplayVersion -eq $to) "($($entries.DisplayVersion -join ', '))"
  Check "$name`: the user's data is untouched" ((Test-Path $marker) -and ((Get-Content $marker -Raw).Trim() -eq "kept across the update"))
  Check "$name`: nothing panicked" (-not $log.Contains("PANIC")) "($(($log -split "`n" | Where-Object { $_.Contains('PANIC') } | Select-Object -First 1)))"
}

# The assistant's program in the install folder is $version's own.
function Check-Mcp([string] $name, [string] $version) {
  $want = Hash-Of (Join-Path $McpDir "$version.exe")
  $hash = Hash-Of (Join-Path $stable.Folder "scribe-mcp.exe")
  Check "$name`: scribe-mcp.exe is $version's" ($want -ne "missing" -and $hash -eq $want) "(is $hash, $version has $want)"
}

# ---- Refused ------------------------------------------------------------------
function Test-Refused {
  Write-Host "Scenario: a changed byte is refused"
  Install-Rc1 @{ betaUpdates = $true; autoUpdateCheckEnabled = $true; autoInstallUpdates = $true }
  $versionBefore = Version-Of $stable.Exe
  $offset = Log-Length $stable.Log
  $process = Start-App $stable.Exe "$base/tampered"
  $refused = Wait-Line $stable.Log $offset 'Update install \(native\): 0\.99\.0-rc\.2 refused: (.*); not installing it'
  $summary.Add("| a changed byte | ``$refused`` |")
  Check "refused: the signature does not match" ($refused -match 'the signature does not match') "(was '$refused')"
  Check-Unchanged "refused" $process $stable.Exe $versionBefore
}

# ---- Beta to beta, started at sign-in, with a model loaded ----------------------
function Test-BetaToBeta {
  Write-Host "Scenario: 0.99.0-rc.1 installs 0.99.0-rc.2 with a speech model loaded"
  Install-Rc1 @{ betaUpdates = $true; autoUpdateCheckEnabled = $true; autoInstallUpdates = $true; selectedModelId = "parakeet-tdt-0.6b-v3"; keepParakeetLoaded = $true }
  New-Item -Path $runKey -Force | Out-Null
  $runBefore = "`"$($stable.Exe)`" --minimized"
  Set-ItemProperty -LiteralPath $runKey -Name "Scribe" -Value $runBefore
  $flag = Join-Path $Work "busy-go"
  Remove-Item $flag, (Join-Path $Work "requests.log") -ErrorAction SilentlyContinue
  $offset = Log-Length $stable.Log
  # The feed waits for the flag, so the update arrives with the model loaded.
  $process = Start-App $stable.Exe "$base/wait/busy-go/nextbeta" @{ SCRIBE_MODEL_DIR = $ModelDir; SCRIBE_TEST_UPDATE_STALL_SECS = "600" } @("--minimized")
  $engine = Wait-Engine $process.Id 180
  Check "beta to beta: Parakeet is loaded from the install folder" ($null -ne $engine -and $engine.ExecutablePath -like "$($stable.Folder)\*") "($(Describe-Engine $engine $process.Id 180))"
  Check "beta to beta: the model finished loading" ($null -ne (Wait-Line $stable.Log $offset 'Loaded parakeet-tdt-0\.6b-v3 in' 180))
  Set-Content $flag "go" -Encoding ascii
  $starting = Wait-Line $stable.Log $offset 'Update install \(native\): starting the 0\.99\.0-rc\.2 setup: "[^"\\/]+"\s*$'
  Check "beta to beta: the setup starts, named without a path" ($null -ne $starting)
  $exited = $process.WaitForExit(60000)
  Check "beta to beta: 0.99.0-rc.1 exits with 0" ($exited -and $process.ExitCode -eq 0) "(exited: $exited, code: $(if ($exited) { $process.ExitCode }))"
  Check-Updated "beta to beta" "0.99.0-rc.2" $offset
  $log = Read-Log $stable.Log $offset
  $stopped = $log.IndexOf("Stopped the speech engine process")
  $setup = $log.IndexOf("Update install (native): starting the 0.99.0-rc.2 setup")
  Check "beta to beta: the engine stopped before the setup started" ($stopped -ge 0 -and $setup -gt $stopped) "(stopped at $stopped, setup at $setup)"
  if ($engine) { Check "beta to beta: 0.99.0-rc.1's engine is gone" ($null -eq (Get-Process -Id $engine.ProcessId -ErrorAction SilentlyContinue)) }
  $relaunched = Scribe-Processes | Select-Object -First 1
  Check "beta to beta: started again with the sign-in argument, out of sight" ($relaunched.CommandLine -like "*--minimized*" -and $log.LastIndexOf("the window stays hidden") -gt $setup) "(command line: $($relaunched.CommandLine))"
  Check "beta to beta: the sign-in entry is unchanged" ((Get-ItemProperty -LiteralPath $runKey).Scribe -eq $runBefore) "(was '$((Get-ItemProperty -LiteralPath $runKey).Scribe)')"
  $next = if ($relaunched) { Wait-Engine $relaunched.ProcessId 120 }
  Check "beta to beta: 0.99.0-rc.2 loads its own engine" ($null -ne $next -and $next.ExecutablePath -like "$($stable.Folder)\*") "($(Describe-Engine $next $relaunched.ProcessId 120))"
  Check "beta to beta: then it is up to date" ($null -ne (Wait-Line $stable.Log $offset 'Update check \(native\): up to date \(0\.99\.0-rc\.2; the feed names' 120))
  Remove-ItemProperty -LiteralPath $runKey -Name "Scribe" -ErrorAction SilentlyContinue
}

# ---- Beta to final, with the window open ------------------------------------------
function Test-BetaToFinal {
  Write-Host "Scenario: 0.99.0-rc.1 installs the final 0.99.0 with its window open"
  Install-Rc1 @{ betaUpdates = $true; autoUpdateCheckEnabled = $true; autoInstallUpdates = $true; selectedModelId = "base.en" }
  $offset = Log-Length $stable.Log
  $process = Start-App $stable.Exe "$base/final"
  $exited = $process.WaitForExit(180000)
  Check "beta to final: 0.99.0-rc.1 exits with 0" ($exited -and $process.ExitCode -eq 0) "(exited: $exited, code: $(if ($exited) { $process.ExitCode }))"
  Check-Updated "beta to final" "0.99.0" $offset
}

# ---- Repair --------------------------------------------------------------------------
function Test-Repair {
  Write-Host "Scenario: 0.99.0-rc.1 fails to start twice and is repaired by 0.99.0-rc.2"
  Install-Rc1 @{ betaUpdates = $false; autoUpdateCheckEnabled = $false; autoInstallUpdates = $false }
  Remove-Item (Join-Path $stable.Cache "start-count") -ErrorAction SilentlyContinue
  $offset = Log-Length $stable.Log
  $crash = @{ SCRIBE_TEST_UPDATE_FAIL_STARTS = "2@0.99.0-rc.1" }
  foreach ($attempt in 1, 2) {
    $process = Start-App $stable.Exe "$base/nextbeta" $crash -KeepStartCount
    $exited = $process.WaitForExit(120000)
    Check "repair: start $attempt crashes" ($exited -and $process.ExitCode -eq 101) "(exited: $exited, code: $(if ($exited) { $process.ExitCode }))"
  }
  $third = Start-App $stable.Exe "$base/nextbeta" $crash -KeepStartCount
  Check "repair: the third start runs safe mode" ($null -ne (Wait-Line $stable.Log $offset 'Safe mode: the last 2 starts of Scribe 0\.99\.0-rc\.1 failed' 60))
  Check "repair: safe mode starts the 0.99.0-rc.2 setup, named without a path" ($null -ne (Wait-Line $stable.Log $offset 'Safe mode: starting the 0\.99\.0-rc\.2 setup: "[^"\\/]+"\s*$' 120))
  Check "repair: the user is told (a notification)" ($null -ne (Wait-Line $stable.Log $offset 'Showed the "Scribe is updating to fix a problem" notification' 30))
  $exited = $third.WaitForExit(120000)
  Check "repair: the third start exits with 0 for the setup" ($exited -and $third.ExitCode -eq 0) "(exited: $exited, code: $(if ($exited) { $third.ExitCode }))"
  Check-Updated "repair" "0.99.0-rc.2" $offset ", in safe mode"
}

# ---- An assistant keeps its program open --------------------------------------------
# Two updates in a row by Scribe's own updater, which must not notice.
function Test-Assistant {
  Write-Host "Scenario: 0.99.0-rc.1 to 0.99.0-rc.2 to 0.99.0 while assistants keep scribe-mcp.exe open"
  Install-Rc1 @{ betaUpdates = $true; autoUpdateCheckEnabled = $true; autoInstallUpdates = $true; selectedModelId = "base.en" }
  $mcp = Join-Path $stable.Folder "scribe-mcp.exe"
  Check-Mcp "assistant, a fresh install" "0.99.0-rc.1"
  $first = Open-Assistant $mcp
  Check "assistant: 0.99.0-rc.1's program answers initialize" (Test-Greeted $first)
  $offset = Log-Length $stable.Log
  $process = Start-App $stable.Exe "$base/nextbeta"
  $exited = $process.WaitForExit(180000)
  Check "assistant, the first update: 0.99.0-rc.1 exits with 0" ($exited -and $process.ExitCode -eq 0) "(exited: $exited, code: $(if ($exited) { $process.ExitCode }))"
  Check-Updated "assistant, the first update" "0.99.0-rc.2" $offset
  Check-Mcp "assistant, the first update" "0.99.0-rc.2"
  Check "assistant, the first update: 0.99.0-rc.1's program still answers" (Test-Open $first)
  Check "assistant, the first update: it has the old name" ((Assistant-Files $stable.Folder) -eq (Join-Names "scribe-mcp.exe", "scribe-mcp-old.exe")) "(there: $(Assistant-Files $stable.Folder))"
  $second = Open-Assistant $mcp
  Check "assistant: 0.99.0-rc.2's program answers initialize" (Test-Greeted $second)
  Stop-Scribe

  $offset = Log-Length $stable.Log
  $process = Start-App $stable.Exe "$base/final"
  $exited = $process.WaitForExit(180000)
  Check "assistant, the second update: 0.99.0-rc.2 exits with 0" ($exited -and $process.ExitCode -eq 0) "(exited: $exited, code: $(if ($exited) { $process.ExitCode }))"
  Check-Updated "assistant, the second update" "0.99.0" $offset "" "0.99.0-rc.2"
  Check-Mcp "assistant, the second update" "0.99.0"
  Check "assistant, the second update: 0.99.0-rc.1's program still answers" (Test-Open $first)
  Check "assistant, the second update: 0.99.0-rc.2's program still answers" (Test-Open $second)
  Check "assistant, the second update: each has its own old name" ((Assistant-Files $stable.Folder) -eq (Join-Names "scribe-mcp.exe", "scribe-mcp-old.exe", "scribe-mcp-old-2.exe")) "(there: $(Assistant-Files $stable.Folder))"
  $third = Open-Assistant $mcp
  Check "assistant: 0.99.0's program answers initialize" (Test-Greeted $third)
  Stop-Scribe

  # Not Uninstall-Nsis: that empties the folder itself afterwards.
  $result = Invoke-Limited (Join-Path $stable.Folder "uninstall.exe") "/S _?=$($stable.Folder)" -folders $stable.Folder
  Check "assistant: the uninstall exits with 0 and leaves nothing running" $result.Ok $result.Detail
  Check "assistant: the uninstall leaves none of the programs" ((Assistant-Files $stable.Folder) -eq "") "(left: $(Assistant-Files $stable.Folder))"
  foreach ($assistant in $first, $second, $third) {
    Check "assistant: the uninstall ended the one with pid $($assistant.Process.Id)" ($assistant.Process.WaitForExit(5000))
  }
  Remove-Item $stable.Folder -Recurse -Force -ErrorAction SilentlyContinue
  $summary.Add("| assistant | two updates and an uninstall with scribe-mcp.exe open |")
}

# ---- Another program holds Scribe's files ---------------------------------------------
# Holds a file as a virus scanner does: others may read it, nobody may write,
# rename or delete it. It is opened through this machine's own file share, so
# Windows itself holds it: the setup ends an ordinary program that has
# Scribe.exe open, and no scanner lets it do that.
# With $share "ReadWrite, Delete" others may do all of that too.
function Open-Hold([string] $path, [string] $share = "Read") {
  [IO.File]::Open("\\localhost\$($path.Substring(0, 1))`$$($path.Substring(2))", "Open", "Read", $share)
}

# The note a setup that failed leaves behind (.onInstFailed in hooks.nsh).
function Setup-Note {
  $file = Join-Path $env:TEMP "scribe-setup-failed.txt"
  if (Test-Path -LiteralPath $file) { (Get-Content -LiteralPath $file) -join " | " } else { "none" }
}

# Every file in the install folder with its hash.
function Program-Print {
  @(Get-ChildItem -LiteralPath $stable.Folder -Recurse -File | Sort-Object FullName | ForEach-Object { "$($_.FullName.Substring($stable.Folder.Length + 1)) $(Hash-Of $_.FullName)" })
}

# Nothing of a failed update is left: every file is as in $before, and
# Installed apps still has $version.
function Check-Kept([string] $name, [string[]] $before, [string] $version) {
  $changed = @(Compare-Object $before @(Program-Print) | ForEach-Object { "$($_.SideIndicator) $($_.InputObject)" })
  Check "$name`: every file is still $version's, and no other is there" ($changed.Count -eq 0) "($($changed -join ' | '))"
  $entries = Installed-Entries
  Check "$name`: Installed apps still has $version" ($entries.Count -eq 1 -and $entries[0].DisplayVersion -eq $version) "($($entries.DisplayVersion -join ', '))"
}

# The setup run by itself, silently, over what is there.
function Check-Setup([string] $name, [string] $setup, [int] $code) {
  $since = Get-Date
  $result = Invoke-Limited $setup "/S /UPDATE" -folders $stable.Folder
  Write-Host "        the setup took $([math]::Round(((Get-Date) - $since).TotalSeconds, 1)) s"
  if ($result.ExitCode -ne 0) { Write-Host "        the setup's note: $(Setup-Note)" }
  Check "$name`: the setup's exit code is $code" ($result.ExitCode -eq $code) $result.Detail
}

function Check-NoneAside([string] $name) {
  $aside = @(Get-ChildItem -LiteralPath $stable.Folder -Recurse -File -Filter "*.scribe-old" | ForEach-Object Name)
  Check "$name`: no old file is left beside the new ones" ($aside.Count -eq 0) "($($aside -join ', '))"
}

function Test-HeldFiles {
  Write-Host "Scenario: another program holds Scribe's files during an update"
  $settings = @{ betaUpdates = $true; autoUpdateCheckEnabled = $true; autoInstallUpdates = $true; selectedModelId = "base.en" }

  # Open in an ordinary program, which lets it be renamed: the program is left
  # alone. (The setup used to close it.)
  Install-Rc1 $settings
  $reader = Start-Process "powershell.exe" -PassThru -WindowStyle Hidden -ArgumentList "-NoProfile", "-Command", "`$f = [IO.File]::Open('$($stable.Exe)', 'Open', 'Read', 'ReadWrite, Delete'); Set-Content '$env:RUNNER_TEMP\reader.txt' ready; Start-Sleep 600"
  $reading = [datetime]::UtcNow.AddSeconds(60)
  while (-not (Test-Path "$env:RUNNER_TEMP\reader.txt") -and [datetime]::UtcNow -lt $reading) { Start-Sleep -Milliseconds 200 }
  Check "open in a program: it has Scribe.exe open" (Test-Path "$env:RUNNER_TEMP\reader.txt")
  try {
    Check-Setup "open in a program" $SetupRc2 0
    Check "open in a program: it still runs" (-not $reader.HasExited)
    Check-Mcp "open in a program" "0.99.0-rc.2"
  } finally {
    if (-not $reader.HasExited) { $reader.Kill() }
  }
  Check-NoneAside "open in a program"

  # Open in Windows itself, which no setup can close: the update goes on at
  # once. (The setup used to end here with exit code 2.)
  Install-Rc1 $settings
  $offset = Log-Length $stable.Log
  $hold = Open-Hold $stable.Exe "ReadWrite, Delete"
  try {
    $process = Start-App $stable.Exe "$base/nextbeta"
    $exited = $process.WaitForExit(180000)
    Check "open but free: 0.99.0-rc.1 exits with 0" ($exited -and $process.ExitCode -eq 0) "(exited: $exited, code: $(if ($exited) { $process.ExitCode }))"
    Check-Updated "open but free" "0.99.0-rc.2" $offset
    Check-Mcp "open but free" "0.99.0-rc.2"
  } finally { $hold.Dispose() }
  Check-NoneAside "open but free"

  # Let go of while the setup waits.
  Install-Rc1 $settings
  $before = Program-Print
  $offset = Log-Length $stable.Log
  $hold = Open-Hold $stable.Exe
  try {
    $process = Start-App $stable.Exe "$base/nextbeta"
    $exited = $process.WaitForExit(180000)
    Check "held for a moment: 0.99.0-rc.1 exits with 0" ($exited -and $process.ExitCode -eq 0) "(exited: $exited, code: $(if ($exited) { $process.ExitCode }))"
    Start-Sleep -Seconds 8
    Check "held for a moment: 8 s later the setup still waits" ((Installers).Count -gt 0)
    Check-Kept "held for a moment, while the setup waits" $before "0.99.0-rc.1"
  } finally { $hold.Dispose() }
  Check-Updated "held for a moment" "0.99.0-rc.2" $offset
  Check-Mcp "held for a moment" "0.99.0-rc.2"
  Check-NoneAside "held for a moment"

  # Held for longer than the setup waits: Scribe is what it was, runs again
  # and says so.
  Install-Rc1 $settings
  $before = Program-Print
  $offset = Log-Length $stable.Log
  $hold = Open-Hold $stable.Exe
  try {
    $process = Start-App $stable.Exe "$base/nextbeta"
    $exited = $process.WaitForExit(180000)
    $since = Get-Date
    Check "held for long: 0.99.0-rc.1 exits with 0" ($exited -and $process.ExitCode -eq 0) "(exited: $exited, code: $(if ($exited) { $process.ExitCode }))"
    $line = Wait-Line $stable.Log $offset 'Update install \(native\) of 0\.99\.0-rc\.2 did not finish; this copy is still 0\.99\.0-rc\.1' 120
    $seconds = [int]((Get-Date) - $since).TotalSeconds
    $summary.Add("| held for long | ``$line`` after $seconds s |")
    Check "held for long: 0.99.0-rc.1 is started again and says the update did not finish" ($null -ne $line)
    Check "held for long: that was after about 30 s" ($seconds -ge 28 -and $seconds -le 75) "($seconds s)"
    Check "held for long: it does not install that version by itself again" ($null -ne (Wait-Line $stable.Log $offset 'not installing 0\.99\.0-rc\.2 automatically again: .* it can be installed from General' 60))
    # Logged just after the line above. Before the update it was shown as
    # well, so waiting for the line alone would find that one.
    $told = '(?s)did not finish; this copy is still.*Showed the "Scribe update available" notification'
    $deadline = (Get-Date).AddSeconds(30)
    while ((Read-Log $stable.Log $offset) -notmatch $told -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 500 }
    Check "held for long: the user is told that version is there to install" ((Read-Log $stable.Log $offset) -match $told)
    $running = Scribe-Processes
    Check "held for long: one Scribe runs, from the same folder" ($running.Count -eq 1 -and $running[0].ExecutablePath -ieq $stable.Exe) "($($running.ExecutablePath -join ', '))"
    $installers = Installers
    Check "held for long: the setup has ended" ($installers.Count -eq 0) "($($installers.Path -join ', '))"
    Check-Kept "held for long" $before "0.99.0-rc.1"
    Stop-Scribe
    Check-Setup "held for long, the setup by itself" $SetupRc2 2
    $why = Setup-Note
    Check "held for long, the setup by itself: its note names the step and who held the file" ($why -like "*Step: setting the old files aside*held: Scribe.exe*System*") "($why)"
    Check-Kept "held for long, the setup by itself" $before "0.99.0-rc.1"
  } finally { $hold.Dispose() }
  Check-Setup "let go of" $SetupRc2 0
  Check "let go of: Installed apps has 0.99.0-rc.2" ((Installed-Entries).DisplayVersion -eq "0.99.0-rc.2") "(is $((Installed-Entries).DisplayVersion -join ', '))"
  Check "let go of: Scribe.exe is not 0.99.0-rc.1's" (@(Program-Print | Where-Object { $_ -like "Scribe.exe *" -and $_ -notin $before }).Count -eq 1)
  Check-Mcp "let go of" "0.99.0-rc.2"
  Check-NoneAside "let go of"

  # Taken between the setup's look at the files and its writing: the moment a
  # speech library's old file is out of the way, this test puts one of its own
  # there and holds it. By then a part of the new version is written.
  $before = Program-Print
  $taken = Join-Path $stable.Folder "bin\windows\ggml-vulkan.dll"
  $job = Start-ThreadJob -ArgumentList $taken -ScriptBlock {
    param($file)
    $deadline = [datetime]::UtcNow.AddSeconds(60)
    while ([datetime]::UtcNow -lt $deadline) {
      if (-not [IO.File]::Exists($file)) {
        try {
          $stream = [IO.File]::Open($file, "CreateNew", "Write", "Read")
          Start-Sleep -Seconds 12
          $stream.Dispose()
          return "taken"
        } catch { }
      }
      [Threading.Thread]::Sleep(2)
    }
    "never free"
  }
  Check-Setup "taken in between" $Setup99 2
  $outcome = "$(Receive-Job $job -Wait -AutoRemoveJob)"
  Check "taken in between: the test did take the file" ($outcome -eq "taken") "($outcome)"
  Check-Kept "taken in between" $before "0.99.0-rc.2"
  Check-Setup "after that" $Setup99 0
  Check "after that: Installed apps has 0.99.0" ((Installed-Entries).DisplayVersion -eq "0.99.0") "(is $((Installed-Entries).DisplayVersion -join ', '))"
  Check-Mcp "after that" "0.99.0"
  Check-NoneAside "after that"
}

# ---- Going back by hand ------------------------------------------------------------------
# docs/BETA.md, "Going back to the release": the published release reads the
# real feeds here, as a user's copy does.
function Test-GoingBack {
  Write-Host "Scenario: going back to the published $OldVersion"
  Install-Rc1 @{ betaUpdates = $true; autoUpdateCheckEnabled = $true; autoInstallUpdates = $true; theme = "ocean" }
  $offset = Log-Length $stable.Log
  $null = Start-App $stable.Exe "$base/older"
  Check "going back: the beta ran" ($null -ne (Wait-Line $stable.Log $offset 'Update check \(native\): up to date \(0\.99\.0-rc\.1' 120))
  # Step 1: both switches off. Then quit.
  Set-Settings $stable @{ betaUpdates = $false; autoInstallUpdates = $false }
  Clear-TestVariables
  # The release's setup does not go over a newer version by itself.
  $process = Start-Process $OldSetup -ArgumentList "/S" -PassThru
  $ended = $process.WaitForExit(120000)
  if (-not $ended) { Write-Host (Format-ProcessTree (Get-ProcessList) $process.StartTime); Stop-Process -Id $process.Id -Force }
  Check "going back: the older setup ends by itself" $ended "(it still ran after 120 s)"
  Check "going back: the older setup alone leaves the beta in place" ((Installed-Entries).DisplayVersion -eq "0.99.0-rc.1") "(is $((Installed-Entries).DisplayVersion -join ', '))"
  Uninstall-Nsis $stable
  Check "going back: uninstalling keeps the data" ((Test-Path $marker) -and (Test-Path (Join-Path $stable.Data "scribe.sqlite3")))
  Install-Nsis $OldSetup $OldVersion
  foreach ($installsOn in $false, $true) {
    # Once as left by step 1, then with automatic installs on again, which
    # the steps end with: neither start may bring the beta back.
    $name = "going back, automatic installs $(if ($installsOn) { 'on again' } else { 'off' })"
    Set-Settings $stable @{ autoInstallUpdates = $installsOn }
    $offset = Log-Length $stable.Log
    $process = Start-Process $stable.Exe -PassThru
    $line = Wait-Line $stable.Log $offset 'Update check \(native\): (\S+ available|up to date|check failed|skipped)' 120
    $summary.Add("| $name | ``$line`` |")
    Check "$name`: $OldVersion is up to date on the stable feed" ($line -match "up to date \($([regex]::Escape($OldVersion));") "(was '$line')"
    Check-Unchanged $name $process $stable.Exe (Version-Of $stable.Exe)
    Check "$name`: Installed apps has $OldVersion alone" ((Installed-Entries).DisplayVersion -eq $OldVersion) "(is $((Installed-Entries).DisplayVersion -join ', '))"
    Check "$name`: the settings were read, none reset" (-not (Read-Log $stable.Log $offset).Contains("Stored settings could not be read"))
    Stop-Scribe
  }
  $theme = python "$PSScriptRoot\settings.py" (Join-Path $stable.Data "scribe.sqlite3") theme
  Check "going back: a setting changed under the beta is kept" ($theme -eq "ocean") "(was '$theme')"
}

Start-Watchdog $watchdogSeconds $stable.Folder
$server = Start-FeedServer "older/$stablePath"

try {
  Show-Machine
  switch ($Scenario) {
    "refused" { Test-Refused }
    "beta to beta" { Test-BetaToBeta }
    "beta to final" { Test-BetaToFinal }
    "repair" { Test-Repair }
    "assistant" { Test-Assistant }
    "held files" { Test-HeldFiles }
    "going back" { Test-GoingBack }
  }
} finally {
  Stop-Scribe
  Clear-TestVariables
  if ($server -and -not $server.HasExited) { Stop-Process -Id $server.Id -Force }
  if ($env:GITHUB_STEP_SUMMARY) {
    @("## The native app's own updater: $Scenario", "", "| Scenario | Outcome |", "|---|---|") + $summary | Add-Content $env:GITHUB_STEP_SUMMARY
  }
  Show-Machine
  Stop-Watchdog
}

if ($failures.Count -gt 0) {
  throw "$($failures.Count) check(s) failed: $($failures -join '; ')"
}
Write-Host "All checks of the native app's updater passed: $Scenario."
