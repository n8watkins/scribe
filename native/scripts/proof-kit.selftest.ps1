# The self-test of the helpers in proof-kit.ps1 that need no window:
# Named-Text, Compare-Boxes, Box-Check, Check-All and Today-Pictures (the
# last against folders it makes in a temporary folder). Tab-To, Tab-Path,
# ShiftTab-To and Wait-Shown drive a real window and are proven by the
# page proofs that use them.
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
$Today = Join-Path $scratch "today"
. (Join-Path $PSScriptRoot "proof-kit.ps1")

$SELFTEST_FAILED = New-Object System.Collections.ArrayList
$SELFTEST_COUNT = 0
function Expect([string]$what, [bool]$ok, [string]$seen = "") {
  $script:SELFTEST_COUNT++
  if ($ok) { Write-Host "ok      $what" } else { Write-Host "FAILED  $what$(if ($seen) { ': ' + $seen })"; [void]$SELFTEST_FAILED.Add($what) }
}
function Last-Check { $report.checks[$report.checks.Count - 1] }
function Reset-Report { $report.checks.Clear(); $report.notes.Clear() }
function Throws([scriptblock]$body) { try { & $body | Out-Null; $false } catch { $true } }

# ---- Named-Text ----
# The escapes are built from [char]92 (a backslash) so this file shows the
# helper's input, whatever wrote it.
$BS = [string][char]92
Expect "Named-Text builds an ellipsis" ((Named-Text ("Export" + $BS + "u2026")) -eq ("Export" + [char]0x2026))
Expect "Named-Text reads upper and lower hex, several escapes" ((Named-Text ("a" + $BS + "u00E9b" + $BS + "u00e9c")) -eq ("a" + [char]0xE9 + "b" + [char]0xE9 + "c"))
Expect "Named-Text leaves text without escapes alone" ((Named-Text 'Choose backup') -eq "Choose backup")
Expect "Named-Text leaves a short escape alone" ((Named-Text 'x\u12') -eq 'x\u12')

# ---- Compare-Boxes ----
# Today's boxes in CSS px, the native ones a little off, at 150%.
$todayBoxes = [ordered]@{
  heading = @(10, 10, 100, 20)
  button = @(200, 10, 80, 28)
  summary = @(10, 60, 75, 18)
  wrapped = @(10, 100, 300, 40)
  scrolled = @(10, 740, 200, 40)
  closed = @(10, 200, 0, 0)
  lost = @(10, 300, 50, 20)
  knownFault = @(10, 400, 50, 20)
}
$nativeBoxes = [ordered]@{
  heading = @(10.5, 10, 100, 20)
  button = @(200, 10, 80, 28.4)
  summary = @(10, 60, 77, 18)
  wrapped = @(10, 100, 300, 52)
  knownFault = @(30, 400, 50, 20)
  nativeOnly = @(10, 500, 50, 20)
}
$rule = { param($t, $n) if ($t[1] -lt 150) { @(0, 1, 2) } else { @(0) } }
$r = Compare-Boxes $nativeBoxes $todayBoxes 1.5 760 @{ summary = @(0, 1, 3); wrapped = $rule } { param($k, $n, $t) if ($k -eq "knownFault") { "today's chip is a known fault (docs/PARITY.md)" } }
Expect "Compare-Boxes compares the boxes both sides have" ($r.compared -eq 4) "compared $($r.compared)"
Expect "Compare-Boxes finds the worst compared edge" ($r.worstDevicePx -eq 0.75 -and $r.worstBox -eq "heading") "$($r.worstDevicePx) ($($r.worstBox))"
Expect "Compare-Boxes keeps a right edge off the record when told (edge subset)" ((@($r.parts.summary.compared) -join ",") -eq "0,1,3" -and $r.parts.summary.apart[2] -eq 3) "compared $(@($r.parts.summary.compared) -join ','), apart $($r.parts.summary.apart -join '/')"
Expect "Compare-Boxes asks an edge rule given today's box" ((@($r.parts.wrapped.compared) -join ",") -eq "0,1,2" -and $r.parts.wrapped.apart[3] -eq 18) "compared $(@($r.parts.wrapped.compared) -join ',')"
Expect "Compare-Boxes measures device pixels (button bottom 0.4 css px at 150%)" ($r.parts.button.apart[3] -eq 0.6) "$($r.parts.button.apart -join '/')"
$excusedNames = @($r.excused | ForEach-Object { $_.box })
Expect "Compare-Boxes excuses a box below the window's bottom" ($excusedNames -contains "scrolled" -and $r.parts.scrolled.excused -like "*below the window's bottom*") "$($r.parts.scrolled.excused)"
Expect "Compare-Boxes excuses a box of no size" ($excusedNames -contains "closed" -and $r.parts.closed.excused -like "*no size*")
Expect "Compare-Boxes excuses a box the page's rule names, with its reason" ($excusedNames -contains "knownFault" -and $r.parts.knownFault.excused -like "*known fault*")
Expect "Compare-Boxes counts exactly three excused" ($r.excused.Count -eq 3) "$($excusedNames -join ', ')"
Expect "Compare-Boxes leaves a box only today's has, in view, unmeasured" (@($r.unmeasured) -contains "lost" -and $r.parts.lost.unmeasured -like "*native page has no such box*")
Expect "Compare-Boxes leaves a box only the native page has unmeasured" (@($r.unmeasured) -contains "nativeOnly" -and $r.parts.nativeOnly.unmeasured -like "*today's page has no such box*")
Expect "Compare-Boxes counts exactly two unmeasured" ($r.unmeasured.Count -eq 2) "$(@($r.unmeasured) -join ', ')"
Expect "Compare-Boxes does not excuse a missing native box by the page's rule" (-not ($excusedNames -contains "lost"))
$r2 = Compare-Boxes ([ordered]@{ a = @(0, 0, 10, 10) }) ([ordered]@{ a = @(0, 0, 10, 10); b = $null }) 1 760
Expect "Compare-Boxes says when neither page has a box" (@($r2.unmeasured) -contains "b" -and $r2.parts.b.unmeasured -eq "neither page has it" -and $r2.compared -eq 1 -and $r2.worstDevicePx -eq 0)
$r3 = Compare-Boxes ([ordered]@{}) ([ordered]@{}) 1 760
Expect "Compare-Boxes of nothing compares nothing" ($r3.compared -eq 0 -and $r3.unmeasured.Count -eq 0)
Expect "Compare-Boxes refuses an edge outside 0 to 3" (Throws { Compare-Boxes ([ordered]@{ a = @(0, 0, 1, 1) }) ([ordered]@{ a = @(0, 0, 1, 1) }) 1 760 @{ a = @(4) } })
Expect "Compare-Boxes refuses an empty edge list" (Throws { Compare-Boxes ([ordered]@{ a = @(0, 0, 1, 1) }) ([ordered]@{ a = @(0, 0, 1, 1) }) 1 760 @{ a = { param($t, $n) @() } } })
Expect "Compare-Boxes refuses a list where a dictionary belongs" (Throws { Compare-Boxes @(1, 2) ([ordered]@{}) 1 760 })
# JSON boxes (what geometry.json and the native geometry give) work as arrays.
$json = '{ "a": [1, 2, 3, 4], "b": [1, 2, 3, 4.5] }' | ConvertFrom-Json
$r4 = Compare-Boxes ([ordered]@{ a = $json.a; b = $json.b }) ([ordered]@{ a = @(1, 2, 3, 4); b = @(1, 2, 3, 4) }) 1 760
Expect "Compare-Boxes takes boxes read from JSON" ($r4.compared -eq 2 -and $r4.worstDevicePx -eq 0.5 -and $r4.worstBox -eq "b") "$($r4.compared), $($r4.worstDevicePx)"

# ---- Box-Check ----
Reset-Report
Box-Check "t-boxes-100" "boxes" $r 4
$c = Last-Check
Expect "Box-Check fails on unmeasured boxes and names them" ($c.result -eq "fail" -and $c.evidence -like "*unmeasured: lost (*" -and $c.evidence -like "*nativeOnly (*") $c.evidence
Expect "Box-Check writes the excused boxes and their reasons" ($c.evidence -like "*excused: scrolled (*" -and $c.evidence -like "*knownFault (today's chip*") $c.evidence
Expect "Box-Check writes the edges a box was compared on" ($c.evidence -like "*summary 0/0/3/0 (edges 0,1,3)*") $c.evidence
$clean = Compare-Boxes ([ordered]@{ a = @(0, 0, 10, 10); b = @(20, 0, 10, 10.6) }) ([ordered]@{ a = @(0, 0, 10, 10); b = @(20, 0, 10, 10) }) 1.5 760
Reset-Report; Box-Check "t-boxes-150" "boxes" $clean 2
$c = Last-Check
Expect "Box-Check passes when every expected box is within the limit" ($c.result -eq "pass" -and $c.proof -eq "L") "$($c.result): $($c.evidence)"
Reset-Report; Box-Check "t-boxes-150" "boxes" $clean 3
$c = Last-Check
Expect "Box-Check fails when fewer boxes were compared than expected" ($c.result -eq "fail" -and $c.evidence -like "*compared 2 boxes of the 3 expected: False*") $c.evidence
Reset-Report; Box-Check "t-boxes-150" "boxes" $clean 1
Expect "Box-Check fails when more boxes were compared than expected" ((Last-Check).result -eq "fail")
Reset-Report; Box-Check "t-boxes-150" "boxes" $clean 2 0.8
$c = Last-Check
Expect "Box-Check fails on an edge over the limit and names its box" ($c.result -eq "fail" -and $c.evidence -like "*worst edge 0.9 device px (b), at most 0.8: False*") $c.evidence
Reset-Report; Box-Check "t-boxes-150" "boxes" $null 2
$c = Last-Check
Expect "Box-Check fails when no boxes were read" ($c.result -eq "fail" -and $c.evidence -like "*boxes were read: False*") $c.evidence
Reset-Report; Box-Check "t-boxes-100" "boxes" $r3 0
Expect "Box-Check of nothing expected and nothing compared passes (the page says 0)" ((Last-Check).result -eq "pass")

# ---- Check-All ----
Reset-Report
Check-All "t-all" "all true" ([ordered]@{ "the list showed" = $true; "Copy said Copied" = @($true, "after 120 ms") }) "12 rows in view"
$c = Last-Check
Expect "Check-All passes when every fact is true, and writes each" ($c.result -eq "pass" -and $c.proof -eq "H" -and $c.evidence -eq "the list showed: True; Copy said Copied: True (after 120 ms); not counted: 12 rows in view") $c.evidence
Reset-Report
Check-All "t-all" "one false" ([ordered]@{ "opened" = $true; "closed again" = $false; "kept the focus" = $false }) "" "K"
$c = Last-Check
Expect "Check-All fails on one false fact and names the unmet first" ($c.result -eq "fail" -and $c.proof -eq "K" -and $c.evidence -like "not met: closed again, kept the focus; opened: True; closed again: False*") $c.evidence
Expect "Check-All refuses a fact that is not a bool" (Throws { Check-All "t-all" "x" ([ordered]@{ "records" = "1-12 of 12" }) })
Expect "Check-All refuses a null fact" (Throws { Check-All "t-all" "x" ([ordered]@{ "found" = $null }) })
Expect "Check-All refuses no facts" (Throws { Check-All "t-all" "x" ([ordered]@{}) })
Reset-Report
Try-Check "H" "t-try" "a fact that is not a bool, inside Try-Check" { Check-All "t-try" "x" ([ordered]@{ "a number" = 3 }) }
Expect "Try-Check turns Check-All's refusal into a failed check" ((Last-Check).result -eq "fail" -and (Last-Check).evidence -like "*not a bool*") (Last-Check).evidence

# ---- Today-Pictures ----
function Make-Page([string]$pct, [string]$page, [switch]$Geometry, [string]$Failed = "") {
  $dir = Join-Path $scratch "today-$pct\$page"
  New-Item -ItemType Directory -Force $dir | Out-Null
  if ($Geometry) { Set-Content (Join-Path $dir "geometry.json") "{}" -Encoding ascii }
  if ($Failed) { Set-Content (Join-Path $dir "capture-failed.txt") $Failed -Encoding ascii }
}
Make-Page "100" "history" -Geometry
Make-Page "150" "your_data" -Geometry -Failed "Error: The page is 960 x 660 at 100%, not 960 x 660 at 150%"
Make-Page "125" "words" -Failed "Error: boom at 125"
Make-Page "100" "about"
foreach ($pct in @("100", "125", "150")) { New-Item -ItemType Directory -Force (Join-Path $scratch "today-$pct") | Out-Null }

Reset-Report; $Today = Join-Path $scratch "today-100"
$got = Today-Pictures "history" 100
Expect "Today-Pictures gives the folder when the pictures are there" ($got -eq (Join-Path $Today "history") -and $report.checks.Count -eq 0) "$got"

Reset-Report; $Today = Join-Path $scratch "today-125"
$got = Today-Pictures "appearance" 125
Expect "Today-Pictures at 125% with no folder notes and records nothing" ($null -eq $got -and $report.checks.Count -eq 0 -and $report.notes.Count -eq 1 -and $report.notes[0] -like "*125%*")

Reset-Report
$got = Today-Pictures "history" 125 -AllScales
Expect "Today-Pictures -AllScales at 125% with no folder fails look and boxes" ($null -eq $got -and $report.checks.Count -eq 2 -and @($report.checks | Where-Object { $_.result -eq "fail" }).Count -eq 2 -and $report.checks[0].id -eq "history-look-125" -and $report.checks[1].id -eq "history-boxes-125") "$(@($report.checks | ForEach-Object { $_.id }) -join ', ')"

Reset-Report
$got = Today-Pictures "words" 125
Expect "Today-Pictures at 125% with a failed capture fails, with the capture's reason" ($null -eq $got -and $report.checks.Count -eq 2 -and $report.checks[0].evidence -like "*boom at 125*") "$(@($report.checks | ForEach-Object { $_.evidence }) -join ' | ')"

Reset-Report; $Today = Join-Path $scratch "today-100"
$got = Today-Pictures "appearance" 100
Expect "Today-Pictures at 100% with no folder fails look and boxes" ($null -eq $got -and @($report.checks | Where-Object { $_.result -eq "fail" }).Count -eq 2 -and $report.checks[0].id -eq "appearance-look-100" -and $report.checks[0].evidence -like "*wrote no folder*") "$(@($report.checks | ForEach-Object { $_.evidence }) -join ' | ')"

Reset-Report
$got = Today-Pictures "about" 100
Expect "Today-Pictures fails a folder with no geometry.json" ($null -eq $got -and $report.checks.Count -eq 2 -and $report.checks[1].evidence -like "*no geometry.json*")

Reset-Report; $Today = Join-Path $scratch "today-150"
$got = Today-Pictures "your_data" 150
Expect "Today-Pictures at 150% with capture-failed.txt fails both checks with its text, even beside geometry.json" ($null -eq $got -and $report.checks.Count -eq 2 -and $report.checks[0].id -eq "your-data-look-150" -and $report.checks[0].title -eq "The Your data page beside today's, at 150%" -and $report.checks[0].evidence -like "*not 960 x 660 at 150%*" -and $report.checks[1].evidence -like "*not 960 x 660 at 150%*") "$(@($report.checks | ForEach-Object { $_.id + ': ' + $_.evidence }) -join ' | ')"

Reset-Report; $Today = ""
Expect "Today-Pictures refuses an empty -Today" (Throws { Today-Pictures "history" 100 })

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
