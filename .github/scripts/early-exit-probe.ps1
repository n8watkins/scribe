# TEMPORARY, removed before this branch is reviewed: why the native setup ended
# with exit code 2 after 0.8 s in run 52718629500.
#   repeat  the scenario that failed, many times: the last Tauri release goes
#           into a folder it shares with another tool, and the native setup
#           follows at once. Prints who has Scribe.exe open (Restart Manager)
#           and what Restart Manager wrote to Windows' event log.
#   forced  the same with Scribe.exe held open by Windows itself, letting
#           others read, write, rename and delete it, as scanners do.
#
# Keep this file ASCII.
param(
  [Parameter(Mandatory)] [ValidateSet("repeat", "forced")] [string] $Mode,
  [Parameter(Mandatory)] [string] $OldSetup,
  [Parameter(Mandatory)] [string[]] $Setups,
  [int] $Rounds = 25
)
$ErrorActionPreference = "Stop"
if (-not $env:GITHUB_ACTIONS) { throw "CI only" }
$folder = "C:\SharedApps"
$exe = "$folder\Scribe.exe"

Add-Type @"
using System; using System.Collections.Generic; using System.Diagnostics; using System.Runtime.InteropServices; using System.Threading;
public static class Holders {
  [StructLayout(LayoutKind.Sequential)] struct Unique { public int Id; public System.Runtime.InteropServices.ComTypes.FILETIME Start; }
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
    uint session; if (RmStartSession(out session, 0, new System.Text.StringBuilder(64)) != 0) return "no session";
    try {
      RmRegisterResources(session, 1, new[] { file }, 0, IntPtr.Zero, 0, null);
      uint needed, count = 32, reasons = 0; var list = new Info[32];
      int result = RmGetList(session, out needed, ref count, list, ref reasons);
      var text = new List<string>();
      for (int i = 0; i < count; i++) text.Add(list[i].App + " (" + list[i].Service + ") pid " + list[i].Process.Id + " type " + list[i].Type);
      return result != 0 ? "list " + result : string.Join("; ", text);
    } finally { RmEndSession(session); }
  }
  static volatile bool on; static Thread thread; static List<string> seen;
  public static void Watch(string file) {
    on = true; seen = new List<string>(); string last = "";
    thread = new Thread(() => {
      while (on) {
        if (System.IO.File.Exists(file)) {
          string now = Of(file);
          if (now != last) { lock (seen) seen.Add(DateTime.UtcNow.ToString("HH:mm:ss.fff") + " " + (now == "" ? "nobody" : now)); last = now; }
        }
        Thread.Sleep(15);
      }
    }) { IsBackground = true };
    thread.Start();
  }
  public static string[] End() { on = false; thread.Join(); return seen.ToArray(); }
}
"@

function Run([string] $file, [string] $arguments) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $process = Start-Process $file -ArgumentList $arguments -PassThru
  [void]$process.Handle
  if (-not $process.WaitForExit(120000)) { $process | Stop-Process -Force; throw "$file did not end" }
  [pscustomobject]@{ Code = $process.ExitCode; Seconds = [math]::Round($clock.Elapsed.TotalSeconds, 2) }
}

function Clear-Scribe {
  Get-Process Scribe, other-tool -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep -Milliseconds 700
  if (Test-Path "$folder\uninstall.exe") { [void](Run "$folder\uninstall.exe" "/S _?=$folder") }
  Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
}

function Prepare {
  Clear-Scribe
  New-Item -ItemType Directory -Force "$folder\bin\windows" | Out-Null
  Copy-Item (Get-Command node -CommandType Application | Select-Object -First 1).Source "$folder\bin\other-tool.exe"
  Start-Process "$folder\bin\other-tool.exe" -ArgumentList "-e", "setInterval(()=>{},1000)" -WindowStyle Hidden
}

# What Restart Manager wrote since $since, but for its sessions' begin and end.
function Rm-Events([datetime] $since) {
  Get-WinEvent -FilterHashtable @{ LogName = "Application"; ProviderName = "Microsoft-Windows-RestartManager"; StartTime = $since } -ErrorAction SilentlyContinue |
    Where-Object { $_.Id -notin 10000, 10001 } | Sort-Object TimeCreated | ForEach-Object { "$($_.TimeCreated.ToUniversalTime().ToString('HH:mm:ss.fff')) $($_.Id) $($_.Message -replace '\s+', ' ')" }
}

$mp = Get-MpComputerStatus -ErrorAction SilentlyContinue
Write-Host "Defender: real-time $($mp.RealTimeProtectionEnabled), on access $($mp.OnAccessProtectionEnabled), service $($mp.AMServiceEnabled)"

if ($Mode -eq "repeat") {
  $bad = 0
  foreach ($round in 1..$Rounds) {
    Prepare
    $watch = ($round % 2) -eq 0
    $since = Get-Date
    if ($watch) { [Holders]::Watch($exe) }
    $old = Run $OldSetup "/S /D=$folder"
    $began = [datetime]::UtcNow
    $new = Run $Setups[0] "/S /UPDATE"
    $seen = if ($watch) { [Holders]::End() }
    $version = (Get-Item $exe).VersionInfo.ProductVersion
    Write-Host "round $round`: old $($old.Code) in $($old.Seconds) s; at $($began.ToString('HH:mm:ss.fff')) native exit code $($new.Code) in $($new.Seconds) s; Scribe.exe is $version"
    $seen | ForEach-Object { Write-Host "    open: $_" }
    Start-Sleep -Milliseconds 300
    Rm-Events $since | ForEach-Object { Write-Host "    event: $_" }
    if ($new.Code -ne 0) { $bad++; Get-Content "$env:TEMP\scribe-setup-failed.txt" -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "    note: $_" } }
  }
  Write-Host "$bad of $Rounds ended with another exit code than 0"
  Add-Content $env:GITHUB_STEP_SUMMARY "$bad of $Rounds ended with another exit code than 0"
} else {
  foreach ($setup in $Setups) {
    foreach ($share in "Read", "ReadWrite, Delete") {
      Prepare
      [void](Run $OldSetup "/S /D=$folder")
      Start-Sleep -Seconds 2
      $since = Get-Date
      $hold = [IO.File]::Open("\\localhost\C`$\SharedApps\Scribe.exe", "Open", "Read", $share)
      try {
        $log = "$env:LOCALAPPDATA\com.natkins.scribe\logs\Scribe.log"
        $from = if (Test-Path $log) { @(Get-Content $log).Count } else { 0 }
        $new = Run $setup "/S /UPDATE /R /ARGS --minimized"
        $was = "?"; $clock = [Diagnostics.Stopwatch]::StartNew()
        while ($clock.Elapsed.TotalSeconds -lt 8) {
          $now = @(Get-CimInstance Win32_Process | Where-Object { $_.Name -like "Scribe*" } | ForEach-Object { "$($_.Name) $($_.ProcessId)" }) -join ", "
          if ($now -ne $was) { Write-Host "    $([math]::Round($clock.Elapsed.TotalSeconds, 2)) s after the setup, running: $now"; $was = $now }
        }
        if ($new.Code -ne 0) { Get-Content "$env:TEMP\scribe-setup-failed.txt" -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "    note: $_" } }
        if (Test-Path $log) { Get-Content $log | Select-Object -Skip $from | Select-Object -Last 25 | ForEach-Object { Write-Host "    log: $_" } }
        if (-not (Get-Process Scribe -ErrorAction SilentlyContinue)) {
          $hand = Start-Process $exe -ArgumentList "--minimized" -PassThru
          $ended = $hand.WaitForExit(8000)
          Write-Host "    started by hand: ended by itself: $ended $(if ($ended) { "exit code $($hand.ExitCode)" })"
        }
        Write-Host "$(Split-Path $setup -Leaf), held with sharing '$share': exit code $($new.Code) in $($new.Seconds) s; Scribe.exe is $((Get-Item $exe).VersionInfo.ProductVersion); running: $(@(Get-Process Scribe -ErrorAction SilentlyContinue).Count); left aside: $(@(Get-ChildItem $folder -Recurse -Filter *.scribe-old).Name -join ', ')"
        Rm-Events $since | ForEach-Object { Write-Host "    event: $_" }
      } finally { $hold.Dispose() }
    }
  }
}
Clear-Scribe
$global:LASTEXITCODE = 0
