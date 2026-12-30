# The scenarios of native/installer/bridge.ps1 for scribe-mcp.exe, the program
# assistants start and keep open (docs/ASSISTANT-ACCESS.md). Dot-sourced by it
# and run in its scope, after assistant.ps1.
#
# The setup, in a folder whose path has a space:
#   a fresh install; two updates in a row while the program of each runs; an
#   update after one of them ended; an update with every old name taken by a
#   running one; an update while another program keeps the file from being
#   renamed at all, which fails and changes nothing; an uninstall while two
#   run. A scribe-mcp.exe that runs from another folder must live through all
#   of it. The space also covers the
#   hooks' two older stops: a speech engine that runs during an update, and
#   (the command alone, not through the setup) the old app's WebView2.
# The MSI: an earlier MSI (only native-installer.yml builds one) updated while
#   its program runs and the first old name is taken, then an uninstall while
#   they all run. Exit code 0 each time: 3010 would be a restart of the PC.
#
# Before an update, Scribe.exe and scribe-mcp.exe are replaced by marked copies
# (Write-Marked), so their hashes show whether the setup wrote its own.
#
# CI only, as bridge.ps1. Keep this file ASCII.

$assistantParent = Join-Path $env:SystemDrive "Assistant Apps"
$assistantDir = Join-Path $assistantParent "Scribe"
$elsewhereDir = Join-Path $env:SystemDrive "Assistant Elsewhere"
$oldNames = @("scribe-mcp-old.exe", "scribe-mcp-old-2.exe", "scribe-mcp-old-3.exe", "scribe-mcp-old-4.exe", "scribe-mcp-old-5.exe")
foreach ($dir in $assistantParent, $elsewhereDir) {
  if (Test-Path $dir) { throw "$dir exists on this runner; the scenarios need folders of their own" }
}

# Starts the program at $exe as an assistant would, and checks it greets.
function Open-Checked([string] $exe, [string] $what) {
  $assistant = Open-Assistant $exe
  Check "$what answers initialize as scribe" (Test-Greeted $assistant) "(exited: $($assistant.Process.HasExited))"
  $assistant
}

function Check-Still-Open($assistant, [string] $what) {
  Check "$what is the same process and still answers (pid $($assistant.Process.Id))" (Test-Open $assistant) "(exited: $($assistant.Process.HasExited))"
}

function Check-Ended($assistant, [string] $what) {
  Check "$what was stopped" ($assistant.Process.WaitForExit(5000))
}

# Runs Node under another program's name, for a stop to find or to spare.
function Start-Stand-In([string] $exe, [string] $more = "") {
  New-Item -ItemType Directory -Force (Split-Path $exe) | Out-Null
  Copy-Item (Get-Command node -CommandType Application | Select-Object -First 1).Source $exe -Force
  $process = Start-Process $exe -ArgumentList "-e setInterval(()=>{},1000) -- $more" -PassThru -WindowStyle Hidden
  Start-Sleep -Seconds 1
  Check "$exe runs (pid $($process.Id))" (-not $process.HasExited)
  $process
}

# The WebView2 stop in hooks.nsh, run as the setup runs it but for a folder
# with a space: the setup itself only ever names the runner's own
# %LOCALAPPDATA%, which has none.
function Check-WebView-Stop {
  $line = @(Get-Content (Join-Path $PSScriptRoot "hooks.nsh") | Where-Object { $_ -match 'nsExec::ExecToLog `powershell\.exe (.*\\EBWebView")`' })
  if ($line.Count -ne 1) { throw "Expected one WebView2 stop in hooks.nsh, found $($line.Count)" }
  $null = $line[0] -match 'nsExec::ExecToLog `powershell\.exe (.*)`'
  $folder = Join-Path $assistantParent "Local Data\$identifier\EBWebView"
  $arguments = $Matches[1].Replace('$$', '$').Replace('$LOCALAPPDATA\${BUNDLEID}\EBWebView', $folder)
  if (-not $arguments.EndsWith("`"$folder`"")) { throw "The WebView2 stop does not end with its folder: $arguments" }
  $webViewExe = Join-Path $elsewhereDir "msedgewebview2.exe"
  $old = Start-Stand-In $webViewExe "--user-data-dir=`"$folder`" --type=check"
  $other = Start-Process $webViewExe -ArgumentList "-e setInterval(()=>{},1000) -- --user-data-dir=`"${folder}Keep`" --type=check" -PassThru -WindowStyle Hidden
  $code = Run-Wait "powershell.exe" $arguments 120
  Check "the WebView2 stop ran (exit code 0)" ($code -eq 0) "(was $code)"
  Check "a WebView2 process of a folder with a space was stopped" ($old.WaitForExit(5000))
  Check "one of a folder whose name starts the same still runs" (-not $other.HasExited)
  $old, $other | Stop-Process -Force -ErrorAction SilentlyContinue
}

# Puts an older build's files in the install folder and opens its program.
function Open-Older([string] $folder, [string] $mark) {
  Write-Marked $NativeExe (Join-Path $folder "Scribe.exe") $mark
  Write-Marked $mcpExe (Join-Path $folder "scribe-mcp.exe") $mark
  Open-Checked (Join-Path $folder "scribe-mcp.exe") "the older program ($mark)"
}

function Update-Setup([string] $what, [string] $folder) {
  $since = Get-Date
  $code = Run-Wait $Setup "/S /UPDATE"
  Note "$what took $([int]((Get-Date) - $since).TotalSeconds) s"
  Check "$what`: the setup's exit code is 0" ($code -eq 0) "(was $code)"
  Check "$what`: Scribe.exe is this build's" ((Hash-Of (Join-Path $folder "Scribe.exe")) -eq $nativeHash)
}

function Check-Files([string] $what, [string] $folder, [string[]] $names) {
  $want = Join-Names $names
  $have = Assistant-Files $folder
  Check "$what`: the assistant programs there are $want" ($have -eq $want) "(found: $have)"
  $hash = Hash-Of (Join-Path $folder "scribe-mcp.exe")
  Check "$what`: scribe-mcp.exe is this build's" ($hash -eq $mcpHash) "($hash)"
}

function Assistant-Setup-Scenario {
  Scenario "Assistant program: the setup in '$assistantDir', fresh, updated while it runs, uninstalled while it runs"
  Clean-All
  New-Item -ItemType Directory -Force $elsewhereDir | Out-Null
  Copy-Item $mcpExe (Join-Path $elsewhereDir "scribe-mcp.exe")
  $elsewhere = Open-Checked (Join-Path $elsewhereDir "scribe-mcp.exe") "a scribe-mcp.exe in another folder"
  $program = Join-Path $assistantDir "scribe-mcp.exe"

  # A fresh install.
  $code = Run-Wait $Setup "/S /D=$assistantDir"
  Check "a fresh install: the setup's exit code is 0" ($code -eq 0) "(was $code)"
  Check-Files "a fresh install" $assistantDir @("scribe-mcp.exe")
  $fresh = Open-Checked $program "a fresh install: the program"
  Check "a fresh install: the program ends by itself when the assistant leaves" (Close-Assistant $fresh)

  # Two updates in a row, the program of each still open. During the first a
  # speech engine runs from the install folder, and one from another folder.
  $one = Open-Older $assistantDir "one"
  $oneHash = Hash-Of $program
  $engineExe = Join-Path $assistantDir "bin\windows\scribe-parakeet.exe"
  $engine = Start-Stand-In $engineExe
  $otherEngine = Start-Stand-In (Join-Path $elsewhereDir "bin\windows\scribe-parakeet.exe")
  Update-Setup "the first update" $assistantDir
  Check "the first update: the speech engine that ran there was stopped" ($engine.WaitForExit(5000))
  Check "the first update: that engine is this build's" ((Hash-Of $engineExe) -eq (Hash-Of (Join-Path $Staged "resources\bin\windows\scribe-parakeet.exe"))) "($(Hash-Of $engineExe))"
  Check "the first update: an engine of the same name in another folder still runs" (-not $otherEngine.HasExited)
  $otherEngine | Stop-Process -Force -ErrorAction SilentlyContinue
  Check-Files "the first update" $assistantDir @("scribe-mcp.exe", "scribe-mcp-old.exe")
  Check "the first update: the running program has the old name" ((Hash-Of (Join-Path $assistantDir "scribe-mcp-old.exe")) -eq $oneHash)
  Check-Still-Open $one "the first update: the older program"
  $path = (Get-CimInstance Win32_Process -Filter "ProcessId = $($one.Process.Id)").ExecutablePath
  Note "Windows gives the renamed one the path $path"
  $new = Open-Checked $program "the first update: the new program"
  [void](Close-Assistant $new)

  $two = Open-Older $assistantDir "two"
  $twoHash = Hash-Of $program
  Update-Setup "the second update" $assistantDir
  Check-Files "the second update" $assistantDir @("scribe-mcp.exe", "scribe-mcp-old.exe", "scribe-mcp-old-2.exe")
  Check "the second update: each running program has its own old name" ((Hash-Of (Join-Path $assistantDir "scribe-mcp-old.exe")) -eq $oneHash -and (Hash-Of (Join-Path $assistantDir "scribe-mcp-old-2.exe")) -eq $twoHash)
  Check-Still-Open $one "the second update: the first older program"
  Check-Still-Open $two "the second update: the second older program"

  # One assistant leaves; the next update removes its program.
  Check "the first older program ends by itself when its assistant leaves" (Close-Assistant $one)
  Update-Setup "an update after it ended" $assistantDir
  Check-Files "an update after it ended" $assistantDir @("scribe-mcp.exe", "scribe-mcp-old-2.exe")
  Check-Still-Open $two "an update after it ended: the second older program"

  # Every old name taken by a program that runs: they are stopped.
  $many = @($two)
  foreach ($name in $oldNames | Where-Object { $_ -ne "scribe-mcp-old-2.exe" }) {
    Copy-Item $mcpExe (Join-Path $assistantDir $name)
    $many += Open-Checked (Join-Path $assistantDir $name) "$name"
  }
  $many += Open-Older $assistantDir "many"
  Update-Setup "an update with every old name taken" $assistantDir
  Check-Files "an update with every old name taken" $assistantDir @("scribe-mcp.exe")
  foreach ($assistant in $many) { Check-Ended $assistant "an update with every old name taken: pid $($assistant.Process.Id)" }
  Check-Still-Open $elsewhere "an update with every old name taken: the scribe-mcp.exe in another folder"

  # Another program holds the file, so it can be neither renamed nor written:
  # the setup waits, then fails, and the older version stays whole, never a
  # new Scribe with an old program. Once it is let go of, the update works.
  Write-Marked $NativeExe (Join-Path $assistantDir "Scribe.exe") "held"
  Write-Marked $mcpExe $program "held"
  $heldBefore = @(Files-Under $assistantDir | ForEach-Object { "$_ $(Hash-Of (Join-Path $assistantDir $_))" })
  $hold = [IO.File]::Open($program, "Open", "Read", "Read")
  try {
    $since = Get-Date
    $code = Run-Wait $Setup "/S /UPDATE"
    Note "an update while the file is held took $([int]((Get-Date) - $since).TotalSeconds) s"
    Check "an update while the file is held: the setup's exit code is 2" ($code -eq 2) "(was $code)"
  } finally { $hold.Dispose() }
  $changed = @(Compare-Object $heldBefore @(Files-Under $assistantDir | ForEach-Object { "$_ $(Hash-Of (Join-Path $assistantDir $_))" }) | ForEach-Object { "$($_.SideIndicator) $($_.InputObject)" })
  Check "an update while the file is held: every file is the older version's" ($changed.Count -eq 0) "($($changed -join ' | '))"
  Update-Setup "the update once it is let go of" $assistantDir
  Check-Files "the update once it is let go of" $assistantDir @("scribe-mcp.exe")

  # An uninstall while two run, one of them renamed by an update.
  $renamed = Open-Older $assistantDir "renamed"
  Update-Setup "the update before the uninstall" $assistantDir
  Check-Files "the update before the uninstall" $assistantDir @("scribe-mcp.exe", "scribe-mcp-old.exe")
  Check-Still-Open $renamed "the update before the uninstall: the older program"
  $current = Open-Checked $program "the program before the uninstall"
  Uninstall-Nsis $assistantDir
  Check "after the uninstall: '$assistantDir' is gone" (-not (Test-Path -LiteralPath $assistantDir)) "(left: $((Files-Under $assistantDir) -join ', '))"
  Check "after the uninstall: no Scribe entry in Installed apps" ((Installed-Entries).Count -eq 0)
  Check-Ended $renamed "the uninstall: the renamed program"
  Check-Ended $current "the uninstall: the current program"
  Check-Still-Open $elsewhere "the uninstall: the scribe-mcp.exe in another folder"
  [void](Close-Assistant $elsewhere)
  Check-WebView-Stop
  Clean-All
}

# msiexec, silent, with its log among the uploaded ones.
function Run-Msi([string] $arguments, [string] $log) {
  $logs = Join-Path $env:RUNNER_TEMP "logs"
  New-Item -ItemType Directory -Force $logs | Out-Null
  Run-Wait $msiexec "$arguments /qn /norestart /L*V `"$logs\$log.log`""
}

function Assistant-Msi-Scenario([string] $earlierMsi, [string] $earlierMcp) {
  Scenario "Assistant program: an earlier MSI -> native $Version while it runs, uninstalled while it runs"
  Clean-All
  $program = Join-Path $programDir "scribe-mcp.exe"
  $code = Run-Msi "/i `"$earlierMsi`"" "assistant-msi-1-earlier"
  Check "the earlier MSI's exit code is 0" ($code -eq 0) "(was $code)"
  $earlierHash = Hash-Of $earlierMcp
  Check "the earlier MSI's program is installed, and is not this build's" ((Hash-Of $program) -eq $earlierHash -and $earlierHash -ne $mcpHash) "($(Hash-Of $program))"

  $first = Open-Checked $program "the earlier MSI's program"
  Copy-Item $mcpExe (Join-Path $programDir "scribe-mcp-old.exe")
  $older = Open-Checked (Join-Path $programDir "scribe-mcp-old.exe") "one that already has the first old name"
  $code = Run-Msi "/i `"$Msi`"" "assistant-msi-2-update"
  Check "the update: the MSI's exit code is 0, so no restart" ($code -eq 0) "(was $code)"
  $entries = Installed-Entries
  Check "the update: Scribe is version $Version" ($entries.Count -eq 1 -and $entries[0].DisplayVersion -eq $Version) "(was '$($entries.DisplayVersion -join ', ')')"
  Check "the update: Scribe.exe is this build's" ((Hash-Of (Join-Path $programDir "Scribe.exe")) -eq $nativeHash)
  Check-Files "the update" $programDir @("scribe-mcp.exe", "scribe-mcp-old.exe", "scribe-mcp-old-2.exe")
  Check "the update: the running program has the next old name" ((Hash-Of (Join-Path $programDir "scribe-mcp-old-2.exe")) -eq $earlierHash)
  Check-Still-Open $first "the update: the earlier program"
  Check-Still-Open $older "the update: the one with the first old name"

  $current = Open-Checked $program "the update: the new program"
  $entry = (Installed-Entries) | Select-Object -First 1
  if ($entry -and $entry.UninstallString -match '(\{[0-9A-Fa-f-]+\})') {
    $code = Run-Msi "/x $($Matches[1])" "assistant-msi-3-uninstall"
    Check "the uninstall: the MSI's exit code is 0, so no restart" ($code -eq 0) "(was $code)"
  }
  Check "after the uninstall: '$programDir' is gone" (-not (Test-Path -LiteralPath $programDir)) "(left: $((Files-Under $programDir) -join ', '))"
  Check "after the uninstall: no Scribe entry in Installed apps" ((Installed-Entries).Count -eq 0)
  Check-Ended $first "the uninstall: the earlier program"
  Check-Ended $older "the uninstall: the one with the first old name"
  Check-Ended $current "the uninstall: the new program"
  $pending = @((Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager" -Name PendingFileRenameOperations -ErrorAction SilentlyContinue).PendingFileRenameOperations | Where-Object { $_ -like "*scribe-mcp*" })
  Check "nothing of the program waits for a restart of the PC" ($pending.Count -eq 0) "($($pending -join ', '))"
  Clean-All
}
