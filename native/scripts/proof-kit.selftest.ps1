# The self-test of the helpers in proof-kit.ps1 that need no window:
# Named-Text, Wait-Shown (on tests that touch no window), Check-All,
# Request-Write and Request-Taken (on a file held in the delete-pending
# state), and that a script block a page hands in reads the page's
# variables, not a helper's. Tab-To, Tab-Path and ShiftTab-To drive a real
# window and are proven by the page proofs that use them.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\proof-kit.selftest.ps1
#
# Windows PowerShell 5.1, as the proofs run (native-proofs.yml, the shell
# job). Exits 1 when any expectation fails, and says which.
$ErrorActionPreference = "Stop"

$scratch = Join-Path ([IO.Path]::GetTempPath()) ("proof-kit-selftest-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Force $scratch | Out-Null
$out = $scratch
$work = $scratch
$started = Get-Date
$LimitSeconds = 600
$WINDOW_TITLE = "none"
$PAGES = @()
$LOG_NAME = "selftest.log"
$report = [ordered]@{ checks = New-Object System.Collections.ArrayList; notes = New-Object System.Collections.ArrayList }
. (Join-Path $PSScriptRoot "proof-kit.ps1")

$SELFTEST_FAILED = New-Object System.Collections.ArrayList
$SELFTEST_COUNT = 0
function Expect([string]$what, [bool]$ok, [string]$seen = "") {
  $script:SELFTEST_COUNT++
  if ($ok) { Write-Host "ok      $what" } else { Write-Host "FAILED  $what$(if ($seen) { ': ' + $seen })"; [void]$SELFTEST_FAILED.Add($what) }
}
function Last-Check { $report.checks[$report.checks.Count - 1] }
function Reset-Report { $report.checks.Clear(); $report.notes.Clear() }
# Whether the body throws with a message like the pattern; the message is
# kept in $script:THROWN for the failure's text.
function Throws([scriptblock]$body, [string]$like) {
  $script:THROWN = "(nothing thrown)"
  try { & $body | Out-Null; $false } catch { $script:THROWN = $_.Exception.Message; $script:THROWN -like $like }
}

# ---- Named-Text ----
# The escapes are built from [char]92 (a backslash) so this file shows the
# helper's input, whatever wrote it.
$BS = [string][char]92
Expect "Named-Text builds an ellipsis" ((Named-Text ("Export" + $BS + "u2026")) -eq ("Export" + [char]0x2026))
Expect "Named-Text reads upper and lower hex, several escapes" ((Named-Text ("a" + $BS + "u00E9b" + $BS + "u00e9c")) -eq ("a" + [char]0xE9 + "b" + [char]0xE9 + "c"))
Expect "Named-Text leaves text without escapes alone" ((Named-Text 'Choose backup') -eq "Choose backup")
Expect "Named-Text leaves a short escape alone" ((Named-Text ('x' + $BS + 'u12')) -eq ('x' + $BS + 'u12'))

# ---- Wait-Shown (tests that touch no window) ----
Expect "Wait-Shown gives true when the test comes true" ((Wait-Shown $null { param($w) $true } "at once" 2) -eq $true)
$script:waitTries = 0
Expect "Wait-Shown asks again until the test comes true" ((Wait-Shown $null { param($w) $script:waitTries++; [bool]($script:waitTries -ge 3) } "on the third try" 5) -eq $true -and $script:waitTries -eq 3) "tries: $script:waitTries"
$shownBefore = Get-Date
$never = Wait-Shown $null { param($w) $false } "never" 1
Expect "Wait-Shown gives false when the time is up" ($never -eq $false -and ((Get-Date) - $shownBefore).TotalSeconds -ge 1)
$script:waitTries = 0
Reset-Report
# 3 s, not 1: the first exception thrown in a fresh Windows PowerShell can
# take a second on a busy runner, which left one attempt, all of them
# thrown (a failure seen on the Local AI page's run, 2026-12-09).
$mixed = Wait-Shown $null { param($w) $script:waitTries++; if ($script:waitTries -eq 1) { throw "the row went away" }; $false } "some tries threw" 3
$logged = Get-Content -Raw (Join-Path $out $LOG_NAME)
Expect "Wait-Shown counts an exception as not yet, and logs the last one" ($mixed -eq $false -and $script:waitTries -ge 2 -and $logged -like "*not shown within 3 s: some tries threw (1 of * attempts threw; the last: the row went away)*") "tries: $script:waitTries"
Expect "Wait-Shown throws the last exception when every try threw" (Throws { Wait-Shown $null { param($w) throw "no such element" } "always throws" 1 } "*every one of * attempts threw; the last: no such element*") $script:THROWN
Expect "Wait-Shown refuses a test that gives a value leaked into the pipeline" (Throws { Wait-Shown $null { param($w) "leaked"; $true } "two values" 1 } "*gave String, Boolean, not one bool*") $script:THROWN
Expect "Wait-Shown refuses a test that gives an element, not a bool" (Throws { Wait-Shown $null { param($w) Get-Date } "an object" 1 } "*gave DateTime, not one bool*") $script:THROWN
Expect "Wait-Shown refuses a test that gives nothing" (Throws { Wait-Shown $null { param($w) } "nothing" 1 } "*gave nothing, not one bool*") $script:THROWN

# ---- a page's script block reads the page's variables (lesson 2) ----
# Named like the helper's old parameters: a block a helper runs must see
# these, not the helper's own.
$h = "the page's h"; $test = "the page's test"; $what = "the page's what"; $seconds = "the page's seconds"
$script:seenInWait = ""
[void](Wait-Shown $null { param($w) $script:seenInWait = "$h|$test|$what|$seconds"; $true } "scope" 1)
Expect "Wait-Shown's test reads the page's `$h, `$test, `$what and `$seconds" ($script:seenInWait -eq "the page's h|the page's test|the page's what|the page's seconds") $script:seenInWait

# ---- Check-All ----
Reset-Report
Check-All "t-all" "all true" ([ordered]@{ "the list showed" = $true; "Copy said Copied" = @($true, "after 120 ms") }) "12 rows in view"
$c = Last-Check
Expect "Check-All passes when every fact is true, and writes each" ($c.result -eq "pass" -and $c.proof -eq "H" -and $c.evidence -eq "the list showed: True; Copy said Copied: True (after 120 ms); not counted: 12 rows in view") $c.evidence
Reset-Report
Check-All "t-all" "one false" ([ordered]@{ "opened" = $true; "closed again" = $false; "kept the focus" = $false }) "" "K"
$c = Last-Check
Expect "Check-All fails on one false fact and names the unmet first" ($c.result -eq "fail" -and $c.proof -eq "K" -and $c.evidence -like "not met: closed again, kept the focus; opened: True; closed again: False*") $c.evidence
Expect "Check-All refuses a fact that is not a bool" (Throws { Check-All "t-all" "x" ([ordered]@{ "records" = "1-12 of 12" }) } "*'records' is String, not a bool*") $script:THROWN
Expect "Check-All refuses a null fact" (Throws { Check-All "t-all" "x" ([ordered]@{ "found" = $null }) } "*'found' is null*") $script:THROWN
Expect "Check-All refuses two bools from an array filter as (bool, detail)" (Throws { Check-All "t-all" "x" ([ordered]@{ "all on" = @($true, $true) }) } "*'all on' is an array of Boolean, Boolean*") $script:THROWN
Expect "Check-All refuses no facts" (Throws { Check-All "t-all" "x" ([ordered]@{}) } "*has no facts*") $script:THROWN
Reset-Report
Try-Check "H" "t-try" "a fact that is not a bool, inside Try-Check" { Check-All "t-try" "x" ([ordered]@{ "a number" = 3 }) }
Expect "Try-Check turns Check-All's refusal into a failed check" ((Last-Check).result -eq "fail" -and (Last-Check).evidence -like "*not a bool*") (Last-Check).evidence

# ---- Request-Write and Request-Taken (lesson 26) ----
# A file being deleted: a handle with the classic delete disposition keeps
# its name in the folder, "delete pending", as the shell's remove_file does
# for a moment, until the handle closes.
Add-Type @"
using System;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class PkDelete {
  [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
  static extern SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);
  [DllImport("kernel32.dll", SetLastError = true)]
  static extern bool SetFileInformationByHandle(SafeFileHandle handle, int infoClass, ref byte info, uint size);
  public static SafeFileHandle Pending(string path) {
    // DELETE access, every share mode, OPEN_EXISTING.
    SafeFileHandle h = CreateFileW(path, 0x00010000, 7, IntPtr.Zero, 3, 0, IntPtr.Zero);
    if (h.IsInvalid) throw new System.ComponentModel.Win32Exception();
    byte delete = 1; // FileDispositionInfo (4), DeleteFile = TRUE
    if (!SetFileInformationByHandle(h, 4, ref delete, 1)) { h.Dispose(); throw new System.ComponentModel.Win32Exception(); }
    return h;
  }
}
"@
$requestFile = Join-Path $scratch "frame-request.txt"
Expect "Request-Taken: no request file is taken" ((Request-Taken $requestFile) -eq $true)
$written = Request-Write $requestFile "page Words"
Expect "Request-Write leaves the whole line in the request file and nothing beside it" ($written -eq $true -and [IO.File]::ReadAllText($requestFile) -eq "page Words" -and -not (Test-Path "$requestFile.tmp")) "$([IO.File]::ReadAllText($requestFile))"
Expect "Request-Taken: a request file still there is not taken" ((Request-Taken $requestFile) -eq $false)
$pending = [PkDelete]::Pending($requestFile)
try {
  $testPath = try { "gave $(Test-Path $requestFile)" } catch { "threw '$($_.Exception.Message)'" }
  Write-Host "note    Test-Path on a request file being deleted $testPath (runs 48253344167 and 48217455090 stopped on it)"
  Expect "Request-Taken does not throw on a request file being deleted" (-not (Throws { Request-Taken $requestFile } "*")) $script:THROWN
  $script:requestRefused = ""
  $script:refusedAnswer = $null
  Expect "Request-Write does not throw while the old request's deletion is pending" (-not (Throws { $script:refusedAnswer = Request-Write $requestFile "page Home" } "*")) $script:THROWN
  Expect "Request-Write answers false and keeps the refusal while the deletion is pending" ($script:refusedAnswer -eq $false -and $script:requestRefused -ne "") "answer '$($script:refusedAnswer)', refusal '$($script:requestRefused)'"
} finally { $pending.Dispose() }
Expect "Request-Taken: a deleted request file is taken" ((Request-Taken $requestFile) -eq $true)
Expect "Request-Write moves the next request in once the deletion is done" ((Request-Write $requestFile "page Home") -eq $true -and [IO.File]::ReadAllText($requestFile) -eq "page Home")
Remove-Item $requestFile

# ---- every proof script is ASCII (lesson 1) ----
foreach ($file in (Get-ChildItem $PSScriptRoot -Filter *.ps1)) {
  $bytes = [IO.File]::ReadAllBytes($file.FullName)
  $at = -1; for ($i = 0; $i -lt $bytes.Length; $i++) { if ($bytes[$i] -gt 127) { $at = $i; break } }
  $line = if ($at -ge 0) { @($bytes[0..$at] | Where-Object { $_ -eq 10 }).Count + 1 } else { 0 }
  Expect "$($file.Name) is ASCII" ($at -lt 0) "a byte over 127 on line $line"
}

Remove-Item -Recurse -Force $scratch
Write-Host ""
Write-Host "$SELFTEST_COUNT expectations, $($SELFTEST_FAILED.Count) failed (Windows PowerShell $($PSVersionTable.PSVersion))"
if ($SELFTEST_FAILED.Count) { foreach ($f in $SELFTEST_FAILED) { Write-Host "FAILED  $f" }; exit 1 }
exit 0
