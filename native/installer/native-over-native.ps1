# The native-over-native scenario of native/installer/bridge.ps1, dot-sourced
# by it and run in its scope, after carry-over.ps1 (whose Co-* helpers and
# invented state it uses).
#
# 1. The newest native release older than this build (chosen by
#    .github/scripts/old-releases.mjs) is installed and started once, so it
#    writes its own data.
# 2. The plan's invented state goes into that data, an invented GitHub
#    sign-in into the credential store, and the release is started on both:
#    it must keep every value.
# 3. This build's setup updates it (/S /UPDATE) and this build is started:
#    the settings, history, replacements, clips, the start-with-Windows entry
#    and the GitHub sign-in must be as the release left them, and the one-time
#    backup of the switch from the Tauri app must not run again.
# 4. Uninstalled, the data stays.
#
# The setup only: Scribe never updates an MSI copy by itself.
#
# CI only, as bridge.ps1. Keep this file ASCII.

# A native Scribe started plainly but told to leave after a while, so its
# whole start and its usual exit run. Returns what it logged.
function Nn-Run([string] $exe, [string] $who, [string] $why) {
  $from = Co-Log-Length
  $process = Start-Process $exe -ArgumentList "--exit-after-ms", "20000" -PassThru
  [void]$process.Handle
  $exited = $process.WaitForExit(90000)
  $code = if ($exited) { $process.ExitCode } else { "still running after 90 s" }
  Check "$who started $why and left through its usual exit with code 0" ($exited -and $process.ExitCode -eq 0) "($code)"
  Stop-All
  $log = Co-Log-Since $from
  Check "$who ran $why as the native shell on $roamingData" ((Start-Line $log) -and (Start-Line $log).Value -like "*data folder $roamingData*") "('$(Start-Line $log)')"
  $panics = @($log -split "`n" | Where-Object { $_.Contains("PANIC") } | Select-Object -First 3)
  Check "$who logged no panic $why" ($panics.Count -eq 0) "($($panics -join ' | '))"
  Check "$who read its settings without resetting any $why" (-not $log.Contains("Stored settings could not be read"))
  $log
}

# What the switch from the Tauri app left: the state files' contents and
# whether there is a backup folder.
function Nn-Switch {
  @(foreach ($name in "native-switch.json", "native-switch.opened") {
      $file = Join-Path $roamingData $name
      "$name $(if (Test-Path -LiteralPath $file) { (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash } else { 'missing' })"
    }) + "before-native $(Test-Path -LiteralPath (Join-Path $roamingData 'before-native'))" -join "; "
}

function Native-Over-Native-Scenario([string] $oldSetup, [string] $oldVersion, [string] $skipped) {
  if ($skipped) {
    # In the results and the job summary; old-releases.mjs made the warning.
    Scenario "SKIPPED: native $Version over the newest native stable release"
    Note "SKIPPED, not passed: $skipped"
  }
  if (-not $oldSetup) { return }
  $old = "native $oldVersion"
  Scenario "Native over native: a user's state in $old -> native $Version"
  Clean-All
  Co-Clean
  New-Item -ItemType Directory -Force $coOut | Out-Null
  $exe = Join-Path $defaultDir "Scribe.exe"

  # 1. The release's own files.
  $code = Run-Wait $oldSetup "/S"
  Check "the $old setup exit code is 0" ($code -eq 0) "(was $code)"
  $entries = Installed-Entries
  Check "Installed apps has $oldVersion" ($entries.Count -eq 1 -and $entries[0].DisplayVersion -eq $oldVersion) "($(@($entries | ForEach-Object { $_.DisplayVersion }) -join ', '))"
  Check "the installed exe is not this build's" ((Test-Path $exe) -and (Get-FileHash $exe -Algorithm SHA256).Hash -ne $nativeHash)
  [void](Nn-Run $exe $old "the first time")

  # 2. The invented state, which the release reads and keeps.
  try {
    [void](Co-Python @("seed", "--plan", $coPlan, "--data", $roamingData))
  } catch {
    Check "the invented state was written in the format of $old" $false "($($_.Exception.Message))"
    Clean-All; Co-Clean
    return
  }
  [CoCred]::Write($coCredPlain, $coCredUser, $coCredSecret)
  [void](Nn-Run $exe $old "on the invented state")
  if ($null -eq (Run-Value)) {
    Note "$old wrote no Run value with Launch at startup on; seeding the one it writes"
    Set-ItemProperty -LiteralPath $runKey -Name "Scribe" -Value "`"$exe`" --minimized"
  }
  $before = Co-Snapshot "4-native-old"
  Co-Results @("expect", "--plan", $coPlan, "--snap", $before, "--label", "$old on the invented state")
  $runBefore = Run-Value
  $approvedBefore = Co-Approved
  $switchBefore = Nn-Switch
  Note "Run value '$runBefore'; StartupApproved $approvedBefore; $switchBefore"

  # 3. The update, then this build on the same data.
  $dataBefore = Data-Print
  $code = Run-Wait $Setup "/S /UPDATE"
  Check "the native $Version setup exit code is 0" ($code -eq 0) "(was $code)"
  Check-NativeInstall $defaultDir @("uninstall.exe")
  Check "the setup left the data folders byte for byte" ((Data-Print) -eq $dataBefore)
  $startLnk = Join-Path $userStartMenu "Scribe\Scribe.lnk"
  Check "the Start menu shortcut points at Scribe" (Same-Path (Shortcut-Target $startLnk) $exe) "('$(Shortcut-Target $startLnk)')"
  [void](Nn-Run $exe "native $Version" "on the data of $old")
  $after = Co-Snapshot "5-native-new"
  Co-Results @("expect", "--plan", $coPlan, "--snap", $after, "--label", "after native $Version ran")
  Co-Results @("compare", "--before", $before, "--after", $after, "--newer", "--label", "native $Version left the data")
  Check "the Run value is unchanged" ((Run-Value) -eq $runBefore) "(was '$(Run-Value)', before '$runBefore')"
  Check "the Run value starts Scribe" (Same-Path (Run-Value-Exe (Run-Value)) $exe)
  Check "the StartupApproved value is unchanged" ((Co-Approved) -eq $approvedBefore) "(was '$(Co-Approved)', before '$approvedBefore')"
  Check "the GitHub sign-in $coCredPlain is unchanged" ([CoCred]::Read($coCredPlain) -eq $coCredSecret)
  Check "the switch's one-time backup did not run again" ((Nn-Switch) -eq $switchBefore) "($(Nn-Switch); before: $switchBefore)"
  Keep-Log

  # 4. (Uninstall-Nsis checks the data stays byte for byte.)
  Uninstall-Nsis $defaultDir
  Check "after uninstall, no Scribe entry in Installed apps" ((Installed-Entries).Count -eq 0)
  Clean-All
  Co-Clean
}
