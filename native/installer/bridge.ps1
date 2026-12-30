# The native installer over the last Tauri release (v0.21.2, pinned in
# .github/scripts/old-releases.mjs) and over the newest native one, on a
# throwaway GitHub runner (.github/workflows/native-installer.yml). The real
# app, not the bundle bridge spike's stub: the published Tauri Scribe is
# installed and started (so it makes its real data and its WebView2 folder),
# then the native setup or MSI updates it the way the updater plugin runs an
# update, and the native exe (a plain release build: the copy the installer
# put in place, run plainly, is the installed copy, native/src/this_copy.rs)
# must start from the install folder on the real data, answer on its
# dictation-state interface, and be Scribe: the global hotkeys held, the
# updater on, notifications sent as the identifier the Start menu shortcut
# carries, and the release's data backed up once in before-native
# (Check-Is-Scribe).
#
# Scenarios:
#   reference      today's footprint: the Tauri release installed, started,
#                  uninstalled; what its uninstall leaves is what the native
#                  uninstall must leave.
#   carry-over     a user's own state (native/installer/carry-over-plan.json)
#                  in the release, the native update, the native app showing
#                  every value and leaving the data as it found it, and the
#                  release again over what it left (carry-over.ps1).
#   native         the same state in the newest native release older than
#                  this build, updated by this build's setup
#                  (native-over-native.ps1). Said to be skipped when there
#                  is no such release.
#   nsis-closed    the app closed before the update (/S /UPDATE, no /R so
#                  the data folders can be compared byte for byte before the
#                  exe opens them), then started as sign-in does (--minimized)
#                  and asked to exit (--exit-after-ms): it must leave cleanly.
#   nsis-running   the Tauri app and its WebView2 still running when the
#                  setup starts (/S /UPDATE /R /ARGS): the setup stops them,
#                  the WebView data folder still goes.
#   shared folder  the release installed with /D= into a folder another tool
#                  also uses (C:\SharedApps, its files in bin\ and bin\windows\ and
#                  its program running from bin\), updated by the native
#                  setup and uninstalled: the other tool's files and process
#                  must outlive both.
#   assistant      scribe-mcp.exe, the program assistants keep open, during
#                  updates and an uninstall (assistant-scenarios.ps1). Its
#                  MSI half needs an earlier MSI (-EarlierMsi).
#   msi            the release's MSI upgraded by the native MSI as the plugin
#                  runs one (AUTOLAUNCHAPP, LAUNCHAPPARGS).
#
# The helpers (Check, Installed-Entries, Run-Value, Shortcut-Target, ...) are
# in common.ps1 beside this file, from the bundle bridge spike
# (docs/BUNDLE-BRIDGE.md).
# Writes to HKCU, HKLM, Program Files and the user profile: CI only.
# Keep this file ASCII.
param(
  [Parameter(Mandatory)] [string] $Setup,
  # The native MSI: required unless -NoMsi says the build has none.
  [string] $Msi = "",
  # A build without a native MSI (a beta builds the setup only): the MSI
  # scenario is skipped. Said explicitly, so an empty -Msi never skips it.
  [switch] $NoMsi,
  # The native exe the setup carries, to recognise it once installed.
  [Parameter(Mandatory)] [string] $NativeExe,
  [Parameter(Mandatory)] [string] $OldSetup,
  [Parameter(Mandatory)] [string] $OldMsi,
  [Parameter(Mandatory)] [string] $OldTag,
  # The native release to install over (old-releases.mjs): its setup and
  # version, and why a stable one was not checked. One of -NativeOldSetup
  # and -NativeOldSkipped is required, so a missing input never passes.
  [string] $NativeOldSetup = "",
  [string] $NativeOldVersion = "",
  [string] $NativeOldSkipped = "",
  [Parameter(Mandatory)] [string] $Version,
  [Parameter(Mandatory)] [string] $ResultsPath,
  # The staged bundle folder (native/installer/stage.ps1): what the native
  # build ships under resources\.
  [Parameter(Mandatory)] [string] $Staged,
  # An MSI of an earlier version that has scribe-mcp.exe too, and the
  # scribe-mcp.exe it carries. Without them the results say that case was
  # not run.
  [string] $EarlierMsi = "",
  [string] $EarlierMcp = ""
)

if ($env:GITHUB_ACTIONS -ne "true" -or $env:RUNNER_ENVIRONMENT -ne "github-hosted") { throw "GitHub-hosted runner only: this script installs and uninstalls Scribe, deletes its data and edits the hosts file" }
if ($NoMsi -and $Msi) { throw "-Msi and -NoMsi together: give one" }
if (-not $NativeOldSetup -and -not $NativeOldSkipped) { throw "No native release to install over: give -NativeOldSetup, or -NativeOldSkipped with the reason" }
if ([bool]$NativeOldSetup -ne [bool]$NativeOldVersion) { throw "-NativeOldSetup and -NativeOldVersion go together" }
if (-not $NoMsi -and -not $Msi) { throw "No native MSI: give -Msi, or -NoMsi for a build that has none (a beta)" }
if ([bool]$EarlierMsi -ne [bool]$EarlierMcp) { throw "-EarlierMsi and -EarlierMcp go together" }
. (Join-Path $PSScriptRoot "common.ps1")
. (Join-Path $PSScriptRoot "assistant.ps1")

$identifier = "com.natkins.scribe"
$localData = Join-Path $env:LOCALAPPDATA $identifier
$roamingData = Join-Path $env:APPDATA $identifier
# Where Tauri 2 points WebView2 on Windows: the app's local data folder.
$webView = Join-Path $localData "EBWebView"
$control = Join-Path $env:USERPROFILE ".scribe\control.json"
$msiexec = Join-Path $env:SYSTEMROOT "System32\msiexec.exe"
$programDir = Join-Path $env:ProgramFiles "Scribe"
# A folder Scribe shares with another tool (typed on the folder page or
# passed with /D=, so no \Scribe is added), and that tool's files.
$sharedDir = Join-Path $env:SystemDrive "SharedApps"
if (Test-Path $sharedDir) { throw "$sharedDir exists on this runner; the scenario needs a folder of its own" }
$sharedTool = Join-Path $sharedDir "bin\other-tool.exe"
$sharedFiles = @("bin\other-tool.exe", "bin\other.txt", "bin\windows\other.txt")
$nativeHash = (Get-FileHash $NativeExe -Algorithm SHA256).Hash
$mcpExe = (Resolve-Path (Join-Path $Staged "resources\scribe-mcp.exe")).Path
$mcpHash = (Get-FileHash $mcpExe -Algorithm SHA256).Hash
# What the native build installs besides those two and uninstall.exe
# (native/installer/stage.ps1).
$engineFiles = @(Get-ChildItem (Join-Path $Staged "resources\bin\windows") -File | ForEach-Object { "bin\windows\$($_.Name)" })
if ($engineFiles.Count -lt 9) { throw "The staged bundle ships only $($engineFiles.Count) engine files" }
Note "engine files the native build ships: $($engineFiles -join ', ')"

# The old releases run here with their default settings, which install a
# newer stable release by themselves: v0.21.2 would replace itself with the
# native release in the middle of a scenario. The update feeds are on
# github.com, so this runner cannot reach it until the script ends.
$hostsFile = Join-Path $env:SystemRoot "System32\drivers\etc\hosts"
$hostsBefore = [IO.File]::ReadAllBytes($hostsFile)
function Allow-Updates {
  [IO.File]::WriteAllBytes($hostsFile, $hostsBefore)
  Clear-DnsClientCache
}
trap { if ($hostsBefore) { Allow-Updates }; break }
function Block-Updates {
  Add-Content -LiteralPath $hostsFile -Value "", "127.0.0.1 github.com", "::1 github.com" -Encoding ascii
  Clear-DnsClientCache
  $answer = try { "HTTP $((Invoke-WebRequest 'https://github.com/n8watkins/scribe/releases/latest/download/latest.json' -UseBasicParsing -TimeoutSec 20).StatusCode)" } catch { "" }
  Check "no copy can reach the update feed, so none updates itself during a scenario" ($answer -eq "") "(the feed answered: $answer)"
}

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

function Shared-Tool-Processes {
  @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and (Same-Path $_.ExecutablePath $sharedTool) })
}

# The other tool's files in the shared folder with their hashes.
function Shared-Print {
  @($sharedFiles | ForEach-Object {
      $file = Join-Path $sharedDir $_
      if (Test-Path -LiteralPath $file) { "$_ $((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash)" } else { "$_ missing" }
    }) -join "`n"
}

function Clean-All {
  Stop-All
  Shared-Tool-Processes | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  Get-Process -Name "scribe-mcp*" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
  foreach ($e in (Installed-Entries)) {
    if ($e.UninstallString -match '(\{[0-9A-Fa-f-]+\})') {
      Run-Wait $msiexec "/x $($Matches[1]) /quiet /norestart" | Out-Null
    }
  }
  Reset-Machine
  foreach ($dir in @($programDir, $sharedDir, $assistantParent, $elsewhereDir, (Join-Path $env:LOCALAPPDATA "$identifier.dev"), (Split-Path $control))) {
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
  if ($ready) { Note "WebView2 processes for $webView`: $((WebView-Processes).Count); files in it: $(@(Get-ChildItem $webView -Recurse -File -ErrorAction SilentlyContinue).Count) (counted while WebView2 writes it)" }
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
  # The shell writes its start line ("started (native shell, ..., data
  # folder ...)") only after the engine, the tray and the window are up
  # (native/src/main.rs, run), so after the discovery file and /v1/status
  # answer: it is waited for, not read once.
  $log = Join-Path $localData "logs\Scribe.log"
  $started = Wait-Until { $t = Read-Log $log; $m = Start-Line $t; if ($m) { [pscustomobject]@{ text = $t; line = $m } } } 60
  $text = if ($started) { $started.text } else { Read-Log $log }
  $line = if ($started) { $started.line } else { $null }
  Check "its log in $log says it runs in $roamingData" ($line -and $line.Value -like "*data folder $roamingData*") "('$line'$(if (-not $line) { ', no start line within 60 s' }))"
  # The log file is shared with the Tauri app the setup replaced: only what
  # follows the native exe's start line (the one found above) is its own.
  $at = if ($line) { $line.Index } else { 0 }
  $oldPanics = @($text.Substring(0, $at) -split "`n" | Where-Object { $_.Contains("PANIC") } | ForEach-Object { $_.Trim() } | Select-Object -First 3)
  if ($oldPanics.Count) { Note "before the native exe started, the log has: $($oldPanics -join ' | ')" }
  $panics = @($text.Substring($at) -split "`n" | Where-Object { $_.Contains("PANIC") } | ForEach-Object { $_.Trim() } | Select-Object -First 3)
  Check "its log has no panic" ($panics.Count -eq 0) "($($panics -join ' | '))"
  Check-Is-Scribe $log $at $defaultHotkeys $proc.ProcessId
  Keep-Log
}

# The default hotkeys a release seeds that Scribe registers with Windows
# (crates/scribe-core/src/settings.rs: Paste last transcript Ctrl+Alt+V,
# Open Scribe Ctrl+Alt+F; the dictation binds are key watchers, not
# registrations), as RegisterHotKey's modifiers and virtual key.
$defaultHotkeys = [ordered]@{ "Ctrl+Alt+V" = @(3, 0x56); "Ctrl+Alt+F" = @(3, 0x46) }

Add-Type @"
using System; using System.Runtime.InteropServices;
public static class HeldKeys {
  [DllImport("user32.dll", SetLastError = true)] static extern bool RegisterHotKey(IntPtr window, int id, uint modifiers, uint key);
  [DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr window, int id);
  // 0 when no program holds the combination (it is given back at once), else
  // RegisterHotKey's error: 1409 when another program has registered it.
  // Presses nothing.
  public static int Probe(uint modifiers, uint key) {
    if (RegisterHotKey(IntPtr.Zero, 0x5C01, modifiers | 0x4000, key)) { UnregisterHotKey(IntPtr.Zero, 0x5C01); return 0; }
    return Marshal.GetLastWin32Error();
  }
}
"@

# The installed native app, run plainly, is Scribe (native/src/this_copy.rs):
# its log says so, with the hotkeys and the updater on and its notifications
# sent as the identifier; Windows says the hotkeys are taken (another
# program's RegisterHotKey for each is refused: nothing is pressed); and its
# first start on the release's data backed that data up (carry_over.py
# backup). `$from` is where its own part of the shared log starts; the line
# saying what it is follows its start line, so it is waited for.
function Check-Is-Scribe([string] $log, [int] $from, $hotkeys, [int] $appPid) {
  $own = Wait-Until { $t = Read-Log $log; if ($t.Length -gt $from -and $t.Substring($from) -match 'This is (the installed|a test) copy[^\r\n]*') { $t.Substring($from) } } 30
  if (-not $own) { $t = Read-Log $log; $own = if ($t.Length -gt $from) { $t.Substring($from) } else { "" } }
  $want = "This is the installed copy: global hotkeys on, updates on, notifications as $identifier"
  $said = [regex]::Match($own, 'This is [^\r\n]*').Value.Trim()
  Check "its log says it is the installed copy, hotkeys and updates on, notifications as $identifier" ($said -eq $want) "('$said')"
  Check "its log has no hotkeys-off or updates-off line" (-not ($own.Contains("Global hotkeys are off in this copy") -or $own.Contains("Update checks at launch are off in this copy")))
  foreach ($k in $hotkeys.Keys) {
    $code = [HeldKeys]::Probe([uint32]$hotkeys[$k][0], [uint32]$hotkeys[$k][1])
    $alive = [bool](Get-Process -Id $appPid -ErrorAction SilentlyContinue)
    Check "Windows says $k is registered by another program (Scribe's hotkey)" ($code -eq 1409 -and $alive) "(RegisterHotKey from the check: $(if ($code -eq 0) { 'succeeded, so nobody holds it' } else { "error $code" }); Scribe pid $appPid $(if ($alive) { 'running' } else { 'gone' }))"
  }
  Co-Results @("backup", "--data", $roamingData, "--label", "the first native start's backup")
}

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class ShortcutId {
  [ComImport, Guid("00021401-0000-0000-C000-000000000046")] class ShellLink { }
  [ComImport, Guid("0000010b-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IPersistFile {
    void GetClassID(out Guid classId);
    [PreserveSig] int IsDirty();
    void Load([MarshalAs(UnmanagedType.LPWStr)] string fileName, int mode);
    void Save([MarshalAs(UnmanagedType.LPWStr)] string fileName, [MarshalAs(UnmanagedType.Bool)] bool remember);
    void SaveCompleted([MarshalAs(UnmanagedType.LPWStr)] string fileName);
    void GetCurFile([MarshalAs(UnmanagedType.LPWStr)] out string fileName);
  }
  [StructLayout(LayoutKind.Sequential, Pack = 4)]
  struct PropertyKey { public Guid FormatId; public uint PropertyId; }
  [StructLayout(LayoutKind.Sequential)]
  struct PropVariant { public ushort Type; public ushort Reserved1; public ushort Reserved2; public ushort Reserved3; public IntPtr Value; public IntPtr Extra; }
  [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IPropertyStore {
    void GetCount(out uint count);
    void GetAt(uint index, out PropertyKey key);
    void GetValue(ref PropertyKey key, out PropVariant value);
    void SetValue(ref PropertyKey key, ref PropVariant value);
    void Commit();
  }
  [DllImport("ole32.dll")] static extern int PropVariantClear(ref PropVariant value);
  // System.AppUserModel.ID of a shortcut, or a note of why there is none
  // (.github/scripts/installer-upgrade.ps1 reads it the same way).
  public static string AppUserModelId(string path) {
    object link = new ShellLink();
    ((IPersistFile)link).Load(path, 0);
    PropertyKey key = new PropertyKey();
    key.FormatId = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3");
    key.PropertyId = 5;
    PropVariant value;
    ((IPropertyStore)link).GetValue(ref key, out value);
    try { return (value.Type == 31 || value.Type == 8) ? Marshal.PtrToStringUni(value.Value) : "<no ID, variant type " + value.Type + ">"; }
    finally { PropVariantClear(ref value); }
  }
}
"@

# A toast from the installed copy is sent as the identifier (its log line
# above); Windows shows it with Scribe's name and icon, under Scribe's
# notification settings, only because the Start menu shortcut carries that
# same AppUserModelID. No toast is shown here: what a person would see on a
# real desktop is not checked.
function Check-Toast-Identity([string] $menu) {
  $links = @(Get-ChildItem -LiteralPath $menu -Recurse -Filter "Scribe.lnk" -ErrorAction SilentlyContinue)
  $id = if ($links.Count -eq 1) { [ShortcutId]::AppUserModelId($links[0].FullName) } else { "<$($links.Count) shortcuts named Scribe.lnk under $menu>" }
  Check "the Start menu shortcut carries the AppUserModelID notifications are sent as ($identifier)" ($id -eq $identifier) "(was '$id')"
}

# The shared log file as it is now (the running shell keeps it open).
function Read-Log([string] $log) {
  if (Test-Path -LiteralPath $log) { "$(Get-Content -LiteralPath $log -Raw -ErrorAction SilentlyContinue)" } else { "" }
}

# The native shell's last start line in a log text, or $null.
function Start-Line([string] $text) {
  [regex]::Matches($text, '[^\n]*\(native shell[^\n]*data folder [^\n]*') | Select-Object -Last 1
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
  # Read once the process has ended, so the file is final.
  $log = Join-Path $localData "logs\Scribe.log"
  $text = Read-Log $log
  $line = Start-Line $text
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
  $mcp = Join-Path $folder "scribe-mcp.exe"
  Check "scribe-mcp.exe is this build's" ((Hash-Of $mcp) -eq $mcpHash) "($(Hash-Of $mcp))"
  if (Test-Path $mcp) {
    $assistant = Open-Assistant $mcp
    Check "scribe-mcp.exe answers initialize as scribe" (Test-Greeted $assistant)
    Check "scribe-mcp.exe ends by itself when the assistant leaves" (Close-Assistant $assistant)
  }
  $entries = Installed-Entries
  Check "exactly one Scribe entry in Installed apps" ($entries.Count -eq 1) "(found $($entries.Count))"
  if ($entries.Count -ge 1) {
    Check "Installed apps version is $Version" ($entries[0].DisplayVersion -eq $Version) "(was '$($entries[0].DisplayVersion)')"
    Check "Installed apps publisher is n8builds.dev" ($entries[0].Publisher -eq "n8builds.dev") "(was '$($entries[0].Publisher)')"
  }
  $files = Files-Under $folder
  $expected = @("Scribe.exe", "scribe-mcp.exe", "THIRD-PARTY-NOTICES.txt") + $engineFiles + @(Get-ChildItem "$folder\models" -File -ErrorAction SilentlyContinue | ForEach-Object { "models\$($_.Name)" }) + $extraAllowed
  $unexpected = @($files | Where-Object { $_ -notin $expected })
  $missing = @(($engineFiles + "Scribe.exe" + "THIRD-PARTY-NOTICES.txt" + "models\ggml-silero-v5.1.2.bin") | Where-Object { $_ -notin $files })
  Check "the install folder holds only the native build's files" ($unexpected.Count -eq 0) "(not the native build's: $($unexpected -join ', '))"
  Check "every engine file, the voice detector model and the third-party licenses are there" ($missing.Count -eq 0) "(missing: $($missing -join ', '))"
  Note "install folder after the update: $($files -join ', ')"
}

# What an uninstall leaves, as lines to compare.
function Footprint([string] $folder) {
  # EBWebViewKeep is a planted neighbor (Plant-Neighbors), checked on its own.
  $local = if (Test-Path $localData) { @(Get-ChildItem $localData -Name | Where-Object { $_ -notin "EBWebView", "EBWebViewKeep" } | Sort-Object) -join "," } else { "missing" }
  $roaming = if (Test-Path $roamingData) { "kept" } else { "missing" }
  [ordered]@{
    "install folder"                  = if (Test-Path -LiteralPath $folder) { "kept" } else { "gone" }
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

# Runs the uninstaller as Installed apps does: it copies itself to
# %TEMP%\~nsu*.tmp and runs from there, so it can delete itself and the
# folder, and the copy started here only hands over (its exit code is the
# hand-over's). Whatever is left is the uninstaller's doing alone. The data
# folders must come out of it byte for byte (silent, the delete-data box is
# off).
function Uninstall-Nsis([string] $folder) {
  Stop-All
  $dataBefore = Data-Print
  $uninstaller = Join-Path $folder "uninstall.exe"
  $code = Run-Wait $uninstaller "/S"
  Check "the uninstaller started (exit code 0)" ($code -eq 0) "(was $code)"
  $done = Wait-Until {
    (-not (Test-Path -LiteralPath $uninstaller)) -and
    @(Get-CimInstance Win32_Process | Where-Object { $_.Name -like "Un_*.exe" -or $_.Name -eq "Au_.exe" -or ($_.ExecutablePath -and $_.ExecutablePath -like "*\~nsu*") }).Count -eq 0
  } 180
  Check "the uninstall finished (uninstall.exe gone, its copy in %TEMP% exited)" ([bool]$done)
  $dataAfter = Data-Print
  $changed = @(Compare-Object @($dataBefore -split "`n") @($dataAfter -split "`n") | ForEach-Object { "$($_.SideIndicator) $($_.InputObject)" } | Select-Object -First 6)
  Check "the uninstall leaves the data folders byte for byte (but the WebView folder)" ($changed.Count -eq 0) "($($changed -join ' | '))"
}

. (Join-Path $PSScriptRoot "assistant-scenarios.ps1")

$runner = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
Scenario "Runner"
Note "elevated: $runner; explorer.exe: $(@(Get-Process explorer -ErrorAction SilentlyContinue).Count); old release $OldTag; native $Version"
Block-Updates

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

# ---- carry-over: a user's own state, Tauri -> native -> Tauri ---------------
# The release is given a rich, non-default, invented state (every page's
# settings, history with a clip and a note, replacements, custom words and
# fillers, a custom theme, changed hotkeys, launch at startup and beta
# updates on, a GitHub sign-in in the credential store), proves it kept it
# by starting on it, is updated by the native setup, and the native app,
# started as a person starts it, must SHOW every value (carry-over-show.ps1)
# and leave the data as it found it; then the release goes back over it (the
# plan's Rollback) and must read what the native app left.
. (Join-Path $PSScriptRoot "carry-over.ps1")
Carry-Over-Scenario

# ---- native over native -----------------------------------------------------
. (Join-Path $PSScriptRoot "native-over-native.ps1")
Native-Over-Native-Scenario $NativeOldSetup $NativeOldVersion $NativeOldSkipped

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
  Check "$OldTag ships bin\windows\README.md (the retired file the native setup removes)" (Test-Path (Join-Path $defaultDir "bin\windows\README.md"))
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
  # Long enough for every check of Check-Answers while it runs (the hotkeys
  # are probed while it holds them).
  $exitAfterMs = 45000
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
  Check-Toast-Identity $userStartMenu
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

# ---- a folder shared with another tool --------------------------------------
# The setup must stop and delete only what a Scribe build shipped, by name,
# and remove a folder only once it is empty (native/installer/hooks.nsh).
Scenario "NSIS $OldTag in a shared folder (/D=$sharedDir) -> native $Version (/S /UPDATE), then uninstalled"
Clean-All
New-Item -ItemType Directory -Force -Path (Join-Path $sharedDir "bin\windows") | Out-Null
Set-Content (Join-Path $sharedDir "bin\other.txt") "another tool's file" -Encoding ascii
Set-Content (Join-Path $sharedDir "bin\windows\other.txt") "another tool's file" -Encoding ascii
# A program of its own (a copy of this runner's node.exe), left running.
Copy-Item (Get-Command node -CommandType Application | Select-Object -First 1).Source $sharedTool
$tool = Start-Process $sharedTool -ArgumentList "-e", "setInterval(()=>{},1000)" -PassThru -WindowStyle Hidden
$toolAlive = { @(Shared-Tool-Processes | Where-Object { $_.ProcessId -eq $tool.Id }).Count -eq 1 }
Check "the other tool runs from $sharedTool (pid $($tool.Id))" ([bool](Wait-Until $toolAlive 20))
$sharedBefore = Shared-Print
Note "the other tool's files: $($sharedBefore -replace "`n", '; ')"
$code = Run-Wait $OldSetup "/S /D=$sharedDir"
Check "$OldTag setup exit code is 0" ($code -eq 0) "(was $code)"
Check "$OldTag is installed in $sharedDir" (Test-Path (Join-Path $sharedDir "Scribe.exe"))
Check "the n8builds.dev key records $sharedDir" (Same-Path (Default-Value $newKey) $sharedDir) "(was '$(Default-Value $newKey)')"
Note "$OldTag installed: $((Files-Under $sharedDir) -join ', ')"
$code = Run-Wait $Setup "/S /UPDATE"
Check "native setup exit code is 0" ($code -eq 0) "(was $code)"
Check-NativeInstall $sharedDir (@("uninstall.exe") + $sharedFiles)
Check "the release's bin\windows\README.md is gone" (-not (Test-Path (Join-Path $sharedDir "bin\windows\README.md")))
Check "after the update, the other tool's files are byte for byte unchanged" ((Shared-Print) -eq $sharedBefore) "($((Shared-Print) -replace "`n", '; '))"
Check "after the update, the other tool is still running (pid $($tool.Id))" (& $toolAlive)
Uninstall-Nsis $sharedDir
Check "after uninstall, no Scribe entry in Installed apps" ((Installed-Entries).Count -eq 0)
$left = @(Files-Under $sharedDir)
Check "after uninstall, $sharedDir holds only the other tool's files" (($left -join ",") -eq (@($sharedFiles | Sort-Object) -join ",")) "(left: $($left -join ', '))"
Check "after uninstall, the other tool's files are byte for byte unchanged" ((Shared-Print) -eq $sharedBefore) "($((Shared-Print) -replace "`n", '; '))"
Check "after uninstall, the other tool is still running (pid $($tool.Id))" (& $toolAlive)

# ---- the program assistants keep open ----------------------------------------
Assistant-Setup-Scenario

# ---- MSI --------------------------------------------------------------------
# A beta builds the setup only (WiX takes no pre-release version), so it has
# no MSI scenario.
if ($NoMsi) {
  Scenario "MSI: none (-NoMsi: this build has no native MSI)"
  Note "the build has no native MSI (a beta builds the setup only): the MSI scenario is skipped"
} else {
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
  Check-Toast-Identity $machineStartMenu
  Stop-All
  $dataBefore = Data-Print
  $entry = (Installed-Entries) | Select-Object -First 1
  if ($entry -and $entry.UninstallString -match '(\{[0-9A-Fa-f-]+\})') {
    $code = Run-Wait $msiexec "/x $($Matches[1]) /qn /norestart"
    Check "the MSI uninstall exit code is 0" ($code -eq 0) "(was $code)"
  }
  Check "the MSI uninstall leaves the data folders byte for byte (but the WebView folder)" ((Data-Print) -eq $dataBefore)
  Check "no Scribe entry in Installed apps" ((Installed-Entries).Count -eq 0)
  Check "the Program Files folder is gone" (-not (Test-Path $programDir)) "(left: $((Files-Under $programDir) -join ', '))"

  if ($EarlierMsi) {
    Assistant-Msi-Scenario $EarlierMsi $EarlierMcp
  } else {
    Scenario "NOT RUN: assistant program, an earlier MSI -> native $Version while it runs"
    Note "NOT RUN, not passed: no earlier MSI was given; native-installer.yml builds one and runs it"
  }
}

Clean-All
Allow-Updates
Write-Results $ResultsPath "Native installer over $OldTag$(if ($NativeOldVersion) { " and native $NativeOldVersion" })"
if ($script:failures.Count -gt 0) {
  throw "$($script:failures.Count) check(s) failed: $($script:failures -join '; ')"
}
Write-Host "All native installer checks passed."
