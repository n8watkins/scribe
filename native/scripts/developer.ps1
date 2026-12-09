# The Stage 4 proofs of the native Developer page (docs/PARITY.md,
# "Developer, behavior by behavior"), on a hosted Windows runner: the
# release exe's real window on the fixture Developer engine
# (`--frame-proof`: no real hotkeys are loaded or saved by the page, every
# command it hears written to developer-calls.txt), driven with real keys
# and mouse (SendInput) and read back through UI Automation and the screen.
#
#   D  every behavior of today's page: the window's size, each "More" link,
#      "Load production defaults" by mouse and by keyboard with its line
#      after (the success sentence, the binds it could not register, the
#      refusal in the error line, read out at once), and the native copy's
#      own state without global hotkeys (the default start, no --hotkeys);
#   K  every control named for a screen reader and reached by Tab and
#      Shift+Tab in today's order;
#   H  a copy started with --hotkeys holds its own hotkeys while it runs and
#      leaves none registered and no setting of the runner's user changed
#      once it is gone;
#   M  memory: the window open on Home, the page open, left, and the window
#      closed.
#
# With -Look it draws the page in each pictured state beside today's
# (-Today\developer, from native/gallery/web/frame-capture.mjs --developer)
# in Midnight and Daylight instead, and measures every box of the default
# page against today's, edge by edge in device pixels (the native boxes from
# -NativeGeometry: tests/developer_pictures.rs with
# SCRIBE_DEVELOPER_PICTURES and SCRIBE_DEVELOPER_FONT=system).
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground, and one run registers global hotkeys. It refuses to run
# anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\developer.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out developer-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "developer-out",
  [switch]$Look,
  [string]$Today = "",
  [string]$Scale = "1",
  [int]$Width = 1120,
  [int]$Height = 760,
  [string]$NativeGeometry = "",
  [switch]$ReportOnly,
  [int]$LimitSeconds = 1800
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "developer.ps1 takes the keyboard, the mouse and the screen and registers global hotkeys: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-developer-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
# The pages Page-Title knows by their heading (Developer it knows itself).
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "developer.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# The page's words (ui/pages/developer.slint, src/pages/developer/model.rs).
$DV_LOAD = "Load production defaults"
$DV_LOADED = "Loaded your production binds. Quit stable Scribe to avoid conflicts."
$DV_UNREGISTERED = "Saved your production binds, but 2 binds could not be registered. The Hotkeys page says why."
$DV_REFUSED = "The settings could not be saved."
$DV_OFF = "Started without --hotkeys: this copy takes no hotkeys."
$DV_HINT = "Resize the window to watch these update live. More developer diagnostics will land in this panel."
$DV_ROWS = @("Content size (CSS px)", "Outer window (physical px)", "Load my production defaults")
$DV_MORES = @($DV_ROWS | ForEach-Object { "More about $_" })

# UI Automation's LiveSetting (UIA_LiveSettingPropertyId, 30135; AccessKit
# gives it from Slint's `accessible-live-region`): 2 is Assertive, read out
# at once. The managed client's schema predates it (reading it there gives
# "Unsupported Property", run 48279137456), so it is read through UI
# Automation's own COM interface: the element at a point, then the
# property, with the element's name (30005) to show which one was read.
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
namespace DV {
  [StructLayout(LayoutKind.Sequential)] public struct UiaPoint { public int X; public int Y; }
  [ComImport, Guid("d22108aa-8ac5-49a5-837b-37bbb3d7591e"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  public interface IUiaElement {
    void SetFocus(); void GetRuntimeId(); void FindFirst(); void FindAll();
    void FindFirstBuildCache(); void FindAllBuildCache(); void BuildUpdatedCache();
    [return: MarshalAs(UnmanagedType.Struct)] object GetCurrentPropertyValue(int propertyId);
  }
  [ComImport, Guid("30cbe57d-d9d0-452a-ab13-7ac5ac4825ee"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  public interface IUia {
    void CompareElements(); void CompareRuntimeIds(); void GetRootElement(); void ElementFromHandle();
    IUiaElement ElementFromPoint(UiaPoint pt);
  }
  [ComImport, Guid("ff48dba4-60ef-4201-aa87-54103eef594e")] public class CUia { }
  public static class Live {
    // The name and the live setting of the element at a screen point.
    public static object[] At(int x, int y) {
      var uia = (IUia)new CUia();
      var p = new UiaPoint(); p.X = x; p.Y = y;
      var e = uia.ElementFromPoint(p);
      return new object[] { e.GetCurrentPropertyValue(30005), e.GetCurrentPropertyValue(30135) };
    }
  }
}
"@

Add-Type -Namespace DV -Name Hot -MemberDefinition @"
[DllImport("user32.dll", SetLastError = true)] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);
[DllImport("user32.dll", SetLastError = true)] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);
"@
# The keyed hotkeys a Scribe Dev data folder starts with (the Dev defaults,
# crates/scribe-core/src/settings.rs) and the production ones the page would
# load, as RegisterHotKey's modifiers (Alt 1, Ctrl 2, Shift 4) and key.
$DV_DEV_KEYS = [ordered]@{ "Ctrl+Alt+Shift+V" = @(7, 0x56); "Ctrl+Alt+Shift+F" = @(7, 0x46); "Ctrl+Alt+Shift+X" = @(7, 0x58) }
$DV_PROD_KEYS = [ordered]@{ "Ctrl+Alt+V" = @(3, 0x56); "Ctrl+Alt+F" = @(3, 0x46) }
# Whether this script could take the hotkey (nobody holds it); given back at once.
function Free-Hotkey($pair) {
  $got = [DV.Hot]::RegisterHotKey([IntPtr]::Zero, 0x5C1, [uint32]$pair[0], [uint32]$pair[1])
  if ($got) { [void][DV.Hot]::UnregisterHotKey([IntPtr]::Zero, 0x5C1) }
  [bool]$got
}
# The current user's sign-in entries, which a Scribe copy could write.
function Run-Values {
  $key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
  if (-not (Test-Path $key)) { return @() }
  @((Get-Item $key).Property | Sort-Object)
}

# ---- the page --------------------------------------------------------------------
function Calls { $f = Join-Path $script:dataDir "developer-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Times([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
function Heard([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the Developer engine to hear '$call' $count times" { (Times $call) -ge $count } 10); $true } catch { $false }
}
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Shows($h, [string]$text, [string]$what) { Wait-Shown $h { param($w) [bool](Has-Text $w $text) } $what }
function Gone($h, [string]$text, [string]$what) { Wait-Shown $h { param($w) [bool](-not (Has-Text $w $text)) } $what }
function Enabled($e) { [bool]($e -and $e.Current.IsEnabled) }
# The live setting (0 off, 1 polite, 2 assertive) of the notice showing
# the text, read at a point in its own left padding (10 px, no child
# there), with the name of the element found at that point; -1 and why
# when it cannot be read.
function Live($h, [string]$text) {
  # The notice and its own label can both carry the text: the widest is the
  # notice.
  $all = @(Find-All $h "Text" | Where-Object { try { $_.Current.Name -eq $text } catch { $false } })
  if ($all.Count -eq 0) { return [ordered]@{ value = -1; name = ""; why = "no element shows the text" } }
  $r = @($all | ForEach-Object { Rect-Of $_ } | Sort-Object { $_.w } -Descending)[0]
  $x = $r.x + 3; $y = $r.y + [int]($r.h / 2)
  try {
    $got = [DV.Live]::At($x, $y)
    [ordered]@{ value = [int]$got[1]; name = "$($got[0])"; why = "" }
  } catch { [ordered]@{ value = -1; name = ""; why = "$($_.Exception.Message) (at $x, $y)" } }
}
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
# The page opened fresh (another page first, so its state starts over),
# after the requests given, which the page reads when it opens.
function Fresh-Page($h, [string[]]$requests = @()) {
  Open-Page $h "Home"
  foreach ($r in $requests) { Request $r }
  Open-Page $h "Developer"
  [void](Wait-Until "the Developer page's cards" { Find-El $h "Window resolution" "Group" } 10)
  Mouse-Away
}
# A shell with the Developer page in the sidebar (General > Developer
# settings), its window in front.
function Start-Developer([string]$name, [string[]]$more = @()) {
  Start-Shell $name "" $more
  $hw = Wait-Window; Start-Sleep -Seconds 3
  $script:logicalW = 1120
  Request "size 1120 760"
  [void](Bring-Front $hw)
  Request "developer on"
  [void](Wait-Until "the Developer entry" { Entry $hw "Developer" } 10)
  $hw
}

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  $runBefore = Run-Values

  # A copy started as every proof starts it, without --hotkeys: the
  # page's default state there.
  $h = Start-Developer "developer"

  Try-Check "D" "no-hotkeys" "Without --hotkeys the button is off, the card says why, and nothing loads" {
    Fresh-Page $h
    $said = Shows $h $DV_OFF "the line saying this copy takes no hotkeys"
    $b = Btn $h $DV_LOAD
    $off = $b -and -not (Enabled $b)
    Shot-Client $h "no-hotkeys" | ForEach-Object { $_.Dispose() }
    # What would load were the button on: a click on it, and the keyboard,
    # which must pass it by (the three More links, then out of the page).
    # The mark: the loads heard before the click. After it, the page's own
    # engine thread is asked to run everything queued (`developer-idle`), so
    # a load the click had queued is in the journal before it is read.
    $mark = Times "load production defaults"
    if ($b) { Click-El $b; Mouse-Away }
    [void](Answer)
    Request "developer-idle"
    $idle = $false
    try { [void](Wait-Until "the Developer page's engine thread to run every job queued before" { if ((Answer) -eq "idle") { $true } } 20); $idle = $true } catch {}
    $after = (Times "load production defaults") - $mark
    $quiet = $idle -and $after -eq 0
    Click-El (Entry $h "Developer"); Mouse-Away
    $stops = Tab-Path $h 5
    $skipped = -not ($stops | Where-Object { $_ -eq "Button '$DV_LOAD'" })
    $asked = Heard "hotkeys enabled"
    $noLine = -not (Has-Text $h $DV_LOADED)
    Check-All "no-hotkeys" "Without --hotkeys the button is off, the card says why, and nothing loads" ([ordered]@{
      "the page asked whether this copy takes hotkeys" = $asked
      "the card says '$DV_OFF'" = $said
      "the '$DV_LOAD' button is there and disabled" = @([bool]$off, "found: $([bool]$b), enabled: $(Enabled $b)")
      "Tab passes the button by" = @([bool]$skipped, "Tab went $($stops -join ' > ')")
      "a click reached no load" = @([bool]$quiet, "the page's thread ran its queue: $idle; loads after the mark: $after (before it: $mark)")
      "no success line" = $noLine
    }) "" "D"
  }

  Try-Check "D" "size" "The window's size, in CSS and device pixels, follows a resize" {
    Fresh-Page $h
    $c = Client $h
    $fac = Scale-Of $h
    $css = "$([math]::Round($c.w / $fac)) x $([math]::Round($c.h / $fac))"
    $dev = "$($c.w) x $($c.h)"
    $first = Shows $h $css "the content size $css"
    $both = [bool](@(Find-All $h "Text" | Where-Object { $_.Current.Name -eq $dev }).Count)
    Request "size 1000 700"
    [void](Wait-Until "the window to take its new size" { (Client $h).w -ne $c.w } 10)
    $c2 = Client $h
    $css2 = "$([math]::Round($c2.w / $fac)) x $([math]::Round($c2.h / $fac))"
    $followed = Shows $h $css2 "the new content size $css2"
    $hint = Has-Text $h $DV_HINT
    Request "size 1120 760"
    Check-All "size" "The window's size, in CSS and device pixels, follows a resize" ([ordered]@{
      "the content size says $css" = $first
      "the outer size says $dev (the client area in device pixels)" = $both
      "after a resize it says $css2" = $followed
      "the hint is there" = $hint
    }) "scale $fac" "D"
  }
  Stop-Shell

  # A copy started with --hotkeys: the page's button is on.
  $devFreeBefore = [ordered]@{}; foreach ($k in $DV_DEV_KEYS.Keys) { $devFreeBefore[$k] = Free-Hotkey $DV_DEV_KEYS[$k] }
  $h = Start-Developer "developer-hotkeys" @("--hotkeys")
  $heldWhileRunning = [ordered]@{}; foreach ($k in $DV_DEV_KEYS.Keys) { $heldWhileRunning[$k] = -not (Free-Hotkey $DV_DEV_KEYS[$k]) }

  Try-Check "K" "names" "Every control and card is named for a screen reader" {
    Fresh-Page $h
    Dump-Tree $h "developer"
    $want = @($DV_MORES + @($DV_LOAD))
    $missing = @($want | Where-Object { -not (Btn $h $_) })
    $groups = @(@("Window resolution", "Developer hotkeys") + $DV_ROWS | Where-Object { -not (Find-El $h $_ "Group") })
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Hyperlink", "CheckBox") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    $plainMore = [bool](Btn $h "More")
    Check-All "names" "Every control and card is named for a screen reader" ([ordered]@{
      "missing buttons: $(if ($missing.Count) { $missing -join ', ' } else { 'none' })" = ($missing.Count -eq 0)
      "missing groups: $(if ($groups.Count) { $groups -join ', ' } else { 'none' })" = ($groups.Count -eq 0)
      "nameless controls: $(if ($nameless.Count) { $nameless -join '; ' } else { 'none' })" = ($nameless.Count -eq 0)
      "no link named only 'More'" = (-not $plainMore)
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab and Shift+Tab walk the three More links and the button in today's order" {
    Fresh-Page $h
    $before = Times "load production defaults"
    Click-El (Btn $h $DV_LOAD); Mouse-Away
    [void](Heard "load production defaults" ($before + 1))
    $start = Focused
    $back = @(); for ($i = 0; $i -lt 3; $i++) { Press "Tab" @("Shift"); $back += (Short (Focused)) }
    $fwd = Tab-Path $h 3
    $wantBack = @($DV_MORES[2], $DV_MORES[1], $DV_MORES[0])
    $wantFwd = @($DV_MORES[1], $DV_MORES[2], $DV_LOAD)
    $names = { param($list) @($list | ForEach-Object { ($_ -split " '", 2)[1].TrimEnd("'") }) }
    $okBack = ((& $names $back) -join "|") -eq ($wantBack -join "|")
    $okFwd = ((& $names $fwd) -join "|") -eq ($wantFwd -join "|")
    Set-Content (Join-Path $out "tab-stops.txt") (@("start: $(Short $start)") + @($back | ForEach-Object { "shift+tab: $_" }) + @($fwd | ForEach-Object { "tab: $_" })) -Encoding utf8
    Check-All "tab-order" "Tab and Shift+Tab walk the three More links and the button in today's order" ([ordered]@{
      "a click left the focus on '$DV_LOAD'" = @([bool]($start.name -eq $DV_LOAD), (Short $start))
      "Shift+Tab went $($back -join ' > ')" = $okBack
      "Tab went $($fwd -join ' > ')" = $okFwd
    }) "" "K"
  }

  Try-Check "D" "more" "Each More link, reached by Tab and opened by Enter, gives way and leaves the others" {
    Fresh-Page $h
    $seen = [ordered]@{}
    Click-El (Btn $h $DV_LOAD); Mouse-Away
    for ($i = 2; $i -ge 0; $i--) {
      $name = $DV_MORES[$i]
      $path = ShiftTab-To $h $name 6
      Press "Enter"
      $gone = Wait-Shown $h { param($w) [bool](-not (Btn $w $name)) } "$name to give way"
      $others = if ($i -gt 0) { @($DV_MORES[0..($i - 1)] | Where-Object { -not (Btn $h $_) }) } else { @() }
      $seen[$name] = @([bool]($gone -and $others.Count -eq 0), "reached by $($path -join ' > '); gone after Enter: $gone; the links before it still there: $(if ($others.Count) { 'no, ' + ($others -join ', ') + ' missing' } else { 'yes' })")
      Click-El (Btn $h $DV_LOAD); Mouse-Away
    }
    Shot-Client $h "mores-open" | ForEach-Object { $_.Dispose() }
    $facts = [ordered]@{}
    foreach ($k in $seen.Keys) { $facts["$k opened by Enter"] = $seen[$k] }
    $facts["no More link left"] = [bool](@($DV_MORES | Where-Object { Btn $h $_ }).Count -eq 0)
    Check-All "more" "Each More link, reached by Tab and opened by Enter, gives way and leaves the others" $facts "the words behind each are proven headless (tests/developer.rs): UI Automation does not carry a Slint description (native/README.md, lesson 3)" "D"
  }

  Try-Check "D" "load" "Load production defaults by mouse, Space and Enter, with today's line after it" {
    Fresh-Page $h
    $n = Times "load production defaults"
    Click-El (Btn $h $DV_LOAD); Mouse-Away
    $byClick = Heard "load production defaults" ($n + 1)
    $lineClick = Shows $h $DV_LOADED "the success line after a click"
    $f = Focused
    Press "Space"
    $bySpace = Heard "load production defaults" ($n + 2)
    $lineSpace = Shows $h $DV_LOADED "the success line after Space"
    Press "Enter"
    $byEnter = Heard "load production defaults" ($n + 3)
    $lineEnter = Shows $h $DV_LOADED "the success line after Enter"
    $on = Enabled (Btn $h $DV_LOAD)
    Shot-Client $h "loaded" | ForEach-Object { $_.Dispose() }
    Check-All "load" "Load production defaults by mouse, Space and Enter, with today's line after it" ([ordered]@{
      "a click loaded" = $byClick
      "the line said '$DV_LOADED'" = $lineClick
      "the focus stayed on the button" = @([bool]($f.name -eq $DV_LOAD), (Short $f))
      "Space loaded" = $bySpace
      "the line after Space" = $lineSpace
      "Enter loaded" = $byEnter
      "the line after Enter" = $lineEnter
      "the button is on again" = $on
    }) "loads heard in all: $(Times 'load production defaults')" "D"
  }

  Try-Check "D" "unregistered" "Binds it could not register: the count, not the success line" {
    Fresh-Page $h @("developer-unregistered 2")
    $n = Times "load production defaults"
    Click-El (Btn $h $DV_LOAD); Mouse-Away
    $loaded = Heard "load production defaults" ($n + 1)
    $said = Shows $h $DV_UNREGISTERED "the count of binds not registered"
    $noSuccess = -not (Has-Text $h $DV_LOADED)
    Shot-Client $h "unregistered" | ForEach-Object { $_.Dispose() }
    Request "developer-unregistered 0"
    Check-All "unregistered" "Binds it could not register: the count, not the success line" ([ordered]@{
      "the click loaded" = $loaded
      "the line said '$DV_UNREGISTERED'" = $said
      "no success line" = $noSuccess
    }) "" "D"
  }

  Try-Check "D" "refused" "A refused load: its words in the error line, read out at once" {
    Fresh-Page $h @("developer-fail $DV_REFUSED")
    $n = Times "load production defaults"
    [void](Tab-To $h $DV_LOAD 8)
    Press "Enter"
    $asked = Heard "load production defaults" ($n + 1)
    $said = Shows $h $DV_REFUSED "the refusal's words"
    $live = Live $h $DV_REFUSED
    $noSuccess = -not (Has-Text $h $DV_LOADED)
    $on = Enabled (Btn $h $DV_LOAD)
    Shot-Client $h "refused" | ForEach-Object { $_.Dispose() }
    # The next load starts the line over: the error goes.
    Click-El (Btn $h $DV_LOAD); Mouse-Away
    $again = Heard "load production defaults" ($n + 2)
    $cleared = Gone $h $DV_REFUSED "the error line to go after the next load"
    Check-All "refused" "A refused load: its words in the error line, read out at once" ([ordered]@{
      "Tab and Enter asked the engine" = $asked
      "the line said '$DV_REFUSED'" = $said
      "it is an assertive live region (UI Automation LiveSetting 2)" = @([bool]($live.value -eq 2 -and $live.name -eq $DV_REFUSED), "LiveSetting read: $($live.value), on the element named '$($live.name)'$(if ($live.why) { '; ' + $live.why })")
      "no success line" = $noSuccess
      "the button is on again" = $on
      "the next load cleared it" = @([bool]($again -and $cleared), "loaded again: $again, the line gone: $cleared")
    }) "" "D"
  }

  $heldAtEnd = [ordered]@{}; foreach ($k in $DV_DEV_KEYS.Keys) { $heldAtEnd[$k] = -not (Free-Hotkey $DV_DEV_KEYS[$k]) }
  Stop-Shell
  Start-Sleep -Seconds 1

  Try-Check "H" "hotkeys-left" "A copy with --hotkeys leaves no hotkey registered and no setting of the user changed" {
    $freeAfter = [ordered]@{}; foreach ($k in $DV_DEV_KEYS.Keys) { $freeAfter[$k] = Free-Hotkey $DV_DEV_KEYS[$k] }
    $prodFree = [ordered]@{}; foreach ($k in $DV_PROD_KEYS.Keys) { $prodFree[$k] = Free-Hotkey $DV_PROD_KEYS[$k] }
    $runAfter = Run-Values
    $added = @($runAfter | Where-Object { $_ -notin $runBefore })
    $own = @(Get-ChildItem $env:APPDATA, $env:LOCALAPPDATA -Directory -ErrorAction SilentlyContinue | Where-Object { $_.Name -like "com.natkins.scribe*" } | ForEach-Object { $_.FullName })
    $say = { param($d) (@($d.Keys) | ForEach-Object { "$_ $($d[$_])" }) -join ", " }
    Check-All "hotkeys-left" "A copy with --hotkeys leaves no hotkey registered and no setting of the user changed" ([ordered]@{
      "the Dev hotkeys were free before it started" = @([bool](@($devFreeBefore.Values | Where-Object { -not $_ }).Count -eq 0), (& $say $devFreeBefore))
      "it held them while it ran (so it took global hotkeys)" = @([bool](@($heldWhileRunning.Values | Where-Object { -not $_ }).Count -eq 0), "at the start: $(& $say $heldWhileRunning); after the loads: $(& $say $heldAtEnd)")
      "each is free once it is gone" = @([bool](@($freeAfter.Values | Where-Object { -not $_ }).Count -eq 0), (& $say $freeAfter))
      "the production hotkeys the page names are free (the fixture loads none)" = @([bool](@($prodFree.Values | Where-Object { -not $_ }).Count -eq 0), (& $say $prodFree))
      "no sign-in entry added under HKCU Run" = @([bool]($added.Count -eq 0), "added: $(if ($added.Count) { $added -join ', ' } else { 'none' })")
      "no Scribe data folder outside the proof's own" = @([bool]($own.Count -eq 0), "found: $(if ($own.Count) { $own -join ', ' } else { 'none' })")
    }) "the proof's data folder: $work" "H"
  }

  Try-Check "M" "memory" "Memory: Home, the page open, left, the window closed" {
    Start-Shell "memory"
    $hm = Wait-Window; Start-Sleep -Seconds 3; Mouse-Away
    Request "developer on"
    [void](Wait-Until "the Developer entry" { Entry $hm "Developer" } 10)
    $m1 = Sample "window open on Home"
    Open-Page $hm "Developer"; Mouse-Away; Start-Sleep -Seconds 2
    $m2 = Sample "Developer open"
    Open-Page $hm "Home"; Mouse-Away; Start-Sleep -Seconds 3
    $m3 = Sample "after leaving Developer (Home open)"
    Click-El (Btn $hm "Close"); Start-Sleep -Seconds 5
    $m4 = Sample "window closed, 5 s after"
    foreach ($m in @($m1, $m2, $m3, $m4)) { [void]$report.memory.Add($m) }
    $open = @($m1, $m2, $m3 | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $DV_MEMORY_OPEN_MB })
    $facts = [ordered]@{}
    $facts["the window was open with the page"] = [bool]$m2.windowExists
    $facts["the window was gone after Close"] = [bool](-not $m4.windowExists)
    foreach ($m in @($m1, $m2, $m3)) { $facts["$($m.point): $($m.privateWorkingSetMb) MB, at most $DV_MEMORY_OPEN_MB"] = [bool]($null -ne $m.privateWorkingSetMb -and $m.privateWorkingSetMb -le $DV_MEMORY_OPEN_MB) }
    $facts["$($m4.point): $($m4.privateWorkingSetMb) MB, at most $DV_MEMORY_CLOSED_MB"] = [bool]($null -ne $m4.privateWorkingSetMb -and $m4.privateWorkingSetMb -le $DV_MEMORY_CLOSED_MB)
    Check-All "memory" "Memory: Home, the page open, left, the window closed" $facts ("private working set; commit: " + (($report.memory | ForEach-Object { "$($_.point) $($_.privateBytesMb) MB" }) -join ", ")) "M"
    Stop-Shell
  }
}

# ---- the look ------------------------------------------------------------------
# Today's scenes (gallery/web/developer-scenes.mjs, LOOK_SCENES) and the
# themes each is pictured in.
$DV_LOOK_SCENES = @(
  @("default", "midnight"), @("default", "daylight"),
  @("loaded", "midnight"),
  @("stable", "midnight")
)
# The boxes of the default page compared edge by edge, one table: each part
# of today's geometry (developer-scenes.mjs, `geometry`) and how many boxes
# it has. Both pages must have exactly these; a part with a count missing or
# 0 on either side fails.
$DV_BOX_TABLE = [ordered]@{ resolutionCard = 1; hotkeysCard = 1; rows = 3; values = 2; mores = 3; hint = 1; load = 1 }
$DV_BOX_COUNT = 0; foreach ($k in $DV_BOX_TABLE.Keys) { $DV_BOX_COUNT += $DV_BOX_TABLE[$k] }
# Edges compared where not all four can be (native/README.md, lesson 9):
# a size's left edge and a "More" link's left and right are where the
# words before them end, which today's hinted Segoe UI and Slint's text
# measure differently; their other edges are compared.
# Where today's hotkeys row name wraps to a second line and the kit's
# SettingRow cuts it with an ellipsis instead (Compact, 960 px; today's row
# more than 10 CSS px taller than the native one), that row and the button
# centered in it are compared on their left and right edges only: the
# wrap moves their top and bottom, not their sides.
# TODO(the kit fix for SettingRow wrap): drop this rule once the kit wraps
# a row's name; every edge is compared again by itself when the rows match.
$DV_WRAP_EDGES = { param($box, $nb, $tb) if ($script:DV_WRAP -gt 10) { @(0, 2) } else { @(0, 1, 2, 3) } }
$DV_EDGES = @{ "values 0" = @(1, 2, 3); "values 1" = @(1, 2, 3); "mores 0" = @(1, 3); "mores 1" = @(1, 3); "mores 2" = @(1, 3); "rows 2" = $DV_WRAP_EDGES; "load" = $DV_WRAP_EDGES }
$DV_EDGE_REASON = "values: left edge left out, the text's own width; mores: left and right left out, where the words before the link end (lesson 9); rows 2 and load: top and bottom left out while today's row name wraps (the kit's SettingRow cuts it)"
# Boxes the kit, not this page, puts elsewhere than today's (kit matters,
# reported, not changed in a page's pull request), each excused only while
# its measured cause holds, so any other difference still fails:
#   - the hotkeys row's More while today's row name wraps (above): the wrap
#     moves its top and bottom, the only edges a More has compared;
#   - the kit's FlowText draws a "More" link 1 CSS px below today's (its
#     words drawn as low, run 48273292190: ink rows 153..164 against
#     152..163 at 100%): a More whose top and bottom are both 0.5 to 1.5
#     CSS px below today's.
# TODO(the kit fix for More links): drop the second excuse once FlowText
# puts the link on today's line; TODO(the kit fix for SettingRow wrap):
# drop the first once the kit wraps a row's name.
$DV_EXCUSE = {
  param($box, $nb, $tb)
  if ($script:DV_WRAP -gt 10 -and $box -eq "mores 2") {
    return "today's hotkeys row name wraps to a second line ($([math]::Round($script:DV_WRAP, 2)) CSS px taller row) where the kit's SettingRow cuts it with an ellipsis, which moves this More's top and bottom: a kit matter"
  }
  if ($box -like "mores *" -and $nb -and $tb) {
    $top = $nb[1] - $tb[1]; $bottom = ($nb[1] + $nb[3]) - ($tb[1] + $tb[3])
    if ($top -ge 0.5 -and $top -le 1.5 -and $bottom -ge 0.5 -and $bottom -le 1.5) {
      return "the kit's FlowText draws the More link $([math]::Round($top, 2)) CSS px below today's, top and bottom alike: a kit matter"
    }
  }
  $null
}
# The memory ceilings, in MB of private working set, as Your data's (run
# 48217766817 measured 8.5 to 10.4 open there): the Developer page is
# smaller.
$DV_MEMORY_OPEN_MB = 16
$DV_MEMORY_CLOSED_MB = 8

function Wait-Still($h, [string]$what, [int]$seconds = 5) {
  $c = Client $h
  $until = (Get-Date).AddSeconds($seconds)
  $last = [Px]::Grab($c.x, $c.y, $c.w, $c.h)
  try {
    while ($true) {
      Start-Sleep -Milliseconds 150
      $now = [Px]::Grab($c.x, $c.y, $c.w, $c.h)
      $same = [int]([Px]::Diff($last, $now, 0, 0, $c.w, $c.h, 0).Split(",")[0]) -eq 0
      $last.Dispose(); $last = $now
      if ($same) { return $true }
      if ((Get-Date) -gt $until) { Note "$what was still changing after $seconds s"; return $false }
    }
  } finally { $last.Dispose() }
}
function Look-Scene($h, [string]$scene) {
  Request "page Home"
  Request "developer-hotkeys on"
  Request "developer-flavor $(if ($scene -eq 'stable') { 'stable' } else { 'dev' })"
  Request "page Developer"
  [void](Wait-Until "the Developer page" { Find-El $h "Window resolution" "Group" } 10)
  if ($scene -eq "loaded") {
    Request "developer-load"
    [void](Shows $h $DV_LOADED "the success line")
    foreach ($m in $DV_MORES) {
      $e = Btn $h $m
      if ($e) { $e.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
      [void](Wait-Shown $h { param($w) [bool](-not (Btn $w $m)) } "$m to open")
    }
  }
}
# `{ cards: [x, y, w, h], rows: [[...], ...] }` as `{ "cards": [...],
# "rows 0": [...] }`; nulls and the texts are left out.
function Flat-Boxes($g) {
  $into = [ordered]@{}
  if ($null -eq $g) { return $into }
  $isBox = { param($v) $v -is [array] -and $v.Count -eq 4 -and -not ($v[0] -is [array]) -and -not ($v[0] -is [string]) }
  foreach ($p in $g.PSObject.Properties) {
    $v = $p.Value
    if ($null -eq $v) { continue }
    if (& $isBox $v) { $into[$p.Name] = @($v | ForEach-Object { [double]$_ }) }
    elseif ($v -is [array]) { for ($i = 0; $i -lt $v.Count; $i++) { if ($v[$i] -and (& $isBox $v[$i])) { $into["$($p.Name) $i"] = @($v[$i] | ForEach-Object { [double]$_ }) } } }
  }
  $into
}
# How many boxes of each part of the table a side has.
function Table-Counts($flat) {
  $c = [ordered]@{}
  foreach ($k in $DV_BOX_TABLE.Keys) { $c[$k] = @($flat.Keys | Where-Object { $_ -eq $k -or $_ -like "$k *" }).Count }
  $c
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int]($fac * 100)
  $lookCheck = @("developer-look-$pct", "The Developer page beside today's, at $pct%")
  $boxesCheck = @("developer-boxes-$pct", "Every box of the page within one device pixel of today's, at $pct%")
  $tableCheck = @("developer-box-table-$pct", "Each part of the box table counted on both sides, at $pct%")
  $todayDir = Today-Pictures "developer" $pct $lookCheck @($boxesCheck, $tableCheck) -pkAllScales
  if (-not $todayDir) { return }
  $tg = Get-Content -Raw (Join-Path $todayDir "geometry.json") | ConvertFrom-Json
  Start-Shell "look" $Scale
  $h = Wait-Window; Start-Sleep -Seconds 4
  Request "size $Width $Height"
  Request "badge off"
  Request "developer on"
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
  Start-Sleep -Milliseconds 600
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $toPx = { param($b) if (-not $b) { return $null }; @([int][math]::Floor($b[0] * $fac), [int][math]::Floor($b[1] * $fac), [int][math]::Ceiling($b[2] * $fac), [int][math]::Ceiling($b[3] * $fac)) }
  $pairs = New-Object System.Collections.ArrayList
  foreach ($st in $DV_LOOK_SCENES) {
    $scene = $st[0]; $theme = $st[1]
    Request "theme $theme"
    Look-Scene $h $scene
    [void](Bring-Front $h); Mouse-Away
    $settled = Wait-Still $h "the $scene scene in $theme"
    $nb = Shot-Client $h "look-$pct\native-$scene-$theme"
    $tf = Join-Path $todayDir "$scene-$theme.png"
    $pair = [ordered]@{ scene = $scene; theme = $theme; scale = $pct; settled = $settled; native = @($nb.Width, $nb.Height) }
    $g = $tg.$scene
    if (Test-Path $tf) {
      $tb = [Drawing.Bitmap]::FromFile($tf)
      $pair.today = @($tb.Width, $tb.Height)
      $tw = $tb.Width; $th = $tb.Height
      $regions = [ordered]@{
        whole = @(0, 0, $tw, $th)
        page = @([int][math]::Round(190 * $fac), [int][math]::Round(32 * $fac), ($tw - [int][math]::Round(190 * $fac)), ($th - [int][math]::Round(32 * $fac)))
      }
      if ($g) { foreach ($k in @("resolutionCard", "hotkeysCard")) { if ($g.$k) { $regions[$k] = & $toPx $g.$k } } }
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
    $nb.Dispose()
    [void]$pairs.Add($pair)
    Log ("look $pct% $scene ${theme}: " + ($pair | ConvertTo-Json -Compress -Depth 6))
  }
  Stop-Shell
  $report.look["developer$pct"] = $pairs
  $missing = @($pairs | Where-Object { $_.missing })
  $unsettled = @($pairs | Where-Object { -not $_.settled })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  Check-All $lookCheck[0] $lookCheck[1] ([ordered]@{
    "every scene pictured on both sides ($($pairs.Count - $missing.Count) of $($DV_LOOK_SCENES.Count))" = @([bool]($missing.Count -eq 0 -and $pairs.Count -eq $DV_LOOK_SCENES.Count), "missing: $(if ($missing.Count) { ($missing | ForEach-Object { $_.missing }) -join ', ' } else { 'none' })")
    "every native picture taken once the window was still" = @([bool]($unsettled.Count -eq 0), "still changing: $(if ($unsettled.Count) { ($unsettled | ForEach-Object { "$($_.scene) $($_.theme)" }) -join ', ' } else { 'none' })")
  }) "side by side under look-$pct; the shares are report-only (Chromium's and Slint's text antialiasing differ on every glyph; the boxes check holds the layout to one device pixel), share of pixels more than 24 of 255 apart in a channel, per region: $said" "L"

  # Box by box, the default page in Midnight: the native boxes as Slint lays
  # them out in the shell's own font at this scale and size
  # (tests/developer_pictures.rs), today's from its CSS boxes.
  $ngFile = if ($NativeGeometry) { Join-Path $NativeGeometry "default-geometry-$pct.json" } else { "" }
  if (-not $ngFile -or -not (Test-Path $ngFile)) {
    Check "L" $boxesCheck[0] $boxesCheck[1] "fail" "no native boxes at $ngFile (tests/developer_pictures.rs with SCRIBE_DEVELOPER_PICTURES)"
    Check "L" $tableCheck[0] $tableCheck[1] "fail" "no native boxes at $ngFile"
    return
  }
  $n = Flat-Boxes (Get-Content -Raw $ngFile | ConvertFrom-Json)
  $t = Flat-Boxes $tg.default
  $nc = Table-Counts $n; $tc = Table-Counts $t
  $facts = [ordered]@{}
  foreach ($k in $DV_BOX_TABLE.Keys) {
    $facts["$k`: $($DV_BOX_TABLE[$k]) in the table, today's $($tc[$k]), native $($nc[$k])"] = [bool]($DV_BOX_TABLE[$k] -gt 0 -and $tc[$k] -eq $DV_BOX_TABLE[$k] -and $nc[$k] -eq $DV_BOX_TABLE[$k])
  }
  $extra = @(@($t.Keys) + @($n.Keys) | Sort-Object -Unique | Where-Object { $k2 = $_; -not (@($DV_BOX_TABLE.Keys) | Where-Object { $k2 -eq $_ -or $k2 -like "$_ *" }) })
  $facts["boxes in no part of the table: $(if ($extra.Count) { $extra -join ', ' } else { 'none' })"] = [bool]($extra.Count -eq 0)
  Check-All $tableCheck[0] $tableCheck[1] $facts "the table: $(($DV_BOX_TABLE.Keys | ForEach-Object { "$_ $($DV_BOX_TABLE[$_])" }) -join ', '); $DV_BOX_COUNT boxes" "L"
  $script:DV_WRAP = if ($t["rows 2"] -and $n["rows 2"]) { [double]$t["rows 2"][3] - [double]$n["rows 2"][3] } else { 0 }
  $result = Compare-Boxes $n $t $fac $Height $DV_EDGES $DV_EXCUSE
  $report.look["boxes$pct"] = $result
  # Every box of the table is compared or excused with its reason (listed
  # in the check's evidence).
  Box-Check $boxesCheck[0] $boxesCheck[1] $result ($DV_BOX_COUNT - @($result.excused).Count)
  Note "boxes at ${pct}%: edges left out, $DV_EDGE_REASON"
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
