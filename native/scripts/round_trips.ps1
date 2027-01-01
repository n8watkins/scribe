# Whether the native shell's memory levels off as the user moves between
# the main window's pages, or keeps growing: many round trips across every
# page on main, on the release exe's real window with its fixture engines
# (`--frame-proof`), on a hosted Windows runner.
#
# A round trip opens every page once and ends on Home: History, Hotkeys,
# Words, Dictation, General, Local AI, GitHub backup, Assistants, Stats,
# Transcribe a file, Microphone, Models & language, Developer, Appearance, Your data,
# About, Home. Pages are opened
# by proof request (`page <label>`, native/src/window.rs read_requests), not
# by a click found through UI Automation, so no accessibility client is
# attached to the window during the trips.
#
# Every few trips it samples the private working set and the commit
# (proof-kit.ps1, Sample) and the bytes the shell's own Rust allocations
# hold (the `heap` request, native/src/heap.rs), on Home with the pointer
# away; after the last trip it closes the window (WM_CLOSE, as Alt+F4 and
# the title bar's Close ask; to the tray in a proof run) and samples again.
#
#   M  plain: the trips with no UI Automation at all; judged: from trip 10 to
#      the last trip the private working set, the commit and the Rust heap
#      grow by at most their limits below, and closed it is at most
#      $RT_CLOSED_MB.
#   M  reader, with -Reader only (the nightly run and a manual one):
#      $ReaderTrips of the same trips on a shell of its own with one UI
#      Automation walk of the window each trip (a different page each time),
#      the way a screen reader keeps the window's accessibility tree built;
#      its memory is report only, beside the plain series.
#
# Each sample also counts the font files mapped into the shell (Maps,
# below), which says whether Slint's font cache can grow with the trips.
#
# For a throwaway CI runner only: it takes the screen.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\round_trips.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out round-trips-out [-Reader]
#
# Writes to -Out: report.json (every check with its evidence, and each
# series), round_trips.log and the shells' logs. Exits 1 when a check
# failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "round-trips-out",
  [int]$Trips = 40,
  # The reader pass too.
  [switch]$Reader,
  # #285 measured 100; 40 keeps the shared job short, and its growth from
  # trip 10 to 40 is in the report.
  [int]$ReaderTrips = 40,
  [int]$Every = 5,
  [switch]$ReportOnly,
  [int]$LimitSeconds = 3000
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "round_trips.ps1 takes the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-round-trips-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Timeline", "Stats", "Transcribe a file", "Dictation", "Words", "Microphone", "Listening", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
$LOG_NAME = "round_trips.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  plain = New-Object System.Collections.ArrayList
  reader = New-Object System.Collections.ArrayList
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# One trip: every page on main, ending on Home (the page labels of
# native/src/nav.rs). Developer is in the sidebar once `developer on`.
$RT_TRIP = @("History", "Hotkeys", "Words", "Dictation", "General", "Local AI", "GitHub backup", "Assistants",
  "Timeline", "Stats", "Transcribe a file", "Microphone", "Listening", "Models & language", "Developer", "Appearance", "Your data", "About", "Home")

# The judged limits, in MB, for the growth from trip 10 to the last trip,
# set from the measured plateau with small headroom (#285 has the series;
# run 48473770786 on the segment heap, 48468912159 on the classic heap):
#
#   private working set  measured -0.81 and -0.56; Windows trims it between
#                        samples, so one sample sits up to 1.2 MB from the
#                        next on a flat series: 1.0.
#   commit               measured +0.05 and +0.33, samples within 0.31 of
#                        each other: 0.6. The working set alone misses a slow
#                        leak (the reader pass grew 1.59 MB of commit from
#                        trip 10 to 40 while its working set moved 0.14).
#   Rust heap            measured +0.04 and +0.03, exact (src/heap.rs):
#                        0.15; the reader pass grew 0.21.
#
# Closed is the window-closed limit every page proof shares.
$RT_GROWTH_MB = 1.0
$RT_COMMIT_GROWTH_MB = 0.6
$RT_HEAP_GROWTH_MB = 0.15
$RT_CLOSED_MB = 8

# The font files mapped into a process, one view per mapping: fontique
# memory-maps each font file it loads (source_cache.rs, load_blob), and
# Slint's software renderer keeps every blob it drew with for good in
# SWASH_FONTS (fonts/systemfonts.rs), keyed by the blob's id. A blob made
# again for a font already loaded would be one more view here, so the count
# says whether that map can grow with the trips. Gives "views|files".
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public static class Maps {
  [StructLayout(LayoutKind.Sequential)] struct MBI { public IntPtr Base, AllocBase; public uint AllocProtect; public IntPtr Size; public uint State, Protect, Type; }
  [DllImport("kernel32.dll", SetLastError=true)] static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll")] static extern IntPtr VirtualQueryEx(IntPtr p, IntPtr a, out MBI m, IntPtr len);
  [DllImport("psapi.dll", CharSet=CharSet.Unicode)] static extern uint GetMappedFileNameW(IntPtr p, IntPtr a, StringBuilder s, uint n);
  public static string Fonts(uint pid) {
    IntPtr p = OpenProcess(0x0410, false, pid);
    if (p == IntPtr.Zero) return "-1|";
    int views = 0; var files = new System.Collections.Generic.SortedSet<string>();
    try {
      long a = 0; MBI m;
      while (VirtualQueryEx(p, new IntPtr(a), out m, (IntPtr)Marshal.SizeOf(typeof(MBI))) != IntPtr.Zero) {
        if (m.Type == 0x40000 && m.State == 0x1000 && m.Base == m.AllocBase) {
          var s = new StringBuilder(1024);
          if (GetMappedFileNameW(p, m.Base, s, 1024) > 0) {
            var n = s.ToString(); var l = n.ToLowerInvariant();
            if (l.EndsWith(".ttf") || l.EndsWith(".ttc") || l.EndsWith(".otf")) { views++; files.Add(n.Substring(n.LastIndexOf('\\') + 1)); }
          }
        }
        long next = m.Base.ToInt64() + m.Size.ToInt64();
        if (next <= a) break; a = next;
      }
    } finally { CloseHandle(p); }
    return views + "|" + String.Join(", ", files);
  }
}
"@

# A memory sample with the Rust heap beside Windows' figures (as models.ps1
# does), the font files mapped, and the trip it was taken after.
function Heap-Sample([string]$rtPoint, [int]$rtTrip) {
  $rtM = Sample $rtPoint
  Request "heap"
  $rtBytes = Answer
  $rtM.heapMb = if ($rtBytes -match '^\d+$') { [math]::Round([double]$rtBytes / 1MB, 2) } else { $null }
  Request "heap detail"
  $rtM.heapDetail = Answer
  Log "heap detail, ${rtPoint}: $($rtM.heapDetail)"
  $rtFonts = [Maps]::Fonts([uint32]$script:proc.Id).Split("|", 2)
  $rtM.fontViews = [int]$rtFonts[0]
  $rtM.fontFiles = $rtFonts[1]
  $rtM.trip = $rtTrip
  $rtM.seconds = [int]((Get-Date) - $started).TotalSeconds
  Log "memory, ${rtPoint}: $($rtM.heapMb) MB Rust heap, $($rtM.threads) threads, $($rtM.handles) handles, $($rtM.fontViews) font views ($($rtM.fontFiles))"
  $rtM
}
function Series-Said($rtSeries) {
  ($rtSeries | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB (commit $($_.privateBytesMb) MB, Rust heap $($_.heapMb) MB, $($_.handles) handles, $($_.fontViews) font views)" }) -join "; "
}
# The sample taken after a trip, from a series.
function At-Trip($rtSeries, [int]$rtTrip) { @($rtSeries | Where-Object { $_.trip -eq $rtTrip -and $_.windowExists }) | Select-Object -First 1 }

# What the shell's log says of the page requests: how many it took, and how
# many pages it refused to open.
function Page-Log {
  $rtFiles = @(Get-ChildItem (Join-Path $script:dataDir "logs") -Filter *.log -ErrorAction SilentlyContinue)
  $rtLines = @(foreach ($rtF in $rtFiles) { Get-Content $rtF.FullName })
  [ordered]@{
    taken = @($rtLines | Where-Object { $_ -match "Proof run: page " }).Count
    refused = @($rtLines | Where-Object { $_ -match "is not in the sidebar; staying put" }).Count
  }
}

# One UI Automation walk of the whole window (the reader pass), then every
# element the walk got let go, so the client holds none when memory is
# sampled.
function Reader-Walk($rtWindow) {
  $rtAll = @(All-Els $rtWindow)
  $rtCount = $rtAll.Count
  foreach ($rtE in $rtAll) { try { [void]$rtE.Current.Name } catch {} }
  $rtAll = $null
  Release-Client
  $rtCount
}
function Release-Client {
  [GC]::Collect(); [GC]::WaitForPendingFinalizers(); [GC]::Collect()
}

# A shell of its own, the trips and the series. With -rtReader, one UI
# Automation walk each trip, on the trip's page in turn.
function Run-Trips([string]$rtName, $rtSeries, [int]$rtCount, [switch]$rtReader) {
  Start-Shell $rtName
  $rtH = Wait-Window; Start-Sleep -Seconds 3
  [void](Bring-Front $rtH); Mouse-Away
  Request "developer on"
  # Slint's glyph cache to its working size first (native/src/glyph_warm.rs):
  # left to the trips, its storage doubled by 0.2 MB at a trip no one could
  # predict (3 of 55 runs from Dec 10 to 13), and that step was judged as
  # growth.
  Request "glyphs warm"
  $rtWarm = Wait-Until "the glyph warm-up's answer" { $rtA = Answer; if ($rtA) { $rtA } } 60
  if ($rtWarm -notmatch '^warmed ') { throw "the glyph warm-up did not draw: '$rtWarm'" }
  Note "$($rtName): glyph cache warm-up: $rtWarm"
  Request "page Home"
  Start-Sleep -Seconds 2
  [void]$rtSeries.Add((Heap-Sample "$($rtName): window open on Home, before the trips" 0))
  $rtWalked = New-Object System.Collections.ArrayList
  for ($rtTrip = 1; $rtTrip -le $rtCount; $rtTrip++) {
    if (((Get-Date) - $started).TotalSeconds -gt $LimitSeconds) { throw "over the time limit at trip $rtTrip of the $rtName pass" }
    $rtWalkAt = if ($rtReader) { $RT_TRIP[($rtTrip - 1) % $RT_TRIP.Count] } else { "" }
    foreach ($rtPage in $RT_TRIP) {
      Request "page $rtPage"
      if ($rtPage -eq $rtWalkAt) { [void]$rtWalked.Add("$rtPage $(Reader-Walk $rtH)") }
    }
    if ($rtTrip -eq 1 -or $rtTrip % $Every -eq 0) {
      Mouse-Away; Start-Sleep -Seconds 2
      [void]$rtSeries.Add((Heap-Sample "$($rtName): after trip $rtTrip (Home open)" $rtTrip))
    }
  }
  [void][W]::PostMessage($rtH, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
  [void](Wait-Shown $rtH { param($w) [bool](-not (Window-Shown)) } "the window to close" 15)
  Start-Sleep -Seconds 5
  [void]$rtSeries.Add((Heap-Sample "$($rtName): window closed, 5 s after trip $rtCount" ($rtCount + 1)))
  if ($rtReader) { Note "reader pass walks (page, elements read), the first trip of each page: $(@($rtWalked | Select-Object -First $RT_TRIP.Count) -join '; ')" }
  # Its log is read once it has ended, so every line is written.
  Stop-Shell
  $rtPages = Page-Log
  [ordered]@{ pages = $rtPages; walks = $rtWalked.Count }
}

function Growth($rtSeries, [int]$rtFrom, [int]$rtTo, [string]$rtField) {
  $rtA = At-Trip $rtSeries $rtFrom; $rtB = At-Trip $rtSeries $rtTo
  if (-not $rtA -or -not $rtB -or $null -eq $rtA.$rtField -or $null -eq $rtB.$rtField) { return $null }
  [math]::Round($rtB.$rtField - $rtA.$rtField, 2)
}

function Run-Proofs {
  $rtWant = $Trips * $RT_TRIP.Count + 1
  $title = "Memory over $Trips round trips across every page with no UI Automation: levels off, and closed after"
  Try-Check "M" "round-trips" $title {
    $got = Run-Trips "plain" $report.plain $Trips
    $series = $report.plain
    $closed = $series[$series.Count - 1]
    $growth = Growth $series 10 $Trips "privateWorkingSetMb"
    $heapGrowth = Growth $series 10 $Trips "heapMb"
    $commitGrowth = Growth $series 10 $Trips "privateBytesMb"
    Check-All "round-trips" $title ([ordered]@{
      "every page request was taken" = @([bool]($got.pages.taken -ge $rtWant), "$($got.pages.taken) taken of $rtWant")
      "no page was refused" = @([bool]($got.pages.refused -eq 0), "$($got.pages.refused) refused")
      "from trip 10 to trip $Trips the private working set grew at most $RT_GROWTH_MB MB" = @([bool]($null -ne $growth -and $growth -le $RT_GROWTH_MB), "$growth MB")
      "from trip 10 to trip $Trips the commit grew at most $RT_COMMIT_GROWTH_MB MB" = @([bool]($null -ne $commitGrowth -and $commitGrowth -le $RT_COMMIT_GROWTH_MB), "$commitGrowth MB")
      "from trip 10 to trip $Trips the Rust heap grew at most $RT_HEAP_GROWTH_MB MB" = @([bool]($null -ne $heapGrowth -and $heapGrowth -le $RT_HEAP_GROWTH_MB), "$heapGrowth MB")
      "closed after the trips: at most $RT_CLOSED_MB MB" = @([bool]($null -ne $closed.privateWorkingSetMb -and $closed.privateWorkingSetMb -le $RT_CLOSED_MB), "$($closed.privateWorkingSetMb) MB")
      "the window gone after closing" = [bool](-not $closed.windowExists)
    }) (Series-Said $series) "M"
  }

  # Report only: with a client walking the tree it climbs steadily (#285:
  # about 47 KB of commit and 5 KB of Rust heap a trip, to trip 100).
  if ($Reader) {
    $title = "Memory over $ReaderTrips round trips with a UI Automation walk each trip (report only)"
    Try-Check "M" "round-trips-reader" $title {
      $got = Run-Trips "reader" $report.reader $ReaderTrips -rtReader
      $series = $report.reader
      $closed = $series[$series.Count - 1]
      $readerWant = $ReaderTrips * $RT_TRIP.Count + 1
      Check-All "round-trips-reader" $title ([ordered]@{
        "every page request was taken" = @([bool]($got.pages.taken -ge $readerWant), "$($got.pages.taken) taken of $readerWant")
        "one walk each trip" = @([bool]($got.walks -eq $ReaderTrips), "$($got.walks) walks")
        "the window gone after closing" = [bool](-not $closed.windowExists)
      }) ("from trip 10 to trip ${Trips}: $(Growth $series 10 $Trips 'privateWorkingSetMb') MB private working set, $(Growth $series 10 $Trips 'privateBytesMb') MB commit, $(Growth $series 10 $Trips 'heapMb') MB Rust heap; from trip $Trips to trip ${ReaderTrips}: $(Growth $series $Trips $ReaderTrips 'privateWorkingSetMb') MB private working set, $(Growth $series $Trips $ReaderTrips 'privateBytesMb') MB commit, $(Growth $series $Trips $ReaderTrips 'heapMb') MB Rust heap; " + (Series-Said $series)) "M"
    }
  } else {
    Note "the reader pass (a UI Automation walk each trip, report only) did not run: it is left to the nightly run (-Reader)"
  }

  # Both series side by side in the log, for the pull request's table.
  Log "trip | plain working set | plain commit | plain Rust heap | plain font views | reader working set | reader commit | reader Rust heap | reader font views"
  $rtRows = @(@($report.plain) + @($report.reader) | ForEach-Object { $_.trip } | Sort-Object -Unique)
  foreach ($t in $rtRows) {
    $p = @($report.plain | Where-Object { $_.trip -eq $t }) | Select-Object -First 1
    $r = @($report.reader | Where-Object { $_.trip -eq $t }) | Select-Object -First 1
    $said = if ($p -and $p.trip -gt $Trips) { "plain closed" } elseif ($r -and $r.trip -gt $ReaderTrips) { "reader closed" } else { "$t" }
    Log ("{0} | {1} | {2} | {3} | {4} | {5} | {6} | {7} | {8}" -f $said, $p.privateWorkingSetMb, $p.privateBytesMb, $p.heapMb, $p.fontViews, $r.privateWorkingSetMb, $r.privateBytesMb, $r.heapMb, $r.fontViews)
  }
}

# ---- the run ---------------------------------------------------------------------
try {
  $os = Get-CimInstance Win32_OperatingSystem
  $report.machine.os = "$($os.Caption) $($os.Version)"
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null; Start-Sleep -Seconds 2 } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
  $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $report.machine.screen = "$($screen.Width)x$($screen.Height)"
  Log "machine: $($report.machine.os), screen $($report.machine.screen)"
  Run-Proofs
}
catch {
  Note "the run stopped: $($_.Exception.Message) at $($_.InvocationInfo.PositionMessage)"
  $report.stopped = "$($_.Exception.Message)"
}
finally {
  try { if ($script:proc) { Stop-Shell } } catch {}
  Save-Report
}

$failed = @($report.checks | Where-Object { $_.result -eq "fail" })
$notRun = @($report.checks | Where-Object { $_.result -eq "not-run" })
Log "$($report.checks.Count) checks: $(@($report.checks | Where-Object { $_.result -eq 'pass' }).Count) passed, $($failed.Count) failed, $($notRun.Count) not run"
foreach ($f in $failed) { Log "FAILED $($f.proof) $($f.id): $($f.evidence)" }
if ($report.stopped) { Log "the run stopped early: $($report.stopped)"; if (-not $ReportOnly) { exit 1 } }
if ($failed.Count -and -not $ReportOnly) { exit 1 }
exit 0
