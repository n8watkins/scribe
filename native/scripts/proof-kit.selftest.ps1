# The self-test of the helpers in proof-kit.ps1 that need no window:
# Named-Text, Wait-Shown (on tests that touch no window), Compare-Boxes,
# Box-Check, Check-All and Today-Pictures (the last against folders it
# makes in a temporary folder), Request-Write and Request-Taken (on a file
# held in the delete-pending state), and that a script block a page hands in
# reads the page's variables, not a helper's. Tab-To, Tab-Path and
# ShiftTab-To drive a real window and are proven by the page proofs that
# use them.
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
function Reset-Report { $report.checks.Clear(); $report.notes.Clear(); $report.Remove("notCompared") }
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
  underSummary = @(10, 450, 50, 20)
}
$nativeBoxes = [ordered]@{
  heading = @(10.5, 10, 100, 20)
  button = @(200, 10, 80, 28.4)
  summary = @(10, 60, 77, 18)
  wrapped = @(10, 100, 300, 52)
  knownFault = @(30, 400, 50, 20)
  nativeOnly = @(10, 500, 50, 20)
}
$rule = { param($k, $n, $t) if ($t[1] -lt 150) { @(0, 1, 2) } else { @(0) } }
$excuser = { param($k, $n, $t)
  if ($k -eq "knownFault") { "today's chip is a known fault (docs/PARITY.md)" }
  elseif ($k -eq "underSummary" -and $null -eq $n) { "below the closed summary, which the native page does not build" }
}
$r = Compare-Boxes $nativeBoxes $todayBoxes 1.5 760 @{ summary = @(0, 1, 3); wrapped = $rule } $excuser
Expect "Compare-Boxes compares the boxes both sides have" ($r.compared -eq 4) "compared $($r.compared)"
Expect "Compare-Boxes finds the worst compared edge" ($r.worstDevicePx -eq 0.75 -and $r.worstBox -eq "heading") "$($r.worstDevicePx) ($($r.worstBox))"
Expect "Compare-Boxes keeps a right edge off the record when told (edge subset)" ((@($r.parts.summary.compared) -join ",") -eq "0,1,3" -and $r.parts.summary.apart[2] -eq 3) "compared $(@($r.parts.summary.compared) -join ','), apart $($r.parts.summary.apart -join '/')"
Expect "Compare-Boxes asks an edge rule given (name, native, today)" ((@($r.parts.wrapped.compared) -join ",") -eq "0,1,2" -and $r.parts.wrapped.apart[3] -eq 18) "compared $(@($r.parts.wrapped.compared) -join ',')"
Expect "Compare-Boxes measures device pixels (button bottom 0.4 css px at 150%)" ($r.parts.button.apart[3] -eq 0.6) "$($r.parts.button.apart -join '/')"
$excusedNames = @($r.excused | ForEach-Object { $_.box })
Expect "Compare-Boxes excuses a box below the window's bottom" ($excusedNames -contains "scrolled" -and $r.parts.scrolled.excused -like "*below the window's bottom*") "$($r.parts.scrolled.excused)"
Expect "Compare-Boxes excuses a box of no size" ($excusedNames -contains "closed" -and $r.parts.closed.excused -like "*no size*")
Expect "Compare-Boxes excuses a box both sides have when the page's excuse gives a reason" ($excusedNames -contains "knownFault" -and $r.parts.knownFault.excused -like "*known fault*")
Expect "Compare-Boxes records the page's excuse for a missing native box, with its reason" ($excusedNames -contains "underSummary" -and $r.parts.underSummary.excused -like "*closed summary*")
Expect "Compare-Boxes counts exactly four excused" ($r.excused.Count -eq 4) "$($excusedNames -join ', ')"
Expect "Compare-Boxes leaves a missing native box the excuse does not name unmeasured" (@($r.unmeasured) -contains "lost" -and $r.parts.lost.unmeasured -like "*native page has no such box*")
Expect "Compare-Boxes leaves a box only the native page has unmeasured" (@($r.unmeasured) -contains "nativeOnly" -and $r.parts.nativeOnly.unmeasured -like "*today's page has no such box*")
Expect "Compare-Boxes counts exactly two unmeasured" ($r.unmeasured.Count -eq 2) "$(@($r.unmeasured) -join ', ')"
$r2 = Compare-Boxes ([ordered]@{ a = @(0, 0, 10, 10) }) ([ordered]@{ a = @(0, 0, 10, 10); b = $null }) 1 760
Expect "Compare-Boxes says when neither page has a box" (@($r2.unmeasured) -contains "b" -and $r2.parts.b.unmeasured -eq "neither page has it" -and $r2.compared -eq 1 -and $r2.worstDevicePx -eq 0)
$r3 = Compare-Boxes ([ordered]@{}) ([ordered]@{}) 1 760
Expect "Compare-Boxes of nothing compares nothing" ($r3.compared -eq 0 -and $r3.unmeasured.Count -eq 0)
$bad = Compare-Boxes ([ordered]@{ nan = @(0, [double]::NaN, 10, 10); inf = @(0, 0, [double]::PositiveInfinity, 10); short = @(0, 0, 10); text = @(0, "wide", 10, 10); ok = @(0, 0, 10, 10) }) ([ordered]@{ nan = @(0, 0, 10, 10); inf = @(0, 0, 10, 10); short = @(0, 0, 10, 10); text = @(0, 0, 10, 10); ok = @(0, 0, 10, 10); todayNan = @(0, 0, [double]::NaN, 10) }) 1 760
Expect "Compare-Boxes leaves a box with NaN, an infinity, too few numbers or text unmeasured, never compared at 0" ($bad.compared -eq 1 -and $bad.unmeasured.Count -eq 5 -and $bad.parts.nan.unmeasured -like "*not finite*" -and $bad.parts.todayNan.unmeasured -like "today's box*") "compared $($bad.compared), unmeasured $(@($bad.unmeasured) -join ', ')"
Expect "Compare-Boxes refuses an edge outside 0 to 3" (Throws { Compare-Boxes ([ordered]@{ a = @(0, 0, 1, 1) }) ([ordered]@{ a = @(0, 0, 1, 1) }) 1 760 @{ a = @(4) } } "*edges to compare for 'a'*") $script:THROWN
Expect "Compare-Boxes refuses an empty edge list" (Throws { Compare-Boxes ([ordered]@{ a = @(0, 0, 1, 1) }) ([ordered]@{ a = @(0, 0, 1, 1) }) 1 760 @{ a = { param($k, $n, $t) @() } } } "*edges to compare for 'a' are ''*") $script:THROWN
Expect "Compare-Boxes refuses a list where a dictionary belongs" (Throws { Compare-Boxes @(1, 2) ([ordered]@{}) 1 760 } "*takes dictionaries of boxes*") $script:THROWN
Expect "Compare-Boxes refuses an excuse that gives a bool, not a reason" (Throws { Compare-Boxes ([ordered]@{ a = @(0, 0, 1, 1) }) ([ordered]@{ a = @(0, 0, 1, 1) }) 1 760 @{} { param($k, $n, $t) $true } } "*excuse for 'a' gave Boolean, not one reason string*") $script:THROWN
# JSON boxes (what geometry.json and the native geometry give) work as arrays.
$json = '{ "a": [1, 2, 3, 4], "b": [1, 2, 3, 4.5] }' | ConvertFrom-Json
$r4 = Compare-Boxes ([ordered]@{ a = $json.a; b = $json.b }) ([ordered]@{ a = @(1, 2, 3, 4); b = @(1, 2, 3, 4) }) 1 760
Expect "Compare-Boxes takes boxes read from JSON" ($r4.compared -eq 2 -and $r4.worstDevicePx -eq 0.5 -and $r4.worstBox -eq "b") "$($r4.compared), $($r4.worstDevicePx)"

# ---- a page's script block reads the page's variables (lesson 2) ----
# Named like the helpers' old parameters: a block a helper runs must see
# these, not the helper's own.
$native = "the page's native"; $fac = "the page's fac"; $height = "the page's height"; $edgesFor = "the page's edgesFor"
$excuse = "the page's excuse"; $h = "the page's h"; $test = "the page's test"; $what = "the page's what"; $seconds = "the page's seconds"
$script:seenInBlocks = @()
$peek = { param($k, $n, $t) $script:seenInBlocks += "$Today|$native|$fac|$height|$edgesFor|$excuse"; "" }
$peekEdges = { param($k, $n, $t) $script:seenInBlocks += "$Today|$native|$fac|$height|$edgesFor|$excuse"; @(0, 1, 2, 3) }
[void](Compare-Boxes ([ordered]@{ a = @(0, 0, 1, 1) }) ([ordered]@{ a = @(0, 0, 1, 1) }) 1 760 @{ a = $peekEdges } $peek)
$want = "$Today|the page's native|the page's fac|the page's height|the page's edgesFor|the page's excuse"
Expect "Compare-Boxes' blocks read the page's `$Today, `$native, `$fac, `$height, `$edgesFor and `$excuse" ($script:seenInBlocks.Count -eq 2 -and @($script:seenInBlocks | Where-Object { $_ -ne $want }).Count -eq 0) ($script:seenInBlocks -join " / ")
$script:seenInWait = ""
[void](Wait-Shown $null { param($w) $script:seenInWait = "$h|$test|$what|$seconds"; $true } "scope" 1)
Expect "Wait-Shown's test reads the page's `$h, `$test, `$what and `$seconds" ($script:seenInWait -eq "the page's h|the page's test|the page's what|the page's seconds") $script:seenInWait

# ---- Box-Check ----
Reset-Report
Box-Check "t-boxes-100" "boxes" $r 4
$c = Last-Check
Expect "Box-Check fails on unmeasured boxes and names them" ($c.result -eq "fail" -and $c.evidence -like "*unmeasured: lost (*" -and $c.evidence -like "*nativeOnly (*") $c.evidence
Expect "Box-Check writes the excused boxes and their reasons" ($c.evidence -like "*excused: scrolled (*" -and $c.evidence -like "*knownFault (today's chip*" -and $c.evidence -like "*underSummary (below the closed summary*") $c.evidence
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
Expect "Box-Check refuses an expected count of 0" (Throws { Box-Check "t-boxes-100" "boxes" $r3 0 } "*expects 0 boxes*") $script:THROWN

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

# ---- Today-Pictures ----
function Make-Page([string]$pct, [string]$folder, [switch]$Geometry, [string]$Failed = "") {
  $dir = Join-Path $scratch "today-$pct\$folder"
  New-Item -ItemType Directory -Force $dir | Out-Null
  if ($Geometry) { Set-Content (Join-Path $dir "geometry.json") "{}" -Encoding ascii }
  if ($Failed) { Set-Content (Join-Path $dir "capture-failed.txt") $Failed -Encoding ascii }
}
function Checks-Of([string]$id, [string]$pct) { @("$id-look-$pct", "The $id look at $pct%"), @("$id-boxes-$pct", "The $id boxes at $pct%") }
Make-Page "100" "history" -Geometry
Make-Page "150" "your_data" -Geometry -Failed "try 1: Error: The page is 960 x 660 at 100%, not 960 x 660 at 150%"
Make-Page "125" "words" -Failed "try 1: Error: boom at 125"
Make-Page "100" "about"
Make-Page "100" "dictation_page" -Failed "try 1: Error: no pill"
foreach ($pct in @("100", "125", "150")) { New-Item -ItemType Directory -Force (Join-Path $scratch "today-$pct") | Out-Null }

Reset-Report; $Today = Join-Path $scratch "today-100"
$ck = Checks-Of "history" 100
$got = Today-Pictures "history" 100 $ck[0] $ck[1]
Expect "Today-Pictures gives the folder when the pictures are there" ($got -eq (Join-Path $Today "history") -and $report.checks.Count -eq 0) "$got"

Reset-Report; $Today = Join-Path $scratch "today-125"
$ck = Checks-Of "appearance" 125
$got = Today-Pictures "appearance" 125 $ck[0] $ck[1]
Expect "Today-Pictures at 125% with no folder notes and records nothing" ($null -eq $got -and $report.checks.Count -eq 0 -and $report.notes.Count -eq 1 -and $report.notes[0] -like "*125%*")
Expect "Today-Pictures at 125% with no folder says the scale is not compared (lesson 27)" ("$($report['notCompared'])" -like "*not compared at this scale*") "notCompared: '$($report['notCompared'])'"

Reset-Report
$ck = Checks-Of "history" 125
$got = Today-Pictures "history" 125 $ck[0] $ck[1] -pkAllScales
Expect "Today-Pictures -pkAllScales at 125% with no folder fails look and boxes" ($null -eq $got -and $report.checks.Count -eq 2 -and @($report.checks | Where-Object { $_.result -eq "fail" }).Count -eq 2 -and $report.checks[0].id -eq "history-look-125" -and $report.checks[1].id -eq "history-boxes-125") "$(@($report.checks | ForEach-Object { $_.id }) -join ', ')"

Reset-Report
$ck = Checks-Of "words" 125
$got = Today-Pictures "words" 125 $ck[0] $ck[1]
Expect "Today-Pictures at 125% with a failed capture fails, with the capture's reason" ($null -eq $got -and $report.checks.Count -eq 2 -and $report.checks[0].evidence -like "*boom at 125*") "$(@($report.checks | ForEach-Object { $_.evidence }) -join ' | ')"

Reset-Report; $Today = Join-Path $scratch "today-100"
$ck = Checks-Of "appearance" 100
$got = Today-Pictures "appearance" 100 $ck[0] $ck[1]
Expect "Today-Pictures at 100% with no folder fails look and boxes" ($null -eq $got -and @($report.checks | Where-Object { $_.result -eq "fail" }).Count -eq 2 -and $report.checks[0].id -eq "appearance-look-100" -and $report.checks[0].evidence -like "*wrote no folder*") "$(@($report.checks | ForEach-Object { $_.evidence }) -join ' | ')"

Reset-Report
$ck = Checks-Of "about" 100
$got = Today-Pictures "about" 100 $ck[0] $ck[1]
Expect "Today-Pictures fails a folder with no geometry.json" ($null -eq $got -and $report.checks.Count -eq 2 -and $report.checks[1].evidence -like "*no geometry.json*")

Reset-Report
$got = Today-Pictures "dictation_page" 100 @("dictation-look-100", "The Dictation page beside today's, at 100%") @("dictation-boxes-100", "Every box of the Dictation page, at 100%")
Expect "Today-Pictures records the page's own check ids and titles, whatever its folder is called" ($null -eq $got -and $report.checks[0].id -eq "dictation-look-100" -and $report.checks[0].title -eq "The Dictation page beside today's, at 100%" -and $report.checks[1].id -eq "dictation-boxes-100") "$(@($report.checks | ForEach-Object { $_.id + ' ' + $_.title }) -join ' | ')"

Reset-Report
$perScene = @(foreach ($scene in @("default", "custom")) { , @("appearance-boxes-$scene-100", "Every box of the $scene scene, at 100%") })
$got = Today-Pictures "appearance" 100 @("appearance-look-100", "The Appearance page beside today's, at 100%") $perScene
Expect "Today-Pictures fails every boxes check a page with one per scene gives" ($null -eq $got -and (@($report.checks | ForEach-Object { $_.id }) -join ",") -eq "appearance-look-100,appearance-boxes-default-100,appearance-boxes-custom-100") "$(@($report.checks | ForEach-Object { $_.id }) -join ', ')"
Reset-Report
$got = Today-Pictures "appearance" 100 @("appearance-look-100", "look") @(, @("appearance-boxes-default-100", "boxes"))
Expect "Today-Pictures takes a list of one boxes check" ((@($report.checks | ForEach-Object { $_.id }) -join ",") -eq "appearance-look-100,appearance-boxes-default-100") "$(@($report.checks | ForEach-Object { $_.id }) -join ', ')"
Expect "Today-Pictures refuses a boxes check that is not (id, title)" (Throws { Today-Pictures "appearance" 100 @("a", "b") @(@("c", "d"), @("e")) } "*give the look check and the boxes check*") $script:THROWN

Reset-Report; $Today = Join-Path $scratch "today-150"
$ck = Checks-Of "your-data" 150
$got = Today-Pictures "your_data" 150 $ck[0] $ck[1]
Expect "Today-Pictures at 150% with capture-failed.txt fails both checks with its text, even beside geometry.json" ($null -eq $got -and $report.checks.Count -eq 2 -and $report.checks[0].id -eq "your-data-look-150" -and $report.checks[0].evidence -like "*not 960 x 660 at 150%*" -and $report.checks[1].evidence -like "*not 960 x 660 at 150%*") "$(@($report.checks | ForEach-Object { $_.id + ': ' + $_.evidence }) -join ' | ')"
Expect "Today-Pictures refuses a call without both checks" (Throws { Today-Pictures "your_data" 150 @("x-look-150", "x") } "*give the look check and the boxes check*") $script:THROWN

Reset-Report; $Today = ""
Expect "Today-Pictures refuses an empty -Today" (Throws { Today-Pictures "history" 100 @("a", "b") @("c", "d") } "*-Today, which is empty*") $script:THROWN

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

# ---- look-gate.ps1's Look-Failures (lesson 27) ----
. (Join-Path $PSScriptRoot "look-gate.ps1")
function Gate-Report([string]$pkLookDir, [string]$pct, $content) {
  $dir = Join-Path $pkLookDir $pct; New-Item -ItemType Directory -Force $dir | Out-Null
  [IO.File]::WriteAllText((Join-Path $dir "report.json"), ($content | ConvertTo-Json -Depth 6))
}
$pass = [ordered]@{ checks = @([ordered]@{ id = "x-look"; result = "pass"; evidence = "ok" }); notes = @() }
$gate = Join-Path $scratch "gate-pass"
foreach ($pct in @("100", "125", "150")) { Gate-Report $gate $pct $pass }
$got = @(Look-Failures "x" $gate)
Expect "Look-Failures passes three reports whose checks pass" ($got.Count -eq 0) "$($got -join '; ')"
$gate = Join-Path $scratch "gate-empty"
Gate-Report $gate "100" $pass; Gate-Report $gate "150" $pass
Gate-Report $gate "125" ([ordered]@{ checks = @(); notes = @() })
$got = @(Look-Failures "x" $gate)
Expect "Look-Failures fails a scale whose report has no check" ($got.Count -eq 1 -and $got[0] -like "125%*ran no check*") "$($got -join '; ')"
$gate = Join-Path $scratch "gate-not-compared"
Gate-Report $gate "100" $pass; Gate-Report $gate "150" $pass
Gate-Report $gate "125" ([ordered]@{ checks = @(); notes = @("not pictured"); notCompared = "today's page is not pictured at 125%" })
$got = @(Look-Failures "x" $gate)
Expect "Look-Failures accepts no check where the page said the scale is not compared" ($got.Count -eq 0) "$($got -join '; ')"
$gate = Join-Path $scratch "gate-fail"
Gate-Report $gate "100" ([ordered]@{ checks = @([ordered]@{ id = "x-boxes-100"; result = "fail"; evidence = "off" }); stopped = "boom" })
Gate-Report $gate "150" $pass
$got = @(Look-Failures "x" $gate)
Expect "Look-Failures names a failed check, a stopped run and a missing report" ($got.Count -eq 3 -and ($got -join "|") -like "*100% x-boxes-100*" -and ($got -join "|") -like "*100%: the run stopped: boom*" -and ($got -join "|") -like "*no x look report at 125%*") "$($got -join '; ')"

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
