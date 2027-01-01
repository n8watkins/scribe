# The Stage 4 proofs of the native Models and language page
# (docs/NATIVE-PHASE3.md, docs/PARITY.md "Models and language, behavior by
# behavior"), on a hosted Windows runner: the release exe's real window on
# the fixture Models engine (`--frame-proof`: the mock's catalog, three
# models "downloaded", two invented graphics cards, downloads that move in
# steps and write nothing, every command written to models-calls.txt),
# driven with real keys and mouse (SendInput) and read back through UI
# Automation and the screen.
#
#   H  every behavior of today's page: what the page reads as it opens, the
#      catalog opening, a download and its Cancel, choosing a model, a delete
#      with its dialog, the Language drop-down and the switches by keyboard
#      and by mouse, "More", and a refused save rolled back with the reason;
#   K  every control named for a screen reader, and Tab through the page in
#      today's order;
#   M  memory: never opened, the page open with its catalog, after
#      reopening it five times, and after closing the window, judged by the
#      limits below (20 MB open, 2 MB for five reopenings, 8.5 MB closed);
#      and, report-only, what is left after closing with the catalog never
#      opened and with it scrolled through, each sample with the bytes the
#      shell's Rust allocations hold (native/src/heap.rs).
#
# Every count of the engine's calls is taken before the action (a mark) and
# compared exactly after it, so a call an earlier action made never passes
# for this one (lesson 19).
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\models.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out models-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "models-out",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 2400
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "models.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-models-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Timeline", "Stats", "Transcribe a file", "Dictation", "Words", "Microphone", "Listening", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
$LOG_NAME = "models.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# ---- the page ------------------------------------------------------------------
$PAGE_NAME = "Models & language"
$DELETE = "Delete model"
$SAVE_REFUSED = "The settings could not be saved."
# The memory ceilings, in MB of private working set, as Home's and Your
# data's proofs set them for the same shell: one page open, the window
# closed, and what five reopenings of the page may add.
$MD_MEMORY_OPEN_MB = 20
# 8 closed elsewhere: the Stats page adds about 0.3 MB, and this proof, 7.56
# before it, measured 7.94, 8.06, 7.91 and 8.13 in four runs with it.
$MD_MEMORY_CLOSED_MB = 8.5
$MD_MEMORY_GROWTH_MB = 2

function Calls { $f = Join-Path $script:dataDir "models-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
# How many calls are `call`, or match it when it holds a wildcard.
function Count-Calls([string]$call) { @(Calls | Where-Object { $_ -like $call }).Count }
# Waits until exactly `count` calls match; $true when they do within 10 s and
# no more came in the half second after.
function Heard-Exactly([string]$call, [int]$count) {
  $got = try { [void](Wait-Until "the Models engine to hear '$call' $count times" { (Count-Calls $call) -ge $count } 10); $true } catch { $false }
  if (-not $got) { return $false }
  Start-Sleep -Milliseconds 500
  (Count-Calls $call) -eq $count
}
# The first element named `name` that is not plain text or a group: a
# switch's control type is whatever UI Automation makes of it.
function Control($h, [string]$name) {
  foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -eq $name -and (Type-Name $e) -notin @("Text", "Group", "TabItem", "ListItem")) { return $e } } catch {} }
  $null
}
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Text-Like($h, [string]$pattern) { foreach ($e in (Find-All $h "Text")) { try { if ($e.Current.Name -like $pattern) { return $e.Current.Name } } catch {} }; "" }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Enabled($e) { [bool]($e -and $e.Current.IsEnabled) }
function Toggled($e) {
  $p = $null
  if ($e -and $e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { return $p.Current.ToggleState -eq [Windows.Automation.ToggleState]::On }
  $null
}
# A catalog row (`ListItem` named for its model) and what is inside it.
function Row($h, [string]$model) { Find-El $h $model "ListItem" }
function In-Row($h, [string]$model, [string]$name, [string]$type) {
  $row = Row $h $model
  if (-not $row) { return $null }
  # `*` for any type (a badge's is whatever UI Automation makes of it).
  foreach ($e in @($row.FindAll($Desc, [Windows.Automation.Condition]::TrueCondition))) { try { if ($e.Current.Name -eq $name -and ($type -eq "*" -or (Type-Name $e) -eq $type)) { return $e } } catch {} }
  $null
}
function More-Links($h) { @(foreach ($e in (All-Els $h)) { try { if ($e.Current.Name -like "More about *" -and (Type-Name $e) -eq "Button") { $e.Current.Name } } catch {} }) }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# A fresh shell on the page, the fixture's scene set before it opens
# (lesson 17), once the GPU probe has answered.
function Fresh-Shell([string]$name, [string]$selected = "small.en-q5_1") {
  if ($script:proc) { Stop-Shell }
  Start-Shell $name
  $h = Wait-Window; Start-Sleep -Seconds 3
  [void](Bring-Front $h)
  # Tall enough for the whole page with the catalog open (a control
  # scrolled out of the page is not in UI Automation's tree).
  Request "size 1120 1040"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Request "models-scene models $selected"
  Open-Page $h $PAGE_NAME
  [void](Wait-Shown $h { param($w) [bool](Text-Like $h "Detected:*") } "the GPU probe's answer" 15)
  Mouse-Away
  $h
}
function Open-Catalog($h) {
  Click-El (Btn $h "Browse models"); Mouse-Away
  [void](Wait-Shown $h { param($w) [bool](Row $h "Tiny English") } "the catalog's rows" 10)
}

# A memory sample with, beside Windows' figures, the bytes the shell's own
# Rust allocations hold (the `heap` request, `native/src/heap.rs`): memory
# still counted by Windows but no longer held there is the allocator's.
function Heap-Sample([string]$point) {
  $m = Sample $point
  Request "heap"
  $bytes = Answer
  $m.heapMb = if ($bytes -match '^\d+$') { [math]::Round([double]$bytes / 1MB, 2) } else { $null }
  Log "memory, ${point}: $($m.heapMb) MB held by the shell's Rust allocations, $($m.threads) threads, $($m.handles) handles"
  $m
}
function Memory-Said($samples) {
  ($samples | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB (commit $($_.privateBytesMb) MB, Rust heap $($_.heapMb) MB, $($_.threads) threads, $($_.handles) handles)" }) -join "; "
}
# One opening of the page, for the memory checks: the probe's answer, then
# by `how` nothing more (page), the catalog (catalog), or the catalog walked
# by Tab from Browse models to past its last row (scrolled).
function Memory-Round($h, [string]$how) {
  Open-Page $h $PAGE_NAME
  [void](Wait-Shown $h { param($w) [bool](Text-Like $h "Detected:*") } "the probe's answer" 15)
  if ($how -ne "page") { Open-Catalog $h }
  if ($how -eq "scrolled") { Press "Tab" @() 45 }
}

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Try-Check "H" "opens" "The page opens on the engine's settings, models, status and GPU probe, each read once" {
    $h = Fresh-Shell "opens"
    Dump-Tree $h "models-default"
    Shot-Client $h "default" | ForEach-Object { $_.Dispose() }
    Check-All "opens" "The page opens on the engine's settings, models, status and GPU probe, each read once" ([ordered]@{
      "the Models card" = [bool](Find-El $h "Models" "Group")
      "the Browse models card" = [bool](Find-El $h "Browse models" "Group")
      "the Language card" = [bool](Find-El $h "Language" "Group")
      "the GPU acceleration card" = [bool](Find-El $h "GPU acceleration" "Group")
      "the settings read once" = [bool]((Count-Calls "settings") -eq 1)
      "the models listed once" = @([bool]((Count-Calls "models") -eq 1), "$(Count-Calls 'models')")
      "the engine's status read once" = [bool]((Count-Calls "engine-status") -eq 1)
      "the GPU probed once" = [bool]((Count-Calls "probe") -eq 1)
      "the probe's answer shown" = @([bool](Text-Like $h "Detected:*"), (Text-Like $h "Detected:*"))
      "the catalog closed (three models downloaded)" = [bool](-not (Row $h "Tiny English"))
    }) "the journal: $((Calls) -join ', ')"
  }

  Try-Check "H" "catalog" "Browse models opens the catalog by mouse and closes it by keyboard" {
    $h = Fresh-Shell "catalog"
    Open-Catalog $h
    $rows = @(Find-All $h "ListItem").Count
    $f = Focused
    Press "Space"
    $closed = Wait-Shown $h { param($w) [bool](-not (Row $h "Tiny English")) } "the catalog closed" 5
    Check-All "catalog" "Browse models opens the catalog by mouse and closes it by keyboard" ([ordered]@{
      "a click opened it" = @([bool]($rows -ge 3), "$rows rows in view")
      "the click left the focus on Browse models" = @([bool]($f.name -eq "Browse models"), (Short $f))
      "Space closed it" = [bool]$closed
    })
  }

  Try-Check "H" "cancel" "A download shows Cancel at once; Cancel stops it with no error" {
    $h = Fresh-Shell "cancel"
    Open-Catalog $h
    Request "models-hold download tiny.en"
    $downloads = Count-Calls "download tiny.en"; $cancels = Count-Calls "cancel tiny.en"
    Click-El (In-Row $h "Tiny English" "Download" "Button"); Mouse-Away
    $started = Heard-Exactly "download tiny.en" ($downloads + 1)
    $cancel = Wait-Shown $h { param($w) [bool](Enabled (In-Row $h "Tiny English" "Cancel" "Button")) } "Cancel in the row" 10
    $bar = [bool](Find-El $h "Downloading Tiny English" "ProgressBar")
    Shot-Client $h "downloading" | ForEach-Object { $_.Dispose() }
    Click-El (In-Row $h "Tiny English" "Cancel" "Button"); Mouse-Away
    $heard = Heard-Exactly "cancel tiny.en" ($cancels + 1)
    Request "models-release download tiny.en"
    $back = Wait-Shown $h { param($w) [bool](In-Row $h "Tiny English" "Download" "Button") } "Download back in the row" 10
    $quiet = -not (Text-Like $h "*cancelled*")
    Check-All "cancel" "A download shows Cancel at once; Cancel stops it with no error" ([ordered]@{
      "a click on Download reached the engine once" = $started
      "the row shows Cancel while it runs" = [bool]$cancel
      "and its progress bar" = $bar
      "a click on Cancel reached the engine once" = $heard
      "the row offers Download again" = [bool]$back
      "no error is shown for the user's own Cancel" = [bool]$quiet
    })
  }

  Try-Check "H" "download" "A download by keyboard ends with the model on the device" {
    $h = Fresh-Shell "download"
    Open-Catalog $h
    $downloads = Count-Calls "download tiny.en"; $lists = Count-Calls "models"
    # From the catalog's toggle, Tab to Tiny English's Download, then Space.
    $path = Tab-To $h "Download"
    Press "Space"
    $heard = Heard-Exactly "download tiny.en" ($downloads + 1)
    $done = Wait-Shown $h { param($w) [bool](In-Row $h "Tiny English" $DELETE "Button") } "Tiny English's delete button" 15
    $choosable = Enabled (In-Row $h "Tiny English" "Use Tiny English" "RadioButton")
    Check-All "download" "A download by keyboard ends with the model on the device" ([ordered]@{
      "Tab reached a Download button" = @([bool]($path.Count -ge 1), ($path -join ' > '))
      "Space reached the engine once" = $heard
      "the row offers Delete model" = [bool]$done
      "and can be chosen" = $choosable
      "the list was read again" = @([bool]((Count-Calls "models") -gt $lists), "$lists before, $(Count-Calls 'models') after")
    })
  }

  Try-Check "H" "select" "Choosing a downloaded model makes it the active one" {
    $h = Fresh-Shell "select"
    Open-Catalog $h
    $selects = Count-Calls "select base.en"
    Click-El (In-Row $h "Base English" "Use Base English" "RadioButton"); Mouse-Away
    $heard = Heard-Exactly "select base.en" ($selects + 1)
    $active = Wait-Shown $h { param($w) [bool](In-Row $h "Base English" "Active" "*") } "Base English active" 10
    $was = -not (In-Row $h "Small English Q5_1" "Active" "*")
    Check-All "select" "Choosing a downloaded model makes it the active one" ([ordered]@{
      "a click reached the engine once" = $heard
      "Base English says Active" = [bool]$active
      "Small English Q5_1 no longer does" = [bool]$was
    })
  }

  Try-Check "H" "delete" "Delete asks first: Escape keeps the model, Enter deletes it" {
    $h = Fresh-Shell "delete"
    Open-Catalog $h
    $deletes = Count-Calls "delete *"
    Click-El (In-Row $h "Base English" $DELETE "Button"); Mouse-Away
    $dialog = Wait-Shown $h { param($w) [bool](Find-El $h "Delete Base English?" "Group") } "the delete dialog" 10
    $f = Focused
    Press "Escape"
    $kept = (Wait-Shown $h { param($w) [bool](-not (Find-El $h "Delete Base English?" "Group")) } "the dialog closed" 5) -and (Heard-Exactly "delete *" $deletes)
    Click-El (In-Row $h "Base English" $DELETE "Button"); Mouse-Away
    [void](Wait-Shown $h { param($w) [bool](Find-El $h "Delete Base English?" "Group") } "the delete dialog again" 10)
    Press "Tab"; Press "Enter"
    $heard = Heard-Exactly "delete base.en" 1
    $gone = Wait-Shown $h { param($w) [bool](In-Row $h "Base English" "Download" "Button") } "Base English downloadable again" 10
    Check-All "delete" "Delete asks first: Escape keeps the model, Enter deletes it" ([ordered]@{
      "the dialog opened" = [bool]$dialog
      "with the focus on Cancel" = @([bool]($f.name -eq "Cancel"), (Short $f))
      "Escape closed it and deleted nothing" = [bool]$kept
      "Tab and Enter deleted Base English, once" = $heard
      "the row offers Download again" = [bool]$gone
    })
  }

  Try-Check "H" "settings" "The Language drop-down and the switches save by keyboard and by mouse" {
    $h = Fresh-Shell "settings"
    $languages = Count-Calls "set language=*"; $translates = Count-Calls "set translateToEnglish=*"; $gpus = Count-Calls "set gpuAcceleration=*"
    Click-El (Control $h "Translate to English"); Mouse-Away
    $byMouse = Heard-Exactly "set translateToEnglish=true" 1
    # The focus is on the switch; Shift+Tab goes back to the drop-down.
    $back = ShiftTab-To $h "Language"
    Press "Down"
    $byKey = Heard-Exactly "set language=*" ($languages + 1)
    $gpuPath = Tab-To $h "Use GPU acceleration"
    $before = Toggled (Control $h "Use GPU acceleration")
    Press "Space"
    $gpu = Heard-Exactly "set gpuAcceleration=*" ($gpus + 1)
    $after = Wait-Shown $h { param($w) [bool]((Toggled (Control $h "Use GPU acceleration")) -ne $before) } "the switch moved" 5
    Check-All "settings" "The Language drop-down and the switches save by keyboard and by mouse" ([ordered]@{
      "a click on Translate to English saved it on, once" = $byMouse
      "Shift+Tab reached the Language drop-down" = @([bool]($back.Count -ge 1), ($back -join ' > '))
      "Down saved a language, once" = @($byKey, "$(Count-Calls 'set language=*') language saves")
      "Tab reached Use GPU acceleration" = @([bool]($gpuPath.Count -ge 1), ($gpuPath -join ' > '))
      "Space saved it, once" = $gpu
      "and the switch shows it" = [bool]$after
      "no other translate save" = [bool]((Count-Calls "set translateToEnglish=*") -eq ($translates + 1))
    })
  }

  Try-Check "H" "save-error" "A refused save puts the switch back and says why" {
    $h = Fresh-Shell "save-error"
    Request "models-fail set $SAVE_REFUSED"
    $sets = Count-Calls "set *"
    $before = Toggled (Control $h "Translate to English")
    Click-El (Control $h "Translate to English"); Mouse-Away
    $heard = Heard-Exactly "set *" ($sets + 1)
    $said = Wait-Shown $h { param($w) [bool](Has-Text $h $SAVE_REFUSED) } "the reason" 10
    $back = Wait-Shown $h { param($w) [bool]((Toggled (Control $h "Translate to English")) -eq $before) } "the switch back" 5
    Shot-Client $h "save-error" | ForEach-Object { $_.Dispose() }
    Check-All "save-error" "A refused save puts the switch back and says why" ([ordered]@{
      "the click reached the engine once" = $heard
      "the reason is shown" = [bool]$said
      "the switch is back" = [bool]$back
    })
  }

  Try-Check "H" "more" "More shows the rest of a description, by mouse and by keyboard" {
    $h = Fresh-Shell "more"
    $all = More-Links $h
    Click-El (Btn $h "More about Use GPU acceleration"); Mouse-Away
    [void](Wait-Shown $h { param($w) [bool](@(More-Links $h).Count -eq $all.Count - 1) } "one link gone" 5)
    $afterClick = @(More-Links $h)
    # The click gave the GPU switch the focus; back to Translate's link.
    $path = ShiftTab-To $h "More about Translate to English"
    Press "Enter"
    [void](Wait-Shown $h { param($w) [bool](@(More-Links $h).Count -eq $all.Count - 2) } "a second link gone" 5)
    $afterKey = @(More-Links $h)
    Shot-Client $h "more-open" | ForEach-Object { $_.Dispose() }
    Check-All "more" "More shows the rest of a description, by mouse and by keyboard" ([ordered]@{
      "the links are there" = @([bool]($all.Count -ge 3), ($all -join ', '))
      "a click left one fewer, the clicked one gone" = [bool]($afterClick.Count -eq $all.Count - 1 -and $afterClick -notcontains "More about Use GPU acceleration")
      "Enter on Translate's left one fewer again, it gone" = [bool]($afterKey.Count -eq $all.Count - 2 -and $afterKey -notcontains "More about Translate to English")
    }) "Tab went $($path -join ' > '); the words themselves are in more-open.png (Slint gives UI Automation no description, lesson 3)"
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $h = Fresh-Shell "names"
    Open-Catalog $h
    $all = @(All-Els $h)
    $nameless = @(foreach ($e in $all) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "RadioButton", "TabItem", "ListItem", "List", "Tab", "ProgressBar") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check-All "names" "Every control has a name a screen reader reads" ([ordered]@{
      "elements were read" = @([bool]($all.Count -gt 0), "$($all.Count)")
      "none nameless" = @([bool]($nameless.Count -eq 0), ($nameless -join '; '))
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab reaches the page's controls in today's order" {
    $h = Fresh-Shell "tab-order"
    Click-El (Find-El $h "Search settings" "Edit")
    $stops = New-Object System.Collections.ArrayList
    for ($i = 0; $i -lt 60; $i++) {
      Press "Tab"; $f = Focused
      [void]$stops.Add($f.name)
      if ($f.name -eq "Minimize" -or $f.type -eq "(none)") { break }
    }
    Set-Content (Join-Path $out "tab-stops.txt") $stops -Encoding utf8
    # Today's order of the page's own controls (each a stop, in this order;
    # the "More" links come between them).
    $want = @("Refresh", "Open models folder", "Keep the speech model loaded", "Browse models", "Language", "Translate to English", "Use GPU acceleration", "Graphics card")
    $at = @($want | ForEach-Object { [array]::IndexOf(@($stops), $_) })
    $inOrder = -not ($at -contains -1)
    for ($i = 1; $i -lt $at.Count -and $inOrder; $i++) { if ($at[$i] -le $at[$i - 1]) { $inOrder = $false } }
    Check-All "tab-order" "Tab reaches the page's controls in today's order" ([ordered]@{
      "every one is a stop, in today's order" = @([bool]$inOrder, (($want | ForEach-Object { "$_ at $([array]::IndexOf(@($stops), $_))" }) -join ', '))
      "no stop is nameless" = [bool](@($stops | Where-Object { -not $_ }).Count -eq 0)
    }) "all stops in tab-stops.txt" "K"
  }
  if ($script:proc) { Stop-Shell }

  # ---- memory ----
  $memoryTitle = "Memory: never opened, the page open with its catalog, after reopening it five times, after closing"
  Try-Check "M" "memory" $memoryTitle {
    Start-Shell "memory" "" @("--minimized")
    Start-Sleep -Seconds 12
    $m0 = Heap-Sample "window never opened (12 s after a sign-in start)"
    Second-Launch
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    $m1 = Heap-Sample "window open on Home"
    Memory-Round $hm "catalog"; Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Heap-Sample "the page open with its catalog, first"
    Open-Page $hm "Home"; Mouse-Away; Start-Sleep -Seconds 3
    $m3 = Heap-Sample "after leaving the page (Home open)"
    # The second opening is the base, so the growth counts the reopenings,
    # not the first drawing of the page's glyphs and icons.
    Memory-Round $hm "catalog"; Mouse-Away; Start-Sleep -Seconds 2
    $m4 = Heap-Sample "the page open with its catalog, second"
    for ($i = 0; $i -lt 5; $i++) { Open-Page $hm "Home"; Memory-Round $hm "catalog" }
    Mouse-Away; Start-Sleep -Seconds 2
    $m5 = Heap-Sample "the page open with its catalog, after five reopenings"
    Open-Page $hm "Home"; Mouse-Away; Start-Sleep -Seconds 3
    $m6 = Heap-Sample "after leaving the page again (Home open)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m7 = Heap-Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m4, $m5, $m6, $m7)) { [void]$report.memory.Add($m) }
    $open = @($m1, $m2, $m3, $m4, $m5, $m6)
    $over = @($open | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $MD_MEMORY_OPEN_MB })
    $growth = if ($null -ne $m4.privateWorkingSetMb -and $null -ne $m5.privateWorkingSetMb) { [math]::Round($m5.privateWorkingSetMb - $m4.privateWorkingSetMb, 2) } else { $null }
    Check-All "memory" $memoryTitle ([ordered]@{
      "never opened: at most 2.6 MB" = @([bool]($null -ne $m0.privateWorkingSetMb -and $m0.privateWorkingSetMb -le 2.6), "$($m0.privateWorkingSetMb) MB")
      "at most $MD_MEMORY_OPEN_MB MB private working set with the window open" = @(($over.Count -eq 0), (($open | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB" }) -join "; "))
      "five reopenings added at most $MD_MEMORY_GROWTH_MB MB" = @(($null -ne $growth -and $growth -le $MD_MEMORY_GROWTH_MB), "$growth MB")
      "at most $MD_MEMORY_CLOSED_MB MB with the window closed" = @(($null -ne $m7.privateWorkingSetMb -and $m7.privateWorkingSetMb -le $MD_MEMORY_CLOSED_MB), "$($m7.privateWorkingSetMb) MB")
      "the window there with the page open" = [bool]$m5.windowExists
      "the window gone after closing" = [bool](-not $m7.windowExists)
    }) (Memory-Said @($m0, $m1, $m2, $m3, $m4, $m5, $m6, $m7)) "M"
    Stop-Shell
  }

  # What the memory left after closing comes from, by measurement (report
  # only): the same seven openings with the catalog never opened, and with
  # the catalog opened and walked by Tab from its first row to past its
  # last (each row scrolled into view), each on a shell of its own.
  $whyTitle = "Memory left after closing: seven openings without the catalog, and with the whole catalog scrolled"
  Try-Check "M" "memory-why" $whyTitle {
    $said = @(); $gone = $true
    foreach ($how in @("page", "scrolled")) {
      Start-Shell "memory-$how"
      $hw = Wait-Window; Start-Sleep -Seconds 3; [void](Bring-Front $hw); Mouse-Away
      $w1 = Heap-Sample "$($how): window open on Home"
      for ($i = 0; $i -lt 7; $i++) { Memory-Round $hw $how; Open-Page $hw "Home" }
      Mouse-Away; Start-Sleep -Seconds 3
      $w2 = Heap-Sample "$($how): after seven openings (Home open)"
      Click-El (Btn $hw "Close"); Start-Sleep -Seconds 5
      $w3 = Heap-Sample "$($how): window closed, 5 s after"
      if ($w3.windowExists) { $gone = $false }
      $said += Memory-Said @($w1, $w2, $w3)
      Stop-Shell
    }
    Check-All "memory-why" $whyTitle ([ordered]@{
      "the window gone after closing, both times" = $gone
    }) ($said -join "; ") "M"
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
  try { if ($script:proc) { Stop-Shell } } catch {}
}
finally {
  Save-Report
}

$failed = @($report.checks | Where-Object { $_.result -eq "fail" })
$notRun = @($report.checks | Where-Object { $_.result -eq "not-run" })
Log "$($report.checks.Count) checks: $(@($report.checks | Where-Object { $_.result -eq 'pass' }).Count) passed, $($failed.Count) failed, $($notRun.Count) not run"
foreach ($f in $failed) { Log "FAILED $($f.proof) $($f.id): $($f.evidence)" }
if ($report.stopped) { Log "the run stopped early: $($report.stopped)"; if (-not $ReportOnly) { exit 1 } }
if ($failed.Count -and -not $ReportOnly) { exit 1 }
exit 0
