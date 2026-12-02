# Upgrade and uninstall scenarios for the NSIS installer (see
# .github/workflows/installer-upgrade.yml). Runs on a throwaway CI runner and
# writes to HKCU and the user profile, so it is not meant for a real PC.
param(
  [Parameter(Mandatory)] [string] $Candidate,
  [Parameter(Mandatory)] [string] $OldDir,
  [Parameter(Mandatory)] [string] $Version
)

$ErrorActionPreference = "Stop"
# It removes and rewrites the Scribe sign-in entry and uninstalls Scribe, so it
# must never run on a real PC.
if (-not $env:GITHUB_ACTIONS) { throw "CI only: this script changes the real Scribe install and sign-in entry" }
$failures = New-Object System.Collections.Generic.List[string]
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Scribe"
$oldKey = "HKCU:\Software\natkins\Scribe"
$newKey = "HKCU:\Software\n8builds.dev\Scribe"
$defaultDir = Join-Path $env:LOCALAPPDATA "Scribe"

function Check([string] $name, [bool] $ok, [string] $detail = "") {
  if ($ok) { Write-Host "  PASS  $name" }
  else { Write-Host "  FAIL  $name $detail"; $failures.Add($name) }
}

function Default-Value([string] $key) {
  if (-not (Test-Path -LiteralPath $key)) { return $null }
  return (Get-Item -LiteralPath $key).GetValue("")
}

function Same-Folder($a, $b) {
  return $a -and $b -and ($a.TrimEnd('\') -ieq $b.TrimEnd('\'))
}

function Old-Installer([string] $tag) {
  return (Get-ChildItem (Join-Path $OldDir "old-$tag") -Filter "*setup.exe" | Select-Object -First 1).FullName
}

# NSIS reads /D= as the rest of the command line, so it goes last, unquoted.
function Run-Installer([string] $installer, [string] $arguments) {
  Write-Host "  run: $(Split-Path $installer -Leaf) $arguments"
  Get-Process -Name Scribe -ErrorAction SilentlyContinue | Stop-Process -Force
  $process = Start-Process $installer -ArgumentList $arguments -Wait -PassThru
  Check "installer exit code is 0 ($(Split-Path $installer -Leaf))" ($process.ExitCode -eq 0) "(was $($process.ExitCode))"
}

# `_?=` makes the NSIS uninstaller run in place and wait, instead of copying
# itself to %TEMP% and returning at once.
function Run-Uninstaller([string] $folder) {
  Get-Process -Name Scribe -ErrorAction SilentlyContinue | Stop-Process -Force
  $uninstaller = Join-Path $folder "uninstall.exe"
  Check "uninstaller exists in $folder" (Test-Path $uninstaller)
  if (Test-Path $uninstaller) {
    $process = Start-Process $uninstaller -ArgumentList "/S _?=$folder" -Wait -PassThru
    Check "uninstaller exit code is 0" ($process.ExitCode -eq 0) "(was $($process.ExitCode))"
  }
}

function Reset-Machine {
  foreach ($key in $oldKey, $newKey, $uninstallKey) {
    Remove-Item -LiteralPath $key -Recurse -Force -ErrorAction SilentlyContinue
  }
  foreach ($dir in $defaultDir, "C:\ScribeCustom") {
    Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
  }
}

function Check-Upgraded([string] $custom) {
  $exe = Join-Path $custom "Scribe.exe"
  Check "Scribe.exe is in the custom folder" (Test-Path $exe)
  if (Test-Path $exe) {
    $info = (Get-Item $exe).VersionInfo
    Check "Scribe.exe is the new version" ($info.ProductVersion -like "$Version*") "(ProductVersion $($info.ProductVersion))"
    Check "Scribe.exe CompanyName is n8builds.dev" ($info.CompanyName -eq "n8builds.dev") "(was '$($info.CompanyName)')"
  }
  Check "no copy in the default folder" (-not (Test-Path (Join-Path $defaultDir "Scribe.exe"))) "($defaultDir exists)"
  $entry = Get-ItemProperty -LiteralPath $uninstallKey -ErrorAction SilentlyContinue
  Check "Uninstall entry Publisher is n8builds.dev" ($entry.Publisher -eq "n8builds.dev") "(was '$($entry.Publisher)')"
  Check "Uninstall entry points into the custom folder" ($entry.UninstallString -like "*$custom*") "(was '$($entry.UninstallString)')"
  Check "the natkins key is gone" (-not (Test-Path -LiteralPath $oldKey))
  Check "the n8builds.dev key records the custom folder" (Same-Folder (Default-Value $newKey) $custom) "(was '$(Default-Value $newKey)')"
}

# ---- Scenario A: v0.16.1 in a custom folder -> this branch, as the updater ----
Write-Host "Scenario A: v0.16.1 in a custom folder, updated with /S /UPDATE"
Reset-Machine
$custom = "C:\ScribeCustom\Scribe"
Run-Installer (Old-Installer "v0.16.1") "/S /D=$custom"
Check "v0.16.1 installed into the custom folder" (Test-Path (Join-Path $custom "Scribe.exe"))
Check "v0.16.1 recorded the folder under natkins" (Same-Folder (Default-Value $oldKey) $custom) "(was '$(Default-Value $oldKey)')"
Check "v0.16.1 wrote no n8builds.dev key" (-not (Test-Path -LiteralPath $newKey))
Run-Installer $Candidate "/S /UPDATE"
Check-Upgraded $custom
Run-Uninstaller $custom

# ---- Scenario B: v0.16.2 in a custom folder, key as the app writes it ----
Write-Host "Scenario B: v0.16.2 in a custom folder with the n8builds.dev key, updated with /S /UPDATE"
Reset-Machine
Run-Installer (Old-Installer "v0.16.2") "/S /D=$custom"
Check "v0.16.2 installed into the custom folder" (Test-Path (Join-Path $custom "Scribe.exe"))
# What v0.16.2 writes at each launch of an installed copy.
New-Item -Path $newKey -Force | Out-Null
Set-Item -LiteralPath $newKey -Value $custom
Run-Installer $Candidate "/S /UPDATE"
Check-Upgraded $custom
Run-Uninstaller $custom

# ---- Scenario C: fresh install to the default folder, then uninstall ----
Write-Host "Scenario C: fresh install, then uninstall"
Reset-Machine
Run-Installer $Candidate "/S"
Check "Scribe.exe is in the default folder" (Test-Path (Join-Path $defaultDir "Scribe.exe"))
$entry = Get-ItemProperty -LiteralPath $uninstallKey -ErrorAction SilentlyContinue
Check "Uninstall entry Publisher is n8builds.dev" ($entry.Publisher -eq "n8builds.dev") "(was '$($entry.Publisher)')"
Check "the n8builds.dev key records the default folder" (Same-Folder (Default-Value $newKey) $defaultDir) "(was '$(Default-Value $newKey)')"
Check "no natkins key" (-not (Test-Path -LiteralPath $oldKey))
Run-Uninstaller $defaultDir
Check "Scribe.exe is removed" (-not (Test-Path (Join-Path $defaultDir "Scribe.exe")))
Check "the n8builds.dev key is gone after uninstall" (-not (Test-Path -LiteralPath $newKey))
Check "the natkins key is gone after uninstall" (-not (Test-Path -LiteralPath $oldKey))
Check "the Uninstall entry is gone" (-not (Test-Path -LiteralPath $uninstallKey))

# ---- Scenario D: an explicit /D= folder wins over the old key ----
Write-Host "Scenario D: v0.16.1 in a custom folder, candidate installed with an explicit /D= elsewhere"
Reset-Machine
$other = "C:\ScribeOther\Scribe"
Remove-Item -LiteralPath "C:\ScribeOther" -Recurse -Force -ErrorAction SilentlyContinue
Run-Installer (Old-Installer "v0.16.1") "/S /D=$custom"
Run-Installer $Candidate "/S /UPDATE /D=$other"
Check "Scribe.exe is in the /D= folder" (Test-Path (Join-Path $other "Scribe.exe"))
Check "no copy in the default folder" (-not (Test-Path (Join-Path $defaultDir "Scribe.exe")))
Check "the n8builds.dev key records the /D= folder" (Same-Folder (Default-Value $newKey) $other) "(was '$(Default-Value $newKey)')"
Run-Uninstaller $other
Run-Uninstaller $custom

# ---- Scenario E: leftover speech engines are stopped before files are copied ----
# A speech engine left running from the install folder keeps its exe and the
# ggml DLLs locked, so the copy fails. The installer stops each of Scribe's
# engines (whisper-server, the Parakeet sidecar, whisper-cli) running from its
# own bin\windows folder, and leaves a same-named program elsewhere alone.
# Stand-ins: copies of ping.exe under the engines' names, kept busy pinging.
Write-Host "Scenario E: leftover speech engines in the install folder, updated with /S /UPDATE"
Reset-Machine
Run-Installer $Candidate "/S"
$engineDir = Join-Path $defaultDir "bin\windows"
$elsewhere = "C:\ScribeElsewhere"
New-Item -ItemType Directory -Force -Path $engineDir, $elsewhere | Out-Null
$ping = Join-Path $env:SystemRoot "System32\PING.EXE"
$engines = @()
foreach ($name in "whisper-server.exe", "scribe-parakeet.exe", "whisper-cli.exe") {
  $exe = Join-Path $engineDir $name
  Copy-Item $ping $exe -Force
  $engines += @{ Name = $name; Process = (Start-Process $exe -ArgumentList "-n 600 127.0.0.1" -WindowStyle Hidden -PassThru) }
}
$unrelatedExe = Join-Path $elsewhere "whisper-server.exe"
Copy-Item $ping $unrelatedExe -Force
$unrelated = Start-Process $unrelatedExe -ArgumentList "-n 600 127.0.0.1" -WindowStyle Hidden -PassThru
Run-Installer $Candidate "/S /UPDATE"
foreach ($engine in $engines) {
  $process = $engine.Process
  $process.Refresh()
  Check "the leftover $($engine.Name) was stopped" $process.HasExited
  if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue }
}
$unrelated.Refresh()
Check "a same-named program outside the install folder kept running" (-not $unrelated.HasExited)
Stop-Process -Id $unrelated.Id -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $elsewhere -Recurse -Force -ErrorAction SilentlyContinue
Run-Uninstaller $defaultDir

# ---- Scenario F: the sign-in entry the autostart plugin wrote (v0.16.3) ----
# v0.16.3 still wrote the Run value with tauri-plugin-autostart: the unquoted
# program, a space and --minimized, plus the 12-byte "on" value in Windows'
# Startup apps list. The update keeps that entry as it is, and launching its
# command line starts Scribe hidden in the tray (docs/NATIVE-PHASE2.md, step 3).
Write-Host "Scenario F: the plugin's sign-in entry survives the update and still starts Scribe in the tray"
Reset-Machine
$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$approvedKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
function Remove-Entry {
  Remove-ItemProperty -LiteralPath $runKey -Name "Scribe" -ErrorAction SilentlyContinue
  Remove-ItemProperty -LiteralPath $approvedKey -Name "Scribe" -ErrorAction SilentlyContinue
}
Remove-Entry
Run-Installer (Old-Installer "v0.16.3") "/S"
$exe = Join-Path $defaultDir "Scribe.exe"
Check "v0.16.3 installed into the default folder" (Test-Path $exe)
$pluginForm = "$exe --minimized"
New-Item -Path $runKey -Force | Out-Null
Set-ItemProperty -LiteralPath $runKey -Name "Scribe" -Value $pluginForm
New-Item -Path $approvedKey -Force | Out-Null
Set-ItemProperty -LiteralPath $approvedKey -Name "Scribe" -Type Binary -Value ([byte[]](2,0,0,0,0,0,0,0,0,0,0,0))
Run-Installer $Candidate "/S /UPDATE"
Check "Scribe.exe is the new version" ((Get-Item $exe).VersionInfo.ProductVersion -like "$Version*") "(ProductVersion $((Get-Item $exe).VersionInfo.ProductVersion))"
Check "the update kept the plugin's Run value" ((Get-ItemProperty -LiteralPath $runKey).Scribe -eq $pluginForm) "(was '$((Get-ItemProperty -LiteralPath $runKey).Scribe)')"
# Run the entry's command line, as Windows does at sign-in.
$started = Start-Process $exe -ArgumentList "--minimized" -PassThru
Start-Sleep -Seconds 20
$started.Refresh()
Check "Scribe started from the entry and kept running" (-not $started.HasExited)
# Every visible top-level window of Scribe.exe, except the single-copy guard's
# own (class `<identifier>-sic`), the event loop's helper window (`Tao Thread
# Event Target`) and the tray icon's, which are never shown to anyone.
Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class ScribeWindows {
  delegate bool EnumProc(IntPtr window, IntPtr parameter);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc callback, IntPtr parameter);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder text, int count);
  public static List<string> Visible(int processId) {
    var found = new List<string>();
    EnumWindows((window, parameter) => {
      uint owner;
      GetWindowThreadProcessId(window, out owner);
      if (owner == (uint)processId && IsWindowVisible(window)) {
        var name = new StringBuilder(256);
        GetClassName(window, name, name.Capacity);
        var kind = name.ToString();
        if (!kind.EndsWith("-sic") && kind != "Tao Thread Event Target" && kind != "tray_icon_app") found.Add(kind);
      }
      return true;
    }, IntPtr.Zero);
    return found;
  }
}
"@
$visible = @([ScribeWindows]::Visible($started.Id))
Check "Scribe started hidden in the tray" ($visible.Count -eq 0) "(visible windows: $($visible -join ', '))"
Check "the launch kept the plugin's Run value" ((Get-ItemProperty -LiteralPath $runKey).Scribe -eq $pluginForm) "(was '$((Get-ItemProperty -LiteralPath $runKey).Scribe)')"
Remove-Entry
Run-Uninstaller $defaultDir

# ---- Scenario G: the notification sender is the Start menu shortcut's ID ----
# A notification from an installed copy is sent as the app identifier
# (scribe_desktop::notify, docs/NATIVE-PHASE2.md step 5), and Windows shows it
# with Scribe's name and icon only because the installer's Start menu shortcut
# carries that same AppUserModelID; a sender Windows has no shortcut for is
# dropped without an error. So both the published v0.16.3 installer and this
# branch's must leave a shortcut whose ID is the identifier in tauri.conf.json.
Write-Host "Scenario G: the Start menu shortcut carries the identifier notifications are sent as"
Reset-Machine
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
  // System.AppUserModel.ID of a shortcut, or null when it has none.
  public static string AppUserModelId(string path) {
    object link = new ShellLink();
    ((IPersistFile)link).Load(path, 0);
    PropertyKey key = new PropertyKey();
    key.FormatId = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3");
    key.PropertyId = 5;
    PropVariant value;
    ((IPropertyStore)link).GetValue(ref key, out value);
    // VT_LPWSTR (31) is what Windows writes; the installer's plugin stores a VT_BSTR (8).
    // Both point at a null-terminated UTF-16 string.
    try { return (value.Type == 31 || value.Type == 8) ? Marshal.PtrToStringUni(value.Value) : "<no ID, variant type " + value.Type + ">"; }
    finally { PropVariantClear(ref value); }
  }
}
"@
$identifier = (Get-Content -Raw (Join-Path $PSScriptRoot "..\..\app\src-tauri\tauri.conf.json") | ConvertFrom-Json).identifier
Check "the stable identifier is read from tauri.conf.json" ($identifier -eq "com.natkins.scribe") "(was '$identifier')"
$programs = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
function Start-Menu-Id {
  $links = @(Get-ChildItem -LiteralPath $programs -Recurse -Filter "Scribe.lnk" -ErrorAction SilentlyContinue)
  if ($links.Count -ne 1) { return "<$($links.Count) shortcuts named Scribe.lnk>" }
  return [ShortcutId]::AppUserModelId($links[0].FullName)
}
Run-Installer (Old-Installer "v0.16.3") "/S"
Check "v0.16.3's Start menu shortcut carries the identifier" ((Start-Menu-Id) -eq $identifier) "(was '$(Start-Menu-Id)')"
Run-Installer $Candidate "/S /UPDATE"
Check "the update's Start menu shortcut carries the identifier" ((Start-Menu-Id) -eq $identifier) "(was '$(Start-Menu-Id)')"
Run-Uninstaller $defaultDir

if ($failures.Count -gt 0) {
  throw "$($failures.Count) check(s) failed: $($failures -join '; ')"
}
Write-Host "All installer upgrade checks passed."
