# The Stage 4 proofs of the native About page (docs/NATIVE-PHASE3.md), on a
# hosted Windows runner: the release exe's real window on the fixture About
# engine (`--frame-proof`: the bundled changelog, today's fixture version
# 0.8.0, a diagnostics report that reads nothing, a clipboard and a browser
# that only take notes, every command written to about-calls.txt), driven
# with real keys and mouse (SendInput), and Setup's buttons also through UI
# Automation's Invoke, and read back through UI Automation and the screen.
#
#   A  every behavior of today's page: the four tabs by mouse and by the
#      arrow keys, Copy diagnostics (Copied, and back after 2.5 s) and its
#      error line, Open General and Setup's three buttons, the release list
#      (the running version marked, scrolled by keys and by the wheel),
#      Releases on GitHub, the "What's new" line landing on the release
#      notes, and the Slint attribution (native only), by keyboard and by
#      mouse;
#   K  every control reached by Tab in today's order and every control
#      named for a screen reader;
#   M  memory: never opened, About open on each tab, after leaving it, after
#      closing the window.
#
# With -Look it draws the page on each tab beside today's (-Today\about,
# from native/gallery/web/frame-capture.mjs) in Midnight and Daylight
# instead, and measures how far they differ, box by box (the Slint
# attribution, which today's page has not, left out).
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\about.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out about-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "about-out",
  [switch]$Look,
  [string]$Today = "",
  [string]$Scale = "1",
  [int]$Width = 1120,
  [int]$Height = 760,
  # With -Look: the native page's exact boxes (tests/about_pictures.rs with
  # SCRIBE_ABOUT_PICTURES and SCRIBE_ABOUT_FONT=system).
  [string]$NativeGeometry = "",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "about.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-about-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "about.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

$RELEASES = "https://github.com/n8watkins/scribe/releases"
$SLINT = "https://slint.dev"

# ---- the page ------------------------------------------------------------------
function Calls { $f = Join-Path $script:dataDir "about-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
# The journal's length now: a mark taken before an action.
function Mark { @(Calls).Count }
# Whether the engine heard `call` exactly once since the mark `since`.
function Heard([string]$call, [int]$since) {
  $after = { @(Calls | Select-Object -Skip $since | Where-Object { $_ -eq $call }).Count }
  try { [void](Wait-Until "the About engine to hear '$call'" { (& $after) -ge 1 } 10) } catch { return $false }
  Start-Sleep -Milliseconds 400
  (& $after) -eq 1
}
function Btn($h, [string]$name) { Find-El $h $name "Button" }
# Lets go of the UI Automation elements this script still holds, so a
# memory sample does not count, in the app, the providers kept alive for
# them.
# A memory sample with the bytes the shell's own Rust allocations hold
# (the `heap` request, `native/src/heap.rs`): what Windows still counts
# beyond them is the allocator's, not the page's.
function Heap-Sample([string]$point) {
  $m = Sample $point
  Request "heap"
  $bytes = Answer
  $m.heapMb = if ($bytes -match '^\d+$') { [math]::Round([double]$bytes / 1MB, 2) } else { $null }
  $m
}
function Let-Go-Of-Elements {
  [GC]::Collect(); [GC]::WaitForPendingFinalizers(); [GC]::Collect()
  Start-Sleep -Milliseconds 500
}
function Tab-Of($h, [string]$name) { Find-El $h $name "TabItem" }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# About opened fresh (another page first), on `tab`.
function Fresh-About($h, [string]$tab = "App details") {
  Open-Page $h "Home"
  Open-Page $h "About"
  if ($tab -ne "App details") { Click-El (Tab-Of $h $tab); Start-Sleep -Milliseconds 400 }
  Mouse-Away
}
# What the window itself says (`focus-report`, not UI Automation): the open
# page and Slint's focused element as "x,y,w,h item <i> of component <p>
# visible <b>". UI Automation can keep reporting a page that went (Slint
# issue #13670), so pages opened are read from here.
function Slint-State {
  $f = Join-Path $script:dataDir "focus-report.txt"
  if (Test-Path $f) { Remove-Item $f }
  Request "focus-report"
  $lines = try { Wait-Until "the focus report" { if (Test-Path $f) { @(Get-Content $f) } } 5 } catch { @() }
  $s = [ordered]@{ page = ""; focus = "" }
  foreach ($l in $lines) { if ($l -match '^(page|focus): (.*)$') { $s[$Matches[1]] = $Matches[2] } }
  $s
}
# A key sent as `Press` sends it (SendInput: down, 25 ms, up), counted as
# reached only when `seen` shows its effect within 2 s (UI Automation's
# focus moved on, the page opened), and sent again when it does not, at
# most `most` times in all: the Setup check's evidence says how many were
# sent again (see there for why). Gives `took`, `sends` and `said`.
$script:resent = 0
function Press-Seen([string]$name, [scriptblock]$seen, [string]$what, [int]$most = 3) {
  $took = $false; $sends = 0
  while ($sends -lt $most -and -not $took) {
    $sends++
    Press $name
    $took = try { [bool](Wait-Until $what $seen 2) } catch { $false }
  }
  $script:resent += $sends - 1
  [ordered]@{ took = $took; sends = $sends; said = "$name $(if ($took) { 'showed' } else { 'never showed' }) $what, $sends of at most $most sends" }
}
# A button pressed through UI Automation's Invoke: no keys, no mouse.
function Invoke-El($e) { if (-not $e) { throw "nothing to invoke" }; $e.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
# Waits up to 5 s for the window to say `want` is open; the page it says.
function Opened-Page([string]$want) {
  try { [void](Wait-Until "the $want page" { (Slint-State).page -eq $want } 5) } catch {}
  (Slint-State).page
}
function Seen([string]$what, [scriptblock]$test) { try { [bool](Wait-Until $what $test 5) } catch { $false } }
# The release items in view, by their accessible names (a release scrolled
# out of view is not in the tree).
function Releases-Shown($h) { @(foreach ($e in (Find-All $h "ListItem")) { try { $n = $e.Current.Name; if ($n -match '^\d+\.\d+\.\d+') { $n } } catch {} }) }

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "about"
  $h = Wait-Window; Start-Sleep -Seconds 3
  [void](Bring-Front $h)
  Fresh-About $h

  Try-Check "A" "details" "App details shows the version, the four blocks and the attribution" {
    Dump-Tree $h "about-details"
    $ok = (Has-Text $h "v0.8.0") -and (Find-El $h "Version" "Group") -and (Find-El $h "Updates" "Group") -and (Find-El $h "Privacy" "Group") -and (Find-El $h "Diagnostics" "Group") -and (Has-Text $h "Local-first") -and (Btn $h "Made with Slint")
    Check "A" "details" "App details shows the version, the four blocks and the attribution" (Verdict $ok) "v0.8.0: $(Has-Text $h 'v0.8.0'); the blocks and Local-first found: $ok; the attribution: $([bool](Btn $h 'Made with Slint'))"
  }

  Try-Check "K" "names" "Every control has a name a screen reader reads" {
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox", "TabItem", "ListItem", "List", "Tab") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check "K" "names" "Every control has a name a screen reader reads" (Verdict ($nameless.Count -eq 0)) "$(if ($nameless.Count) { 'nameless: ' + ($nameless -join '; ') } else { 'none nameless' })"
  }

  Try-Check "K" "tab-order" "Tab goes through each tab's controls in today's order, then leaves the page" {
    $orders = [ordered]@{}
    $want = [ordered]@{
      "App details" = @("Button 'Open General'", "Button 'Copy diagnostics'", "Button 'Made with Slint'")
      "Release notes" = @("List 'Release notes'", "Button 'Releases on GitHub'")
      "What Scribe does" = @()
      "Setup" = @("Button 'Open Models and language'", "Button 'Open Microphone'", "Button 'Open Hotkeys'")
    }
    $ok = $true; $links = 0; $outOfView = New-Object System.Collections.ArrayList
    foreach ($tab in $want.Keys) {
      Fresh-About $h $tab
      Click-El (Tab-Of $h $tab)
      $listBox = if ($tab -eq "Release notes") { Rect-Of (Find-El $h "Release notes" "List") } else { $null }
      $stops = New-Object System.Collections.ArrayList
      for ($i = 0; $i -lt 400; $i++) {
        Press "Tab"; $f = Focused
        if ($f.name -eq "Minimize" -or $f.type -eq "(none)" -or $PAGES -contains $f.name) { break }
        $s = Short $f
        # The release notes' links (#228's rich notes) come between the
        # list and its button; each is scrolled into the list's view.
        if ($listBox -and $s -like "Button *" -and $s -ne "Button 'Releases on GitHub'") {
          $links++
          $r = [ordered]@{ x = $f.rect[0]; y = $f.rect[1]; w = $f.rect[2]; h = $f.rect[3] }
          $inside = $r.y -ge $listBox.y - 1 -and ($r.y + $r.h) -le ($listBox.y + $listBox.h + 1)
          if (-not $inside) { [void]$outOfView.Add("$s at $($f.rect -join ',')") }
          continue
        }
        [void]$stops.Add($s)
      }
      $orders[$tab] = $stops
      if (($stops -join "|") -ne ($want[$tab] -join "|")) { $ok = $false }
    }
    $ok = $ok -and $links -gt 0 -and $outOfView.Count -eq 0
    $said = ($orders.Keys | ForEach-Object { "$_ -> $(if ($orders[$_].Count) { $orders[$_] -join ', ' } else { 'nothing on the page' })" }) -join "; "
    Check "K" "tab-order" "Tab goes through each tab's controls in today's order, then leaves the page" (Verdict $ok) "$said; the release notes' links between the list and its button: $links, out of the list's view when focused: $(if ($outOfView.Count) { $outOfView -join '; ' } else { 'none' })"
  }

  Try-Check "A" "tabs" "The tabs by mouse, and the arrow keys from the open one" {
    Fresh-About $h
    Click-El (Tab-Of $h "Setup")
    $setup = Seen "Setup's steps" { Btn $h "Open Hotkeys" }
    Press "Left"
    $features = Seen "What Scribe does" { Find-El $h "Dictate anywhere" "ListItem" }
    Press "Right"; Press "Right"
    $around = Seen "App details" { Btn $h "Copy diagnostics" }
    Shot-Client $h "about-tabs" | ForEach-Object { $_.Dispose() }
    Check "A" "tabs" "The tabs by mouse, and the arrow keys from the open one" (Verdict ($setup -and $features -and $around)) "a click on Setup showed its steps: $setup; Left showed What Scribe does: $features; Right twice went round to App details: $around"
  }

  Try-Check "A" "copy" "Copy diagnostics by mouse: Copied, the report reaches the clipboard, back after 2.5 s" {
    Fresh-About $h
    $m = Mark
    Click-El (Btn $h "Copy diagnostics")
    $copied = [bool](Wait-Until "Copied" { Btn $h "Copied" } 5)
    $heard = (Heard "diagnostics" $m) -and (Heard "copy Scribe diagnostics | Window: native (Slint)" $m)
    Shot-Client $h "about-copied" | ForEach-Object { $_.Dispose() }
    $back = [bool](Wait-Until "Copy diagnostics again" { Btn $h "Copy diagnostics" } 6)
    Check "A" "copy" "Copy diagnostics by mouse: Copied, the report reaches the clipboard, back after 2.5 s" (Verdict ($copied -and $heard -and $back)) "Copied shown: $copied; the engine gave the report and the clipboard got it with the shell's line: $heard; Copy diagnostics again: $back"
  }

  Try-Check "A" "copy-error" "A failed copy says why under the button, by keyboard; the next copy clears it" {
    Fresh-About $h
    Request "about-fail The log could not be read."
    Click-El (Tab-Of $h "App details"); Press "Tab"; Press "Tab"; $f = Focused
    Press "Enter"
    $said = Seen "the failed copy's line" { Has-Text $h "The log could not be read." }
    Shot-Client $h "about-error" | ForEach-Object { $_.Dispose() }
    Press "Space"
    $gone = Seen "the line to go" { -not (Has-Text $h "The log could not be read.") }
    Check "A" "copy-error" "A failed copy says why under the button, by keyboard; the next copy clears it" (Verdict ($f.name -eq "Copy diagnostics" -and $said -and $gone)) "two Tabs from the tab reached $(Short $f); Enter failed and said so: $said; Space copied again and the line went: $gone"
  }

  Try-Check "A" "open-general" "Open General by mouse and by keyboard" {
    Fresh-About $h
    Click-El (Btn $h "Open General")
    $mouse = Opened-Page "General"
    Fresh-About $h
    Click-El (Tab-Of $h "App details"); Press "Tab"; Press "Enter"
    $keys = Opened-Page "General"
    Check "A" "open-general" "Open General by mouse and by keyboard" (Verdict ($mouse -eq "General" -and $keys -eq "General")) "a click opened '$mouse'; Tab and Enter opened '$keys'"
  }

  # Runs 48197068257 to 48343051132 (the diagnosis is on pull request #236):
  # the first Setup visit's keys always arrived, and after its Enter opened
  # the empty "Models & language" placeholder no key sent reached the app
  # for the rest of the check, while the app was the foreground window
  # with the keyboard focus and clicks still worked; the next check's keys
  # worked at once. No other proof presses Enter into an empty placeholder
  # and goes on with keys. So the keyboard walks go first, to the built
  # pages (Hotkeys, Microphone) before the placeholder (Models and
  # language); then a Tab is tried once more, reported and not judged, to
  # say whether keys still reach the app after that Enter (they did in run
  # 48403732761, so the Enter alone is not the trigger); the mouse and UI
  # Automation's Invoke, which need no keys, come last. Since #259 the
  # Models and language page is built, no longer a placeholder.
  Try-Check "A" "setup" "Setup's three buttons open their pages by keyboard (Tab and Enter), by mouse and by UI Automation" {
    $said = @(); $ok = $true
    $buttons = @("Open Models and language", "Open Microphone", "Open Hotkeys")
    $targets = @{ "Open Models and language" = "Models & language"; "Open Microphone" = "Microphone"; "Open Hotkeys" = "Hotkeys" }
    $resentBefore = $script:resent
    foreach ($button in @("Open Hotkeys", "Open Microphone", "Open Models and language")) {
      $target = $targets[$button]
      $tabs = [array]::IndexOf($buttons, $button) + 1
      Fresh-About $h "Setup"
      # The mark: About is open (the focus, on the Setup tab after the
      # click, is said; the first Tab's own check shows where it started).
      $start = (Slint-State).page; $on = Short (Focused)
      $path = @(); $through = $true
      for ($t = 0; $t -lt $tabs -and $through; $t++) {
        $want = $buttons[$t]
        $press = Press-Seen "Tab" { (Focused).name -eq $want } "the focus on '$want'"
        $through = $press.took; $path += $press.said
      }
      $enter = if ($through) { Press-Seen "Enter" { (Slint-State).page -eq $target } "the $target page" } else { [ordered]@{ took = $false; said = "Enter not sent: a Tab did not arrive" } }
      $page = (Slint-State).page
      if ($start -ne "About" -or -not $enter.took -or $page -ne $target) {
        $ok = $false
        Shot-Client $h "about-setup-keys-$tabs" | ForEach-Object { $_.Dispose() }
        Dump-Tree $h "about-setup-keys-$tabs"
      }
      $said += "$button by keyboard: from $on on '$start', $tabs Tabs ($($path -join '; ')), then $($enter.said); open now '$page'"
    }
    $resent = $script:resent - $resentBefore

    # Report only: does a Tab still reach the app after Enter opened the
    # Models and language page?
    Fresh-About $h "Setup"
    $probe = Press-Seen "Tab" { (Focused).name -eq "Open Models and language" } "the focus on 'Open Models and language'"
    Note "keys after Enter opened the Models and language page (not judged): $($probe.said)"

    foreach ($button in $buttons) {
      $target = $targets[$button]
      Fresh-About $h "Setup"
      $start = (Slint-State).page
      Click-El (Btn $h $button)
      $mouse = Opened-Page $target
      Fresh-About $h "Setup"
      $start2 = (Slint-State).page
      Invoke-El (Btn $h $button)
      $invoked = Opened-Page $target
      if ($start -ne "About" -or $start2 -ne "About" -or $mouse -ne $target -or $invoked -ne $target) { $ok = $false }
      $said += "$button from '$start': a click opened '$mouse'; from '$start2': Invoke opened '$invoked'"
    }
    $title = "Setup's three buttons open their pages by keyboard (Tab and Enter), by mouse and by UI Automation"
    Check "A" "setup" $title (Verdict $ok) ("presses sent again: $resent (each at most 3 sends); " + ($said -join "; "))
  }

  Try-Check "A" "releases" "Release notes: every release, the running one marked, scrolled by keys and the wheel" {
    # How long the tab takes to show the bundled changelog, from the click
    # to the window answering again (every release is built at once).
    Fresh-About $h
    $w = [Diagnostics.Stopwatch]::StartNew()
    Click-El (Tab-Of $h "Release notes")
    $answer = [W]::Answers($h, 5000)
    [void](Wait-Until "the release list" { Find-El $h "Release notes" "List" } 10)
    $openMs = $w.ElapsedMilliseconds
    $report.timings = [ordered]@{ releaseNotesOpenMs = $openMs; windowAnswerMs = $answer }
    Mouse-Away
    $first = @(Releases-Shown $h)
    $installedAtTop = @($first | Where-Object { $_ -like "*Installed*" }).Count
    Shot-Client $h "about-releases" | ForEach-Object { $_.Dispose() }
    Click-El (Tab-Of $h "Release notes"); Press "Tab"; $f = Focused
    Press "End"
    $oldest = Seen "the oldest release" { @(Releases-Shown $h | Where-Object { $_ -like "0.3.0*" }).Count -gt 0 }
    $end = @(Releases-Shown $h)
    $installed = @($end | Where-Object { $_ -like "0.8.0*Installed" }).Count -gt 0
    Press "Home"
    [void](Seen "the newest release" { @(Releases-Shown $h)[0] -eq $first[0] })
    $top = @(Releases-Shown $h)
    $list = Find-El $h "Release notes" "List"; $lc = Center $list
    [K]::MouseTo($lc[0], $lc[1]); Start-Sleep -Milliseconds 200
    for ($i = 0; $i -lt 60; $i++) { [K]::Wheel(-120); Start-Sleep -Milliseconds 20 }
    $moved = Seen "the list to move" { (@(Releases-Shown $h) -join "|") -ne ($top -join "|") }
    $wheeled = @(Releases-Shown $h)
    # 0.8.0 is far down: look for its badge on the way, page by page.
    if (-not $installed) {
      Click-El (Tab-Of $h "Release notes"); Press "Tab"; Press "Home"
      for ($i = 0; $i -lt 80 -and -not $installed; $i++) { Press "PageDown"; $installed = try { [bool](Wait-Until "0.8.0 Installed" { @(Releases-Shown $h | Where-Object { $_ -like "0.8.0*Installed" }).Count -gt 0 } 1) } catch { $false } }
    }
    $ok = $first.Count -ge 2 -and $first[0] -notlike "0.3.0*" -and $installedAtTop -eq 0 -and $f.name -eq "Release notes" -and $oldest -and $top[0] -eq $first[0] -and $moved -and $installed
    Check "A" "releases" "Release notes: every release, the running one marked, scrolled by keys and the wheel" (Verdict $ok) "first in view: $($first -join ' / '); Tab from the tab reached $(Short $f); End showed the oldest (0.3.0): $oldest; Home back to '$($top[0])'; 60 wheel notches moved the list: $moved (now from '$($wheeled[0])'); 0.8.0 marked Installed: $installed; the tab showed the list $openMs ms after the click (the window answered after $answer ms)"
  }

  Try-Check "A" "releases-link" "Releases on GitHub by mouse and by keyboard" {
    Fresh-About $h "Release notes"
    $m = Mark
    Click-El (Btn $h "Releases on GitHub"); $mouse = Heard "open $RELEASES" $m
    # From the tab: the list, then the notes' first link (Enter opens it,
    # through the update screens' link path, as on the "What's new" card).
    $updateCalls = Join-Path $script:dataDir "update-calls.txt"
    $linksOpened = { if (Test-Path $updateCalls) { @(Get-Content $updateCalls | Where-Object { $_ -like "open https://github.com/n8watkins/scribe/*" -and $_ -ne "open $RELEASES" }).Count } else { 0 } }
    $linksBefore = & $linksOpened
    Click-El (Tab-Of $h "Release notes"); Press "Tab"; Press "Tab"; $link = Focused; Press "Enter"
    $linkOpened = try { [bool](Wait-Until "the link to open" { (& $linksOpened) -ge $linksBefore + 1 } 10) } catch { $false }
    Start-Sleep -Milliseconds 400
    $linkOpened = $linkOpened -and (& $linksOpened) -eq $linksBefore + 1
    # Then Tab past every link to the button.
    $f = $null
    for ($i = 0; $i -lt 400; $i++) { Press "Tab"; $f = Focused; if ($f.name -eq "Releases on GitHub" -or $f.name -eq "Minimize") { break } }
    $tabs = $i + 1
    $m = Mark
    Press "Enter"
    $keys = Heard "open $RELEASES" $m
    Check "A" "releases-link" "Releases on GitHub by mouse and by keyboard; a link in the notes opens" (Verdict ($mouse -and $keys -and $f.name -eq "Releases on GitHub" -and $linkOpened)) "a click opened the releases page: $mouse; two Tabs from the tab reached $(Short $link) and Enter opened it: $linkOpened; $tabs Tabs more reached $(Short $f) and Enter opened the releases page again: $keys"
  }

  Try-Check "A" "slint" "The Slint attribution opens slint.dev by mouse and by keyboard" {
    Fresh-About $h
    $m = Mark
    Click-El (Btn $h "Made with Slint"); $mouse = Heard "open $SLINT" $m
    Click-El (Tab-Of $h "App details"); Press "Tab" @() 3; $f = Focused
    $m = Mark
    Press "Enter"
    $keys = Heard "open $SLINT" $m
    Check "A" "slint" "The Slint attribution opens slint.dev by mouse and by keyboard" (Verdict ($mouse -and $keys -and $f.name -eq "Made with Slint")) "a click: $mouse; three Tabs reached $(Short $f), Enter: $keys"
  }

  Try-Check "A" "whats-new" "See what changed opens About on the release notes" {
    Open-Page $h "Home"
    Request "whats-new on"
    $see = try { Wait-Until "See what changed" { Btn $h "See what changed" } 5 } catch { $null }
    Click-El $see
    $page = Opened-Page "About"
    $notes = Seen "the release list" { Find-El $h "Release notes" "List" }
    Fresh-About $h
    $details = [bool](Btn $h "Copy diagnostics")
    Check "A" "whats-new" "See what changed opens About on the release notes" (Verdict ([bool]$see -and $page -eq "About" -and $notes -and $details)) "the line's button: $([bool]$see); it opened '$page' on the release list: $notes; About from the sidebar afterwards opened App details: $details"
  }
  Stop-Shell

  # ---- memory ----
  Try-Check "M" "memory" "Memory: never opened, About on each tab, after leaving it, after closing" {
    Start-Shell "memory" "" @("--minimized")
    Start-Sleep -Seconds 12
    $m0 = Sample "window never opened (12 s after a sign-in start)"
    Second-Launch
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    $m1 = Heap-Sample "window open on Home"
    Open-Page $hm "About"; Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Heap-Sample "About open, App details"
    # Every search walks the whole window (`All-Els`): with the list open
    # it would walk every word, and the app keeps a provider for each
    # element walked. So App details' tab is found before the list opens.
    $detailsAt = Center (Tab-Of $hm "App details")
    Click-El (Tab-Of $hm "Release notes"); Mouse-Away; Start-Sleep -Seconds 2
    $m3 = Heap-Sample "About open, Release notes (the bundled changelog)"
    # Back on App details: what the list's rows and their elements gave
    # back while the page is still open.
    Click-At $detailsAt[0] $detailsAt[1]; Mouse-Away; Start-Sleep -Seconds 2
    Let-Go-Of-Elements
    $m3b = Heap-Sample "About open, back on App details"
    Open-Page $hm "Home"; Mouse-Away; Start-Sleep -Seconds 3
    Let-Go-Of-Elements
    $m4 = Heap-Sample "after leaving About (Home open)"
    # Release notes a second time, left straight for Home: a cache that is
    # full stays the same size, what is lost on each visit would add
    # again. Home's entry is found before the list opens and clicked where
    # it is: a UI Automation search with the list open walks every word of
    # it (in run 48455927529 a visit left that way added 1.99 MB).
    $homeAt = Center (Entry $hm "Home")
    Open-Page $hm "About"; Click-El (Tab-Of $hm "Release notes"); Mouse-Away; Start-Sleep -Seconds 2
    Click-At $homeAt[0] $homeAt[1]; [void](Wait-Until "the Home page" { (Page-Title $hm) -eq "Home" } 10)
    Mouse-Away; Start-Sleep -Seconds 3
    Let-Go-Of-Elements
    $m4b = Heap-Sample "after Release notes a second time (Home open)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    Let-Go-Of-Elements
    $m5 = Heap-Sample "window closed, 5 s after"
    foreach ($m in @($m0, $m1, $m2, $m3, $m3b, $m4, $m4b, $m5)) { [void]$report.memory.Add($m) }
    # Release notes measured 26.8 MB with only the releases in view built
    # (runs 48208640016, 48218186076) and about 292 MB with every release
    # built: at most 60 MB open, and at most 40 MB over App details.
    $notesUp = if ($m3.privateWorkingSetMb -ne $null -and $m2.privateWorkingSetMb -ne $null) { [math]::Round($m3.privateWorkingSetMb - $m2.privateWorkingSetMb, 2) } else { $null }
    # App details reads no release notes: it measured 5.1 MB over Home
    # while every release was parsed and built for it (run 48420789313),
    # 0.82 MB once built only for Release notes (run 48429686408). At most
    # 2 MB. With the rows built only as they come into view (run
    # 48446005847), leaving Release notes for App details gave back 11.3
    # of its 14.36 MB; leaving the page, which drops the parsed changelog
    # and the controller, gave back 0.02 MB more; the closed window held
    # 7.43 MB, as after five trips to Hotkeys (7.41). What Home keeps
    # (3.42 MB in run 48462008591) is held by the window, not the page:
    # at most 4 MB, and closed at most 8 MB, the limit of every page
    # (docs/PARITY.md). In run 48455927529 a second visit left by a UI
    # Automation search over the open list added 1.99 MB and the closed
    # window held 8.65 MB; this check now leaves the list by where the
    # controls are, so it measures the page, not the search (1.18 MB and
    # 7.55 MB in run 48462008591). What a second visit adds is reported
    # here and judged by the shell's round-trip check: every page grows a
    # little each visit (Hotkeys about 0.4 MB a trip on the same run).
    $detailsUp = if ($m2.privateWorkingSetMb -ne $null -and $m1.privateWorkingSetMb -ne $null) { [math]::Round($m2.privateWorkingSetMb - $m1.privateWorkingSetMb, 2) } else { $null }
    $kept = if ($m4.privateWorkingSetMb -ne $null -and $m1.privateWorkingSetMb -ne $null) { [math]::Round($m4.privateWorkingSetMb - $m1.privateWorkingSetMb, 2) } else { $null }
    $again = if ($m4b.privateWorkingSetMb -ne $null -and $m4.privateWorkingSetMb -ne $null) { [math]::Round($m4b.privateWorkingSetMb - $m4.privateWorkingSetMb, 2) } else { $null }
    $tabBack = if ($m3.privateWorkingSetMb -ne $null -and $m3b.privateWorkingSetMb -ne $null) { [math]::Round($m3.privateWorkingSetMb - $m3b.privateWorkingSetMb, 2) } else { $null }
    $pageBack = if ($m3b.privateWorkingSetMb -ne $null -and $m4.privateWorkingSetMb -ne $null) { [math]::Round($m3b.privateWorkingSetMb - $m4.privateWorkingSetMb, 2) } else { $null }
    $ok = $m0.privateWorkingSetMb -ne $null -and $m0.privateWorkingSetMb -le 2.6 -and -not $m5.windowExists -and $m3.windowExists -and $m3.privateWorkingSetMb -ne $null -and $m3.privateWorkingSetMb -le 60 -and $notesUp -ne $null -and $notesUp -le 40 -and $detailsUp -ne $null -and $detailsUp -le 2 -and $kept -ne $null -and $kept -le 4 -and $m5.privateWorkingSetMb -ne $null -and $m5.privateWorkingSetMb -le 8
    Check "M" "memory" "Memory: never opened, About on each tab, after leaving it, after closing" (Verdict $ok) ((($report.memory | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB (commit $($_.privateBytesMb) MB$(if ($null -ne $_.heapMb) { ", Rust heap $($_.heapMb) MB" }))" }) -join "; ") + "; App details over Home: $detailsUp MB (at most 2); Release notes over App details: $notesUp MB (at most 40; Release notes at most 60 MB, never opened at most 2.6 MB); given back by leaving Release notes for App details: $tabBack MB, then by leaving the page: $pageBack MB (not judged); Home open after Release notes over Home open before it: $kept MB (at most 4; not the page's data: leaving the page gives back nothing more, and closing the window returns to what other pages leave); a second visit added $again MB (reported; judged by the shell's round-trip check, as every page grows a little each visit); closed $($m5.privateWorkingSetMb) MB (at most 8)")
    Stop-Shell
  }

  # What a round trip from Home to About costs, beside one to Hotkeys (a
  # built page with no notes): the same steps as Home's memory proof, once
  # for each page in a shell of its own. Reported, not judged.
  Try-Check "M" "round trips" "Memory: five round trips from Home to About, and to Hotkeys (reported)" {
    $trips = @()
    foreach ($other in @("About", "Hotkeys")) {
      Start-Shell "trips-$other"
      $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
      $t0 = Sample "$other trips: Home open"
      Open-Page $hm $other; Open-Page $hm "Home"; Mouse-Away; Start-Sleep -Seconds 2
      $t1 = Sample "$other trips: Home open after $other once"
      for ($i = 0; $i -lt 5; $i++) { Open-Page $hm $other; Open-Page $hm "Home" }
      Mouse-Away; Start-Sleep -Seconds 2
      $t2 = Sample "$other trips: Home open after five more"
      Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
      $t3 = Sample "$other trips: window closed, 5 s after"
      Stop-Shell
      foreach ($m in @($t0, $t1, $t2, $t3)) { [void]$report.memory.Add($m) }
      $trips += "${other}: Home $($t0.privateWorkingSetMb), after once $($t1.privateWorkingSetMb), after five more $($t2.privateWorkingSetMb) (adds $([math]::Round($t2.privateWorkingSetMb - $t1.privateWorkingSetMb, 2))), closed $($t3.privateWorkingSetMb) MB"
    }
    Note ("memory, five round trips from Home (not judged): " + ($trips -join "; "))
  }
}

# ---- the look ------------------------------------------------------------------
$LOOK_SCENES = [ordered]@{ details = "app-details"; releases = "release-notes"; features = "features"; setup = "setup" }
$CARDS = @{ details = "DetailsCard 0"; releases = "ReleasesCard 0"; features = "FeaturesCard 0"; setup = "SetupCard 0" }
$TAB_NAMES = @("App details", "Release notes", "What Scribe does", "Setup")
# Today's box and the native one for each part of a scene, as
# gallery/web/about-boxes.mjs pairs them.
function Box-Pairs([string]$scene, $g, $n) {
  $p = [ordered]@{ tabStrip = @($n.'Tabs 0', $g.tabs); card = @($n.($CARDS[$scene]), $g.card) }
  for ($i = 0; $i -lt 4; $i++) { $p["tab $($TAB_NAMES[$i])"] = @($n."$($TAB_NAMES[$i]) (Tab)", $(if ($g.tabList) { $g.tabList[$i] })) }
  if ($scene -ne "releases") { $p.lead = @($n.'Lead 0', $g.lead) }
  switch ($scene) {
    "details" {
      for ($i = 0; $i -lt @($g.blocks).Count; $i++) { $p["block $i"] = @($n."Block $i", $g.blocks[$i]) }
      $p.openGeneral = @($n.'Open General (Button)', $g.buttons[0]); $p.copyDiagnostics = @($n.'Copy diagnostics (Button)', $g.buttons[1])
    }
    "releases" {
      $p.list = @($n.'ReleaseList 0', $g.releaseList)
      for ($i = 0; $i -lt @($g.releases).Count; $i++) { $p["release $i"] = @($n."ReleaseItem $i", $g.releases[$i]) }
      $p.releasesOnGitHub = @($n.'Releases on GitHub (Button)', $g.releasesAll)
    }
    "features" { for ($i = 0; $i -lt @($g.features).Count; $i++) { $p["feature $i"] = @($n."FeatureCard $i", $g.features[$i]) } }
    "setup" {
      for ($i = 0; $i -lt @($g.steps).Count; $i++) { $p["step $i"] = @($n."Step $i", $g.steps[$i]) }
      $names = @("Open Models and language", "Open Microphone", "Open Hotkeys")
      for ($i = 0; $i -lt 3; $i++) { $p[$names[$i]] = @($n."$($names[$i]) (Button)", $g.buttons[$i]) }
    }
  }
  $p
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int]($fac * 100)
  $todayDir = Join-Path $Today "about"
  $geoFile = Join-Path $todayDir "geometry.json"
  $tg = if (Test-Path $geoFile) { Get-Content -Raw $geoFile | ConvertFrom-Json } else { $null }
  # Today's capture of the page failed (frame-capture.mjs --about writes why):
  # a failed look at every scale, with the reason, and nothing compared.
  $why = Join-Path $todayDir "capture-failed.txt"
  if (Test-Path $why) {
    $reason = (Get-Content -Raw $why)
    Check "L" "about-look-$pct" "The About page beside today's, at $pct%" "fail" "today's About page was not captured: $reason"
    Check "L" "about-boxes-$pct" "Every measured box of the four tabs within one device pixel of today's, at $pct%" "fail" "nothing compared: today's About page was not captured"
    return
  }
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
  Request "size $Width $Height"
  Request "badge off"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 600
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $toPx = { param($b) if (-not $b) { return $null }; @([int][math]::Floor($b[0] * $fac), [int][math]::Floor($b[1] * $fac), [int][math]::Ceiling($b[2] * $fac), [int][math]::Ceiling($b[3] * $fac)) }
  $pairs = New-Object System.Collections.ArrayList
  $boxes = [ordered]@{}; $worst = 0.0; $worstAt = ""; $unmeasured = @(); $excused = @()
  # Boxes each scene compares, written as the sum of its parts (a total
  # typed by hand said 10 for releases, whose parts are 11: run
  # 48238010466): the tab strip, the card and the four tabs, then details'
  # lead, four blocks and two buttons; releases' list, three releases
  # (less those excused) and its button; features' lead and six cards;
  # setup's lead, three steps and three buttons.
  $common = 1 + 1 + 4
  $BOX_COUNT = @{ details = $common + 1 + 4 + 2; releases = $common + 1 + 3 + 1; features = $common + 1 + 6; setup = $common + 1 + 3 + 3 }
  foreach ($theme in @("midnight", "daylight")) {
    Request "theme $theme"
    foreach ($scene in $LOOK_SCENES.Keys) {
      Request "page Home"; Request "page About"; Request "about-tab $($LOOK_SCENES[$scene])"
      [void](Bring-Front $h); Mouse-Away; Start-Sleep -Milliseconds 1200
      $nb = Shot-Client $h "look-$pct\native-$scene-$theme"
      $tf = Join-Path $todayDir "$scene-$theme.png"
      $pair = [ordered]@{ scene = $scene; theme = $theme; scale = $pct; native = @($nb.Width, $nb.Height) }
      if (Test-Path $tf) {
        $tb = [Drawing.Bitmap]::FromFile($tf)
        $pair.today = @($tb.Width, $tb.Height)
        $tw = $tb.Width; $th = $tb.Height
        $regions = [ordered]@{
          whole = @(0, 0, $tw, $th)
          page = @([int][math]::Round(190 * $fac), [int][math]::Round(32 * $fac), ($tw - [int][math]::Round(190 * $fac)), ($th - [int][math]::Round(32 * $fac)))
        }
        $g = if ($tg) { $tg.$scene } else { $null }
        if ($g) { foreach ($k in @("tabs", "card")) { if ($g.$k) { $regions[$k] = & $toPx $g.$k } } }
        $pair.differing = [ordered]@{}
        foreach ($k in $regions.Keys) {
          $r = $regions[$k]; if (-not $r) { continue }
          $d = [Px]::Diff($tb, $nb, $r[0], $r[1], $r[2], $r[3], 24).Split(",")
          $pair.differing[$k] = [ordered]@{ pixels = [int]$d[0]; of = [int]$d[1]; percent = if ([int]$d[1]) { [math]::Round(100.0 * [int]$d[0] / [int]$d[1], 2) } else { 0 }; maxChannelDelta = [int]$d[2] }
        }
        [Px]::SideBySide($tb, $nb, 24, (Join-Path $dir "pair-$scene-$theme.png"))
        Copy-Item $tf (Join-Path $dir "today-$scene-$theme.png")
        $tb.Dispose()
      } else { $pair.missing = "no picture of today's $scene in $theme" }
      # Box by box (Midnight): the page as Slint lays it out in the shell's
      # own font at this scale and window size (`tests/about_pictures.rs`,
      # `SCRIBE_ABOUT_FONT=system`) beside today's, in device pixels.
      $ngFile = Join-Path $NativeGeometry "$scene-geometry-$pct.json"
      if ($theme -eq "midnight" -and $g -and $NativeGeometry -and (Test-Path $ngFile)) {
        $ng = Get-Content -Raw $ngFile | ConvertFrom-Json
        $parts = Box-Pairs $scene $g $ng
        $eb = [ordered]@{}
        foreach ($k in $parts.Keys) {
          $nb2 = $parts[$k][0]; $t = $parts[$k][1]
          # The native list builds only the releases in its view; today's
          # page gives its first three whatever the list shows. A release
          # today lays out past the list's bottom is excused, with why.
          if (-not $nb2 -and $t -and $k -like "release *" -and $g.releaseList -and ($t[1] + $t[3]) -gt ($g.releaseList[1] + $g.releaseList[3])) {
            $excused += "$scene $k (today's ends past the list's bottom; the native list builds only the releases in view)"; continue
          }
          if (-not $nb2 -or -not $t) { $unmeasured += "$scene $k"; continue }
          $n = @(($nb2[0] * $fac), ($nb2[1] * $fac), (($nb2[0] + $nb2[2]) * $fac), (($nb2[1] + $nb2[3]) * $fac))
          $d = @(($t[0] * $fac), ($t[1] * $fac), (($t[0] + $t[2]) * $fac), (($t[1] + $t[3]) * $fac))
          $apart = @(0..3 | ForEach-Object { [math]::Round($n[$_] - $d[$_], 2) })
          foreach ($a in $apart) { if ([math]::Abs($a) -gt $worst) { $worst = [math]::Abs($a); $worstAt = "$scene $k" } }
          $eb[$k] = [ordered]@{ native = @($n | ForEach-Object { [math]::Round($_, 2) }); today = @($d | ForEach-Object { [math]::Round($_, 2) }); apart = $apart }
        }
        $boxes[$scene] = $eb
      } elseif ($theme -eq "midnight") { $unmeasured += "$scene (no geometry)" }
      $nb.Dispose()
      [void]$pairs.Add($pair)
      Log ("look $pct% $scene ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 6))
    }
  }
  $report.look["about$pct"] = $pairs
  $report.look["boxes$pct"] = [ordered]@{ worstDevicePx = $worst; worstAt = $worstAt; unmeasured = $unmeasured; parts = $boxes }
  $missing = @($pairs | Where-Object { $_.missing })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  # Runs 48208640016 and 48218186076 measured at most 7.1% (the feature
  # cards' glow) at any scale: a region over 10% fails.
  $over = @(foreach ($p in $pairs) { if ($p.differing) { foreach ($k in $p.differing.Keys) { if ($p.differing[$k].percent -gt 10) { "$($p.scene) $($p.theme) $k $($p.differing[$k].percent)%" } } } })
  Check "L" "about-look-$pct" "The About page beside today's, at $pct%, every region within 10% of pixels apart" (Verdict ($missing.Count -eq 0 -and $pairs.Count -eq 8 -and $over.Count -eq 0)) "share of pixels more than 24 of 255 apart in a channel, per region: $said$(if ($over.Count) { '; over 10%: ' + ($over -join ', ') })"
  $boxSaid = (@($boxes.Keys) | ForEach-Object { $s = $_; (@($boxes[$s].Keys) | ForEach-Object { "$s $_ $($boxes[$s][$_].apart -join '/')" }) -join "; " }) -join "; "
  # Each scene compared as many boxes as it should, less those excused.
  $counts = @(foreach ($s in $BOX_COUNT.Keys) { $want = $BOX_COUNT[$s] - @($excused | Where-Object { $_ -like "$s *" }).Count; $got = if ($boxes[$s]) { @($boxes[$s].Keys).Count } else { 0 }; [ordered]@{ scene = $s; want = $want; got = $got } })
  $short = @($counts | Where-Object { $_.got -ne $_.want })
  $countSaid = ($counts | ForEach-Object { "$($_.scene) $($_.got) of $($_.want)" }) -join ", "
  Check "L" "about-boxes-$pct" "Every measured box of the four tabs within one device pixel of today's, at $pct%" (Verdict ($boxes.Count -eq 4 -and $unmeasured.Count -eq 0 -and $short.Count -eq 0 -and $worst -le 1.05)) "worst edge $worst device px ($worstAt); boxes compared: $countSaid; per box, left/top/right/bottom apart in device px: $boxSaid$(if ($excused.Count) { '; excused: ' + ($excused -join ', ') })$(if ($unmeasured.Count) { '; not measured: ' + ($unmeasured -join ', ') })"
  Stop-Shell
}

# ---- the run ---------------------------------------------------------------------
try {
  $os = Get-CimInstance Win32_OperatingSystem
  $report.machine.os = "$($os.Caption) $($os.Version)"
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null; Start-Sleep -Seconds 2 } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
  $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $report.machine.screen = "$($screen.Width)x$($screen.Height)"
  Log "machine: $($report.machine.os), screen $($report.machine.screen)"
  if ($Look) { Run-Look } else { Run-Proofs }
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
