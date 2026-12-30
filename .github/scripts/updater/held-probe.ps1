# TEMPORARY, removed before this branch is reviewed: what the published native
# setup does over the last Tauri release while something holds Scribe.exe open
# with neither write nor delete sharing. "share" opens it through this
# machine's own file share, so Windows itself holds the file; "process" is an
# ordinary program that does.
#
# Keep this file ASCII.
param([Parameter(Mandatory)] [string] $OldSetup, [Parameter(Mandatory)] [string] $NewSetup)

$ErrorActionPreference = "Stop"
if (-not $env:GITHUB_ACTIONS) { throw "CI only" }
$folder = Join-Path $env:LOCALAPPDATA "Scribe"
$exe = Join-Path $folder "Scribe.exe"

Add-Type @"
using System; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class Holders {
  [StructLayout(LayoutKind.Sequential)] struct Unique { public int Id; public long Start; }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Info {
    public Unique Process;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string App;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string Service;
    public int Type; public uint Status; public uint Session; [MarshalAs(UnmanagedType.Bool)] public bool Restartable;
  }
  [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)] static extern int RmStartSession(out uint session, int flags, System.Text.StringBuilder key);
  [DllImport("rstrtmgr.dll")] static extern int RmEndSession(uint session);
  [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)] static extern int RmRegisterResources(uint session, uint files, string[] names, uint apps, IntPtr app, uint services, string[] service);
  [DllImport("rstrtmgr.dll")] static extern int RmGetList(uint session, out uint needed, ref uint count, [In, Out] Info[] list, ref uint reasons);
  public static string Of(string file) {
    uint session; RmStartSession(out session, 0, new System.Text.StringBuilder(64));
    try {
      int registered = RmRegisterResources(session, 1, new[] { file }, 0, IntPtr.Zero, 0, null);
      uint needed, count = 32, reasons = 0; var list = new Info[32];
      int result = RmGetList(session, out needed, ref count, list, ref reasons);
      var text = new List<string>();
      for (int i = 0; i < count; i++) text.Add(list[i].App + " pid " + list[i].Process.Id + " type " + list[i].Type);
      return "register " + registered + ", list " + result + ", needed " + needed + ", reboot reasons " + reasons + ": " + string.Join("; ", text);
    } finally { RmEndSession(session); }
  }
}
"@

function State {
  $entry = @(Get-ChildItem "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall" | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object { $_.DisplayName -eq "Scribe" })
  $version = if (Test-Path $exe) { (Get-Item $exe).VersionInfo.ProductVersion } else { "missing" }
  "Scribe.exe is $version; Installed apps says $($entry.DisplayVersion -join ', '); running: $(@(Get-Process Scribe -ErrorAction SilentlyContinue).Count)"
}

function Run([string] $file, [string] $arguments) {
  $process = Start-Process $file -ArgumentList $arguments -PassThru
  [void]$process.Handle
  $ended = $process.WaitForExit(120000)
  if (-not $ended) { $process | Stop-Process -Force }
  "$(Split-Path $file -Leaf) $arguments`: exit code $(if ($ended) { $process.ExitCode } else { 'none after 120 s' }), $([math]::Round(((Get-Date) - $process.StartTime).TotalSeconds, 1)) s"
}

foreach ($kind in "share", "process", "nothing") {
  Write-Host "=== held by: $kind"
  Get-Process Scribe -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep -Seconds 2
  if (Test-Path "$folder\uninstall.exe") { Write-Host (Run "$folder\uninstall.exe" "/S _?=$folder") }
  Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
  Write-Host (Run $OldSetup "/S")
  Write-Host "  before: $(State)"
  $stream = $null; $holder = $null
  try {
    if ($kind -eq "share") {
      $stream = [IO.File]::Open("\\localhost\$($exe.Substring(0, 1))`$$($exe.Substring(2))", "Open", "Read", "Read")
    } elseif ($kind -eq "process") {
      $script = Join-Path $env:RUNNER_TEMP "hold.ps1"
      Set-Content $script "`$held = [IO.File]::Open('$exe', 'Open', 'Read', 'Read'); Start-Sleep 600"
      $holder = Start-Process pwsh -ArgumentList "-NoProfile", "-File", $script -PassThru
      Start-Sleep -Seconds 4
    }
    Write-Host "  Restart Manager: $([Holders]::Of($exe))"
    $write = try { [IO.File]::Open($exe, "Open", "ReadWrite", "ReadWrite, Delete").Dispose(); "allowed" } catch { $_.Exception.InnerException.Message }
    Write-Host "  opening it to write: $write"
    Write-Host "  $(Run $NewSetup '/S /UPDATE /R /ARGS --minimized')"
    Start-Sleep -Seconds 3
    Write-Host "  after: $(State)"
    if ($holder) { Write-Host "  the holder $(if ($holder.HasExited) { "was ended, code $($holder.ExitCode)" } else { 'still runs' })" }
  } finally {
    if ($stream) { $stream.Dispose() }
    if ($holder -and -not $holder.HasExited) { $holder | Stop-Process -Force }
  }
}
Get-Process Scribe -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 2
Write-Host (Run "$folder\uninstall.exe" "/S _?=$folder")
Remove-Item $folder, (Join-Path $env:LOCALAPPDATA "com.natkins.scribe"), (Join-Path $env:APPDATA "com.natkins.scribe") -Recurse -Force -ErrorAction SilentlyContinue
