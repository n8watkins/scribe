# Time limits for the updater scenarios, so that a hang explains itself in
# minutes. common.ps1 dot-sources this file; limits.test.ps1 checks it.
#
#   Invoke-Limited   runs a program and waits for it and for everything it
#                    started, as Start-Process -Wait does, but not for ever;
#   Start-Watchdog   ends the whole script when nothing in it has finished for
#                    too long, whatever it is that blocks.
#
# Both print the processes started since then (name, id, parent, start time,
# command line) and end only what the test started. Needs PowerShell 7.
#
# Keep this file ASCII.

$limitsFile = $PSCommandPath

# Every process. Windows' own list has the paths and command lines; when that
# does not answer (it can hang, which may be the very reason a limit ran out),
# .NET's list has the rest.
function Get-ProcessList {
  try {
    @(Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name, CreationDate, ExecutablePath, CommandLine -OperationTimeoutSec 20 -ErrorAction Stop | ForEach-Object {
      [pscustomobject]@{ Id = [int]$_.ProcessId; Parent = [int]$_.ParentProcessId; Name = $_.Name; Started = $_.CreationDate; Path = $_.ExecutablePath; Command = $_.CommandLine }
    })
  } catch {
    @([System.Diagnostics.Process]::GetProcesses() | ForEach-Object {
      $one = $_
      $started = try { $one.StartTime } catch { $null }
      $path = try { $one.MainModule.FileName } catch { $null }
      $parent = try { [int]$one.Parent.Id } catch { 0 }
      [pscustomobject]@{ Id = $one.Id; Parent = $parent; Name = $one.ProcessName; Started = $started; Path = $path; Command = "(command line not read)" }
    })
  }
}

# Adds to $known (process id to start time) what those processes started, and
# what runs from $folders and started at $since or later. A parent that has
# ended still counts: its children keep its id. Windows gives ids out again,
# so a child must be younger than its parent.
function Add-Started($list, $known, [datetime] $since, [string[]] $folders) {
  do {
    $before = $known.Count
    foreach ($one in $list) {
      if ($known.Contains($one.Id) -or -not $one.Started) { continue }
      $child = $known.Contains($one.Parent) -and $one.Started -ge $known[$one.Parent]
      $inside = $one.Path -and $one.Started -ge $since -and @($folders | Where-Object { $_ -and $one.Path.StartsWith("$($_.TrimEnd('\'))\", "OrdinalIgnoreCase") }).Count -gt 0
      if ($child -or $inside) { $known[$one.Id] = $one.Started }
    }
  } while ($known.Count -gt $before)
}

# Those of $known that still run, but not this process.
function Select-Known($list, $known) {
  @($list | Where-Object { $_.Id -ne $PID -and $_.Started -and $known.Contains($_.Id) -and [math]::Abs(($_.Started - $known[$_.Id]).TotalSeconds) -lt 1 })
}

# The processes started at $since or later, each under its parent.
function Format-ProcessTree($list, [datetime] $since) {
  $new = @($list | Where-Object { $_.Started -and $_.Started -ge $since -and $_.Id -ne $PID } | Sort-Object Started)
  if ($new.Count -eq 0) { return "    (none started since $($since.ToString('HH:mm:ss')) still runs)" }
  $all = @{}
  foreach ($one in $list) { $all[$one.Id] = $one }
  $newIds = @{}
  foreach ($one in $new) { $newIds[$one.Id] = $true }
  $lines = New-Object System.Collections.Generic.List[string]
  $shown = @{}
  function Add-Branch($one, [int] $depth) {
    if ($shown[$one.Id]) { return }
    $shown[$one.Id] = $true
    $above = $all[$one.Parent]
    $parent = if ($one.Parent -eq $PID) { "this test" } elseif ($above -and $above.Started -and $above.Started -le $one.Started) { $above.Name } else { "ended or not known" }
    $command = "$($one.Command)"
    if ($command.Length -gt 300) { $command = $command.Substring(0, 300) + "..." }
    $lines.Add("    $('  ' * $depth)$($one.Name) pid $($one.Id), parent $($one.Parent) ($parent), started $($one.Started.ToString('HH:mm:ss')): $command")
    foreach ($child in $new) { if ($child.Parent -eq $one.Id -and $child.Started -ge $one.Started) { Add-Branch $child ($depth + 1) } }
  }
  foreach ($one in $new) { if (-not $newIds[$one.Parent]) { Add-Branch $one 0 } }
  # Any whose parent's id was given out again, so no top was found for it.
  foreach ($one in $new) { Add-Branch $one 0 }
  $lines -join "`n"
}

# Ends them, and waits until they are gone: Windows ends a program a moment
# after it is told to.
function Stop-Known($running) {
  foreach ($one in $running) { try { Stop-Process -Id $one.Id -Force -ErrorAction Stop } catch { } }
  foreach ($one in $running) { Wait-Process -Id $one.Id -Timeout 10 -ErrorAction SilentlyContinue }
}

# Runs $file and waits up to $seconds for it to end, then up to $after seconds
# for whatever it started, also from $folders (its install folder). Returns Ok
# (all of it ended and the exit code is 0), ExitCode ($null when it did not
# end) and Detail, for a check's message. When a limit runs out it prints the
# processes, and ends the program and what it started, nothing else.
function Invoke-Limited([string] $file, [string] $arguments, [int] $seconds = 180, [int] $after = 30, [string[]] $folders = @()) {
  $program = Start-Process $file -ArgumentList $arguments -PassThru
  [void]$program.Handle # keeps ExitCode readable after exit
  # A little earlier: Windows' list has the start times less exactly than .NET.
  $since = $program.StartTime.AddMilliseconds(-1)
  $known = @{ $program.Id = $since }
  $deadline = [datetime]::UtcNow.AddSeconds($seconds)
  while (-not $program.WaitForExit(1000) -and [datetime]::UtcNow -lt $deadline) {
    # Looked at while it runs: a process whose parent has come and gone in
    # between can't be traced back later.
    Add-Started (Get-ProcessList) $known $since $folders
  }
  $ended = $program.HasExited
  $code = if ($ended) { $program.ExitCode } else { $null }
  $deadline = [datetime]::UtcNow.AddSeconds($(if ($ended) { $after } else { 0 }))
  while ($true) {
    $list = Get-ProcessList
    Add-Started $list $known $since $folders
    $left = @(Select-Known $list $known)
    if ($left.Count -eq 0 -or [datetime]::UtcNow -ge $deadline) { break }
    Start-Sleep -Milliseconds 500
  }
  if ($ended -and $left.Count -eq 0) {
    return [pscustomobject]@{ Ok = $code -eq 0; ExitCode = $code; Detail = "(was $code)" }
  }
  $names = @($left | ForEach-Object { "$($_.Name) pid $($_.Id)" }) -join ", "
  $detail = if ($ended) { "(it ended with $code, but $after s later this still ran: $names)" } else { "(it did not end within $seconds s; running: $names)" }
  Write-Host "  LIMIT $(Split-Path $file -Leaf) $arguments $detail"
  Write-Host "  The processes started since then:"
  Write-Host (Format-ProcessTree $list $since)
  Stop-Known $left
  return [pscustomobject]@{ Ok = $false; ExitCode = $code; Detail = $detail }
}

$progress = [hashtable]::Synchronized(@{ At = [datetime]::UtcNow; Last = "the start"; Done = $false })

# Something finished, or a wait with its own limit began: the watchdog counts
# from here again.
function Set-Progress([string] $what) {
  $progress.Last = $what
  $progress.At = [datetime]::UtcNow
}

# Ends the script when nothing has called Set-Progress for $seconds. It runs
# beside the script in the same process, so it works while the script itself
# is blocked, and it ends that process, since nothing else can. `finally`
# blocks don't run then, so it first ends the programs the test started. The
# feed server is one of them: it shares the test's output, which would keep
# the workflow's step open.
function Start-Watchdog([int] $seconds, [string[]] $folders = @()) {
  Set-Progress "the start"
  $null = Start-ThreadJob -Name "watchdog" -ArgumentList $limitsFile, $progress, $seconds, $folders, (Get-Date) -ScriptBlock {
    # $since is from the script: the job itself can start later than a program.
    param($file, $shared, $seconds, $folders, $since)
    . $file
    while (-not $shared.Done -and ([datetime]::UtcNow - $shared.At).TotalSeconds -lt $seconds) { Start-Sleep -Seconds 1 }
    if ($shared.Done) { return }
    try {
      $line = "FAIL  nothing finished for $seconds s after: $($shared.Last)"
      [Console]::Out.WriteLine("  $line")
      if ($env:GITHUB_STEP_SUMMARY) { Add-Content $env:GITHUB_STEP_SUMMARY "$line (the step's log has the processes)" }
      $list = Get-ProcessList
      $known = @{ $PID = [System.Diagnostics.Process]::GetCurrentProcess().StartTime }
      Add-Started $list $known $since $folders
      [Console]::Out.WriteLine("  The processes started since the test began:")
      [Console]::Out.WriteLine((Format-ProcessTree $list $since))
      [Console]::Out.Flush()
      Stop-Known (Select-Known $list $known)
    } finally {
      [System.Diagnostics.Process]::GetCurrentProcess().Kill()
    }
  }
}

function Stop-Watchdog { $progress.Done = $true }

# Free memory and disk, printed as a scenario starts: a machine that runs out
# of either can drop its connection to GitHub, and then no log is left at all.
function Show-Machine {
  try {
    $system = Get-CimInstance Win32_OperatingSystem -OperationTimeoutSec 20 -ErrorAction Stop
    $drives = @([IO.DriveInfo]::GetDrives() | Where-Object { $_.IsReady -and $_.DriveType -eq "Fixed" } | ForEach-Object { "$($_.Name) $([math]::Round($_.AvailableFreeSpace / 1GB, 1)) GB" })
    Write-Host "        free: memory $([math]::Round($system.FreePhysicalMemory / 1MB, 1)) GB, commit $([math]::Round($system.FreeVirtualMemory / 1MB, 1)) GB, $($drives -join ', ')"
  } catch { Write-Host "        free memory and disk could not be read: $($_.Exception.Message)" }
}
