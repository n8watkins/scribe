# The carry-over scenario of native/installer/bridge.ps1, dot-sourced by it
# and run in its scope (Check, Note, Scenario, Clean-All, Start-Tauri, ...).
#
# 1. The last Tauri release (v0.21.2) is installed and started once, so it writes its
#    own database, settings and replacements.txt, and quit.
# 2. carry_over.py writes the plan's invented state (carry-over-plan.json)
#    into those files in the release's own format, and an invented GitHub
#    sign-in goes into the credential store under the entry the release uses
#    (keyring's "<user>.<service>" target, the service being the plain
#    identifier, crates/scribe-core/src/host.rs credential_service).
# 3. The release is started on that state and quit from its window, and the
#    data must still hold every value: the release read it all (a field it
#    could not read is reset by db.rs's lenient settings load, and shows).
# 4. The native setup updates it (/S /UPDATE); the native app is started as
#    a person starts it and must show every value (carry-over-show.ps1), then
#    quit from its window; the data must be value for value as the release
#    left it, the Run value, StartupApproved value and the sign-in unchanged.
# 5. Rollback (docs/NATIVE-PHASE4.md): the native copy uninstalled (data
#    kept) and the release installed again and started: it must read what the
#    native app left.
#
# Writes to HKCU, the credential store, Program Files and the profile: CI
# only, as bridge.ps1. Keep this file ASCII.

Add-Type @"
using System; using System.ComponentModel; using System.Runtime.InteropServices; using System.Text;
public static class CoCred {
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  struct CREDENTIAL {
    public uint Flags; public uint Type; public string TargetName; public string Comment;
    public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
    public uint CredentialBlobSize; public IntPtr CredentialBlob; public uint Persist;
    public uint AttributeCount; public IntPtr Attributes; public string TargetAlias; public string UserName;
  }
  [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredWriteW(ref CREDENTIAL c, uint flags);
  [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredReadW(string target, uint type, uint flags, out IntPtr c);
  [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredDeleteW(string target, uint type, uint flags);
  [DllImport("advapi32.dll")] static extern void CredFree(IntPtr p);
  // A generic credential as keyring 3 writes one on Windows: the secret as
  // UTF-16, the user name the keyring user.
  public static void Write(string target, string user, string secret) {
    var bytes = Encoding.Unicode.GetBytes(secret);
    var c = new CREDENTIAL(); c.Type = 1; c.TargetName = target; c.UserName = user; c.Persist = 3;
    c.CredentialBlobSize = (uint)bytes.Length; c.CredentialBlob = Marshal.AllocHGlobal(bytes.Length);
    try { Marshal.Copy(bytes, 0, c.CredentialBlob, bytes.Length); if (!CredWriteW(ref c, 0)) throw new Win32Exception(); }
    finally { Marshal.FreeHGlobal(c.CredentialBlob); }
  }
  public static string Read(string target) {
    IntPtr p; if (!CredReadW(target, 1, 0, out p)) return null;
    try {
      var c = (CREDENTIAL)Marshal.PtrToStructure(p, typeof(CREDENTIAL));
      var b = new byte[c.CredentialBlobSize]; Marshal.Copy(c.CredentialBlob, b, 0, b.Length);
      return Encoding.Unicode.GetString(b);
    } finally { CredFree(p); }
  }
  public static bool Delete(string target) { return CredDeleteW(target, 1, 0); }
}
"@

$coPlan = Join-Path $PSScriptRoot "carry-over-plan.json"
$coPy = Join-Path $PSScriptRoot "carry_over.py"
$coShow = Join-Path $PSScriptRoot "carry-over-show.ps1"
$coOut = Join-Path $env:RUNNER_TEMP "carry-over"
# keyring 3 (Windows): target "<user>.<service>", user "github-access-token"
# (github_oauth.rs KEYCHAIN_USER); the release's service is the identifier.
$coCredUser = "github-access-token"
$coCredPlain = "$coCredUser.$identifier"
$coCredNative = "$coCredUser.$identifier.native"
$coCredSecret = '{"invented":"carry-over credential, not a token"}'
$coApprovedKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"

function Co-Python([string[]] $arguments) {
  $lines = & python -I $coPy @arguments 2>&1
  $code = $LASTEXITCODE
  $lines | ForEach-Object { Write-Host "    $_" }
  if ($code -ne 0) { throw "carry_over.py $($arguments[0]) failed ($code): $($lines -join ' | ')" }
  $lines
}

# Each line carry_over.py's expect and compare print becomes a check (or a
# note when "ok" is null).
function Co-Results([string[]] $arguments) {
  foreach ($line in (Co-Python $arguments)) {
    $text = "$line"
    if (-not $text.StartsWith("{")) { continue }
    $r = $text | ConvertFrom-Json
    if ($null -eq $r.ok) { Note "$($r.title)$(if ($r.detail) { ': ' + $r.detail })" }
    else { Check $r.title ([bool]$r.ok) "($($r.detail))" }
  }
}

function Co-Snapshot([string] $name) {
  $file = Join-Path $coOut "$name.json"
  [void](Co-Python @("snapshot", "--data", $roamingData, "--out", $file))
  $file
}

function Co-Approved {
  if (-not (Test-Path -LiteralPath $coApprovedKey)) { return "none" }
  $v = (Get-Item -LiteralPath $coApprovedKey).GetValue("Scribe")
  if ($null -eq $v) { "none" } else { ($v | ForEach-Object { $_.ToString("x2") }) -join "" }
}

function Co-Log-Length {
  $log = Join-Path $localData "logs\Scribe.log"
  if (Test-Path -LiteralPath $log) { (Read-Log $log).Length } else { 0 }
}

# The log written since $from (the shared Scribe.log).
function Co-Log-Since([int] $from) {
  $text = Read-Log (Join-Path $localData "logs\Scribe.log")
  if ($text.Length -lt $from) { return $text }
  $text.Substring($from)
}

# The release started as a person starts it, given time to read everything
# (its window, the engine, the replacements file), then quit from its window:
# the plan turns Minimize to tray off, so closing the window ends it through
# its usual exit. Returns what it logged.
function Co-Run-Tauri([string] $exe, [string] $why) {
  $from = Co-Log-Length
  $process = Start-Process $exe -PassThru
  $ready = Wait-Until { (WebView-Processes).Count -gt 0 } 90
  Check "the Tauri release ($OldTag) started $why" ([bool]$ready)
  Start-Sleep -Seconds 8
  $process.Refresh()
  if ($process.HasExited) {
    Note "the Tauri release exited by itself $why (exit code $($process.ExitCode))"
  } elseif ($process.MainWindowHandle -eq [IntPtr]::Zero) {
    Note "the Tauri release showed no window $why; stopped"
  } elseif ($process.CloseMainWindow() -and $process.WaitForExit(45000)) {
    Note "the Tauri release quit from its window $why (exit code $($process.ExitCode))"
  } else {
    Note "the Tauri release did not quit from its window $why within 45 s; stopped"
  }
  Stop-All
  Co-Log-Since $from
}

function Co-Clean {
  [void][CoCred]::Delete($coCredPlain)
  [void][CoCred]::Delete($coCredNative)
  if (Test-Path -LiteralPath $coApprovedKey) { Remove-ItemProperty -LiteralPath $coApprovedKey -Name "Scribe" -ErrorAction SilentlyContinue }
}

function Carry-Over-Scenario {
  Scenario "Carry-over: a user's state in $OldTag -> native $Version -> $OldTag again"
  Clean-All
  Co-Clean
  New-Item -ItemType Directory -Force $coOut | Out-Null
  $exe = Join-Path $defaultDir "Scribe.exe"

  # 1. The release's own files.
  $code = Run-Wait $OldSetup "/S"
  Check "$OldTag setup exit code is 0" ($code -eq 0) "(was $code)"
  [void](Start-Tauri $exe)
  Start-Sleep -Seconds 5
  Stop-All

  # 2. The invented state, in the release's format.
  try {
    [void](Co-Python @("seed", "--plan", $coPlan, "--data", $roamingData))
  } catch {
    Check "the invented state was written in the release's format" $false "($($_.Exception.Message))"
    Clean-All; Co-Clean
    return
  }
  [CoCred]::Write($coCredPlain, $coCredUser, $coCredSecret)
  Check "an invented GitHub sign-in is in the credential store as $coCredPlain" ([CoCred]::Read($coCredPlain) -eq $coCredSecret)

  # 3. The release reads it.
  $log = Co-Run-Tauri $exe "on the invented state"
  Check "the Tauri release read its settings without resetting any (no 'Stored settings could not be read')" (-not $log.Contains("Stored settings could not be read")) "($((@($log -split "`n" | Where-Object { $_ -match 'could not be read' }) | Select-Object -First 2) -join ' | '))"
  if ($null -eq (Run-Value)) {
    Note "the Tauri release wrote no Run value with Launch at startup on; seeding the one it writes (as the other scenarios)"
    Set-ItemProperty -LiteralPath $runKey -Name "Scribe" -Value "`"$exe`" --minimized"
  } else {
    Note "the Tauri release's Run value: $(Run-Value)"
  }
  Note "StartupApproved\Run Scribe before the update: $(Co-Approved)"
  $tauri = Co-Snapshot "1-tauri"
  Co-Results @("expect", "--plan", $coPlan, "--snap", $tauri, "--label", "$OldTag on the invented state")
  $runBefore = Run-Value
  $approvedBefore = Co-Approved

  # 4. The native update, and the native app on the user's state.
  $code = Run-Wait $Setup "/S /UPDATE"
  Check "native setup exit code is 0" ($code -eq 0) "(was $code)"
  Check "Scribe.exe is the native build" ((Test-Path $exe) -and (Get-FileHash $exe -Algorithm SHA256).Hash -eq $nativeHash)
  Check "the WebView2 data folder (the theme cache 'scribe.theme' in its localStorage) is gone" (-not (Test-Path $webView))
  $from = Co-Log-Length
  $showOut = Join-Path $coOut "show"
  $shell = Join-Path $env:SystemRoot "System32\WindowsPowerShell\v1.0\powershell.exe"
  & $shell -NoProfile -ExecutionPolicy Bypass -File $coShow -Exe $exe -Plan $coPlan -Out $showOut 2>&1 | ForEach-Object { Write-Host "    $_" }
  $reportFile = Join-Path $showOut "report.json"
  if (Test-Path $reportFile) {
    $shown = Get-Content -Raw $reportFile | ConvertFrom-Json
    foreach ($c in $shown.checks) { Check "native window: $($c.title)" ($c.result -eq "pass") "($($c.evidence))" }
    foreach ($n in $shown.notes) { Note "native window: $n" }
  } else {
    Check "the native window run wrote its report" $false "(no $reportFile)"
  }
  Stop-All
  $nativeLog = Co-Log-Since $from
  $line = Start-Line $nativeLog
  Check "the native app ran on the user's data folder $roamingData" ($line -and $line.Value -like "*data folder $roamingData*") "('$line')"
  $panics = @($nativeLog -split "`n" | Where-Object { $_.Contains("PANIC") } | Select-Object -First 3)
  Check "the native app's log has no panic" ($panics.Count -eq 0) "($($panics -join ' | '))"
  Check "the native app read its settings without resetting any" (-not $nativeLog.Contains("Stored settings could not be read"))
  # Started plainly, it is the installed copy (native/src/this_copy.rs): the
  # hotkeys (held, carry-over-show.ps1 checks with Windows), the updater and
  # notifications under the identifier, with no flag.
  $said = [regex]::Match($nativeLog, 'This is [^\r\n]*').Value.Trim()
  Check "the native app says it is the installed copy: hotkeys on, updates on, notifications as $identifier" ($said -eq "This is the installed copy: global hotkeys on, updates on, notifications as $identifier") "('$said')"
  Check "the native app logged no hotkeys-off or updates-off line" (-not ($nativeLog.Contains("Global hotkeys are off in this copy") -or $nativeLog.Contains("Update checks at launch are off in this copy")))
  Check-Toast-Identity $userStartMenu
  Keep-Log
  # Its first start backed up the release's data once, before writing
  # anything: the database, readable and value for value the release's, and
  # replacements.txt (crates/scribe-core/src/before_native.rs).
  Co-Results @("backup", "--data", $roamingData, "--before", $tauri, "--label", "the native app's one-time backup")

  $native = Co-Snapshot "2-native"
  Co-Results @("expect", "--plan", $coPlan, "--snap", $native, "--label", "after the native app ran")
  # The native app may add to the database (a migration): a note, not a fault.
  Co-Results @("compare", "--before", $tauri, "--after", $native, "--newer", "--label", "the native app left the data")
  Check "the Run value is unchanged" ((Run-Value) -eq $runBefore) "(was '$(Run-Value)', before '$runBefore')"
  Check "the StartupApproved value is unchanged" ((Co-Approved) -eq $approvedBefore) "(was '$(Co-Approved)', before '$approvedBefore')"
  Check "the GitHub sign-in $coCredPlain is unchanged" ([CoCred]::Read($coCredPlain) -eq $coCredSecret)
  Check "no test copy's entry $coCredNative was made" ($null -eq [CoCred]::Read($coCredNative))

  # 5. Rollback: the release over the data the native app left.
  Uninstall-Nsis $defaultDir
  $code = Run-Wait $OldSetup "/S"
  Check "$OldTag setup exit code is 0 (going back)" ($code -eq 0) "(was $code)"
  $log = Co-Run-Tauri $exe "again, on the data the native app left"
  Check "going back: the release read its settings without resetting any" (-not $log.Contains("Stored settings could not be read"))
  # It opens a database a newer Scribe upgraded as it is; the checks below say
  # whether it still reads everything and changes nothing.
  if ($log.Contains("is newer than this build")) { Note "going back: the native app had upgraded the database schema" }
  $back = Co-Snapshot "3-back"
  Co-Results @("expect", "--plan", $coPlan, "--snap", $back, "--label", "going back to $OldTag")
  Co-Results @("compare", "--before", $native, "--after", $back, "--label", "going back, $OldTag left the data")
  Check "going back: the GitHub sign-in is still there" ([CoCred]::Read($coCredPlain) -eq $coCredSecret)

  Copy-Item (Join-Path $localData "logs\Scribe.log") (Join-Path $coOut "Scribe.log") -ErrorAction SilentlyContinue
  Clean-All
  Co-Clean
}
