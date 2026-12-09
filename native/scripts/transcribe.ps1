# The Stage 4 proofs of the native Transcribe a file page (docs/PARITY.md,
# "Transcribe a file, behavior by behavior"), on a hosted Windows runner: the
# release exe's real window on the fixture Transcribe engine
# (`--frame-proof`: no file is read, no speech engine runs, nothing is
# written and the clipboard is not touched; every command it hears is
# written to transcribe-calls.txt, with no path and no text), driven with
# real keys and mouse (SendInput) and read back through UI Automation and
# the screen.
#
#   D  every behavior of today's page: a path typed and Transcribe by mouse
#      and by Enter, the page while one runs, a transcription that goes on
#      when the page is left, Copy and Save by keyboard (a held key copies
#      once, a slow save keeps the focus), a refused save, and an engine
#      refusal read out at once (an assertive live region);
#   K  every control reached by Tab in today's order and named for a
#      screen reader;
#   M  memory: the window open on Home, the page open, a transcription
#      done, the page left, and the window closed.
#
# With -Look it draws the page in each of today's scenes (default, busy,
# done, saved, error) beside today's (-Today\transcribe, from
# native/gallery/web/frame-capture.mjs --transcribe) in Midnight and
# Daylight instead, and measures every box of each scene against today's,
# edge by edge in device pixels (the native boxes from -NativeGeometry:
# tests/transcribe_pictures.rs with SCRIBE_TRANSCRIBE_PICTURES and
# SCRIBE_TRANSCRIBE_FONT=system).
#
# For a throwaway CI runner only: it takes the keyboard, the mouse and the
# foreground. It refuses to run anywhere else.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\transcribe.ps1 `
#     -Exe native\target\release\scribe-native.exe -Out transcribe-out
#
# Writes to -Out: report.json (every check with pass, fail or not-run and its
# evidence, and the memory), pictures, accessibility trees and the shell's
# logs. Exits 1 when a check failed, unless -ReportOnly.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [string]$Out = "transcribe-out",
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
if ($env:GITHUB_ACTIONS -ne "true") { throw "transcribe.ps1 takes the keyboard, the mouse and the screen: it runs on a GitHub-hosted runner only" }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$out = (Resolve-Path $Out).Path
$work = Join-Path $env:RUNNER_TEMP ("scribe-native-transcribe-" + [guid]::NewGuid().ToString("N").Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$started = Get-Date
$WINDOW_TITLE = "Scribe Dev"
$PAGES = @("Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Your data", "Appearance", "General", "About")
$LOG_NAME = "transcribe.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
  look = [ordered]@{}
  notes = New-Object System.Collections.ArrayList
}
. (Join-Path $PSScriptRoot "proof-kit.ps1")

# The live region of an element, which the managed UI Automation client this
# kit loads predates (UIA_LiveSettingPropertyId, 30135): read through the
# COM client, at a point. Only the methods up to the ones called are laid
# out; the others are never called.
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Live {
  [StructLayout(LayoutKind.Sequential)] public struct PT { public int X, Y; }
  [ComImport, Guid("30cbe57d-d9d0-452a-ab13-7ac5ac4825ee"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  public interface IUIAutomation {
    void CompareElements(); void CompareRuntimeIds(); void GetRootElement(); void ElementFromHandle();
    [PreserveSig] int ElementFromPoint(PT pt, out IUIAutomationElement element);
  }
  [ComImport, Guid("d22108aa-8ac5-49a5-837b-37bbb3d7591e"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  public interface IUIAutomationElement {
    void SetFocus(); void GetRuntimeId(); void FindFirst(); void FindAll(); void FindFirstBuildCache(); void FindAllBuildCache(); void BuildUpdatedCache();
    [PreserveSig] int GetCurrentPropertyValue(int id, [MarshalAs(UnmanagedType.Struct)] out object value);
  }
  [ComImport, Guid("ff48dba4-60ef-4201-aa87-54103eef594e")] class CUIAutomation {}
  // The name, the live setting (0 off, 1 polite, 2 assertive) and the
  // control type id of the element at (x, y) in screen pixels.
  public static string[] At(int x, int y) {
    var uia = (IUIAutomation)new CUIAutomation();
    IUIAutomationElement e; var p = new PT(); p.X = x; p.Y = y;
    int hr = uia.ElementFromPoint(p, out e);
    if (hr != 0 || e == null) return new string[] { "", "", "", "ElementFromPoint gave 0x" + hr.ToString("x8") };
    object name, live, type;
    e.GetCurrentPropertyValue(30005, out name); e.GetCurrentPropertyValue(30135, out live); e.GetCurrentPropertyValue(30003, out type);
    return new string[] { Convert.ToString(name), Convert.ToString(live), Convert.ToString(type), "" };
  }
}
"@

# The fixture's invented file, text and time (src/pages/transcribe/fixtures.rs;
# gallery/web/transcribe-scenes.mjs gives today's page the same).
$FILE_PATH = "C:\Users\you\Videos\meeting.mp4"
$TEXT = "Thanks everyone for joining. First item: the kite festival moves to Saturday, so we need the banners printed by Thursday. Second item: Priya will bring the spare string and the repair kit. Last item: the picnic tables are booked from ten until two, and the park asks us to leave the lawn as we found it."
$DONE_TEXT = "Done in 3.2 s"
$SAVED_TEXT = "Saved to $FILE_PATH.txt"
$FFMPEG = "This file format needs ffmpeg to decode. Install ffmpeg and add it to PATH, or provide a WAV, MP3, FLAC, or OGG file."
$SAVE_REFUSED = "Could not write $FILE_PATH.txt. Access is denied. (os error 5)"
$DESCRIPTION = "Turn an audio or video file into text, on this computer. WAV, MP3, FLAC and OGG work as they are; other formats such as MP4, MKV and M4A need ffmpeg installed."
$BUSY_NOTE = "Transcribing. Large files can take a while."
$FIELD_NAME = "Audio or video file path"
$RESULT_NAME = "File transcription result"
$SAVE_NAME = "Save as .txt next to the file"
$HEARD_COPY = "copy $($TEXT.Length) characters"
$HEARD_SAVE = "save fixture path, $($TEXT.Length) characters"

# ---- the page ------------------------------------------------------------------
function Calls { $f = Join-Path $script:dataDir "transcribe-calls.txt"; if (Test-Path $f) { @(Get-Content $f) } else { @() } }
function Times([string]$call) { @(Calls | Where-Object { $_ -eq $call }).Count }
function Heard([string]$call, [int]$count = 1) {
  try { [void](Wait-Until "the Transcribe engine to hear '$call' $count times" { (Times $call) -ge $count } 10); $true } catch { $false }
}
function Btn($h, [string]$name) { Find-El $h $name "Button" }
function Click-El($e) { if (-not $e) { throw "nothing to click" }; $p = Center $e; Click-At $p[0] $p[1] }
function Has-Text($h, [string]$name) { [bool](Find-El $h $name "Text") }
function Field($h) { Find-El $h $FIELD_NAME "Edit" }
function Field-Value($h) { "$((Describe (Field $h)).value)" }
function Enabled($e) { [bool]($e -and $e.Current.IsEnabled) }
function Open-Page($h, [string]$name) {
  Click-El (Entry $h $name)
  [void](Wait-Until "the $name page" { (Page-Title $h) -eq $name } 10)
}
function Shown($h, [string]$name, [string]$type, [string]$what) {
  Wait-Shown $h { param($w) [bool](Find-El $w $name $type) } $what
}

# ---- the proofs ------------------------------------------------------------------
function Run-Proofs {
  Start-Shell "transcribe"
  $h = Wait-Window
  [void](Bring-Front $h)
  [void](Wait-Shown $h { param($w) [bool](Entry $w "Transcribe a file") } "the sidebar" 20)
  Open-Page $h "Transcribe a file"
  [void](Shown $h $FIELD_NAME "Edit" "the path field")
  Mouse-Away

  Try-Check "K" "names" "Every control and line is named for a screen reader" {
    Dump-Tree $h "default"
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check-All "names" "Every control and line is named for a screen reader" ([ordered]@{
      "the path field is an Edit named '$FIELD_NAME'" = [bool](Field $h)
      "Transcribe is a button" = [bool](Btn $h "Transcribe")
      "the sentence about formats is read out" = (Has-Text $h $DESCRIPTION)
      "no control is nameless" = @(($nameless.Count -eq 0), "$(if ($nameless.Count) { $nameless -join '; ' } else { 'none' })")
    }) "" "K"
  }

  Try-Check "D" "transcribe-mouse" "A typed path, Transcribe by mouse, the page while it runs, and the result" {
    $waits = -not (Enabled (Btn $h "Transcribe"))
    Click-El (Field $h); Type-Keys $FILE_PATH
    $typed = Wait-Shown $h { param($w) [bool]((Field-Value $w) -eq $FILE_PATH) } "the typed path"
    $ready = Enabled (Btn $h "Transcribe")
    Request "transcribe hold on"
    Click-El (Btn $h "Transcribe")
    $running = Shown $h "Transcribing..." "Button" "Transcribing..."
    Dump-Tree $h "busy"
    $buttonWaits = -not (Enabled (Btn $h "Transcribing..."))
    $fieldWaits = -not (Enabled (Field $h))
    $note = Has-Text $h $BUSY_NOTE
    $asked = Heard "transcribe fixture path"
    Request "transcribe hold off"
    $done = Shown $h $DONE_TEXT "Text" "'$DONE_TEXT'"
    $result = "$((Describe (Find-El $h $RESULT_NAME "Edit")).value)"
    $noteGone = -not (Has-Text $h $BUSY_NOTE)
    Check-All "transcribe-mouse" "A typed path, Transcribe by mouse, the page while it runs, and the result" ([ordered]@{
      "Transcribe waited with no path" = $waits
      "the path typed by keys is the field's value" = $typed
      "Transcribe could be pressed then" = $ready
      "a click showed 'Transcribing...'" = $running
      "the button waits while it runs" = $buttonWaits
      "the field waits while it runs" = $fieldWaits
      "'$BUSY_NOTE' is read out" = $note
      "the engine heard 'transcribe fixture path'" = $asked
      "'$DONE_TEXT' is read out after" = $done
      "the result box holds the transcript" = @(($result -eq $TEXT), "$($result.Length) characters")
      "the busy note went" = $noteGone
    }) "" "D"
  }

  Try-Check "K" "result-names" "The result, Copy and Save are named for a screen reader" {
    Dump-Tree $h "done"
    $box = Find-El $h $RESULT_NAME "Edit"
    Check-All "result-names" "The result, Copy and Save are named for a screen reader" ([ordered]@{
      "the result is an Edit named '$RESULT_NAME'" = [bool]$box
      "Copy is a button" = [bool](Btn $h "Copy")
      "Save is a button named '$SAVE_NAME'" = [bool](Btn $h $SAVE_NAME)
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in today's order, Shift+Tab goes back" {
    Click-El (Field $h)
    $start = Short (Focused)
    $stops = Tab-Path $h 4
    Press "Tab" @("Shift")
    $back = Focused
    $want = @("Button 'Transcribe'", "Edit '$RESULT_NAME'", "Button 'Copy'", "Button '$SAVE_NAME'")
    Set-Content (Join-Path $out "tab-stops.txt") (@($start) + $stops) -Encoding utf8
    Check-All "tab-order" "Tab reaches every control in today's order, Shift+Tab goes back" ([ordered]@{
      "a click put the focus in the field" = @(($start -eq "Edit '$FIELD_NAME'"), $start)
      "Tab went Transcribe, the result, Copy, Save" = @((($stops -join " > ") -eq ($want -join " > ")), ($stops -join " > "))
      "Shift+Tab went back to Copy" = @(($back.name -eq "Copy"), (Short $back))
    }) "" "K"
  }

  Try-Check "D" "copy-save-keys" "Copy by Space, a held Space or Enter copies once, Save by Enter" {
    Click-El (Field $h)
    $path = Tab-To $h "Copy" 6
    $atCopy = Focused
    $wantPath = "Button 'Transcribe' > Edit '$RESULT_NAME' > Button 'Copy'"
    Press "Space"
    $copied = Shown $h "Copied" "Button" "'Copied'"
    $once = Heard $HEARD_COPY 1
    # A held key: the key down again and again before it comes up, as a key
    # held past the repeat delay sends it (repeats a first press opened).
    foreach ($key in @("Space", "Enter")) {
      Key-Down $KEYS[$key]; Key-Down $KEYS[$key]; Key-Down $KEYS[$key]; Key-Down $KEYS[$key]; Key-Up $KEYS[$key]
    }
    $held = Heard $HEARD_COPY 3
    $notMore = -not (Heard $HEARD_COPY 4)
    Press "Tab"
    $onSave = Focused
    Press "Enter"
    $saved = Shown $h $SAVED_TEXT "Text" "'$SAVED_TEXT'"
    $heardSave = Heard $HEARD_SAVE 1
    Check-All "copy-save-keys" "Copy by Space, a held Space or Enter copies once, Save by Enter" ([ordered]@{
      "Tab went from the field to Transcribe, the result, then Copy, which has the focus" = @(((($path -join " > ") -eq $wantPath) -and (Short $atCopy) -eq "Button 'Copy'"), "$($path -join ' > '); focused: $(Short $atCopy)")
      "Space copied" = $once
      "the button says 'Copied'" = $copied
      "a held Space and a held Enter copied once each" = @(($held -and $notMore), "$(Times $HEARD_COPY) copies heard")
      "Tab went on to Save" = @(($onSave.name -eq $SAVE_NAME), (Short $onSave))
      "Enter saved" = $heardSave
      "'$SAVED_TEXT' is read out" = $saved
    }) "" "D"
  }

  Try-Check "D" "slow-save" "A slow save: 'Saving...' waits, and the focus stays on Save" {
    $before = Times $HEARD_SAVE
    $on = Focused
    Request "transcribe hold on"
    Press "Enter"
    $saving = Shown $h "Saving..." "Button" "'Saving...'"
    $waits = -not (Enabled (Btn $h "Saving..."))
    Request "transcribe hold off"
    $back = Shown $h $SAVE_NAME "Button" "Save again"
    $focus = Focused
    Press "Enter"
    $again = Heard $HEARD_SAVE ($before + 2)
    Check-All "slow-save" "A slow save: 'Saving...' waits, and the focus stays on Save" ([ordered]@{
      "the focus was on Save" = @(($on.name -eq $SAVE_NAME), (Short $on))
      "Enter showed 'Saving...'" = $saving
      "it waits while it writes" = $waits
      "Save came back" = $back
      "the focus is still on Save" = @(($focus.name -eq $SAVE_NAME), (Short $focus))
      "Enter there saved again" = @($again, "$(Times $HEARD_SAVE) saves heard")
    }) "" "D"
  }

  Try-Check "D" "refused-save" "A refused save shows the error line and keeps the result" {
    Request "transcribe fail save_text_failed $SAVE_REFUSED"
    Click-El (Btn $h $SAVE_NAME)
    $said = Shown $h $SAVE_REFUSED "Text" "the refused save's line"
    $kept = [bool](Find-El $h $RESULT_NAME "Edit")
    Check-All "refused-save" "A refused save shows the error line and keeps the result" ([ordered]@{
      "the line says '$SAVE_REFUSED'" = $said
      "the result stays" = $kept
    }) "" "D"
  }

  Try-Check "D" "enter-focus" "Enter in the field transcribes, and the field keeps the focus" {
    $before = Times "transcribe fixture path"
    Click-El (Field $h); Press "End"
    Request "transcribe hold on"
    Press "Enter"
    $running = Shown $h "Transcribing..." "Button" "Transcribing..."
    $asked = Heard "transcribe fixture path" ($before + 1)
    $errorGone = -not (Has-Text $h $SAVE_REFUSED)
    $focus = Focused
    Type-Keys "x"
    $waited = (Field-Value $h) -eq $FILE_PATH
    Request "transcribe hold off"
    $done = Shown $h $DONE_TEXT "Text" "'$DONE_TEXT'"
    Type-Keys "x"
    $took = Wait-Shown $h { param($w) [bool]((Field-Value $w) -eq ($FILE_PATH + "x")) } "the field to take keys again"
    $value = Field-Value $h
    Press "Back"
    $restored = Wait-Shown $h { param($w) [bool]((Field-Value $w) -eq $FILE_PATH) } "the x gone"
    Check-All "enter-focus" "Enter in the field transcribes, and the field keeps the focus" ([ordered]@{
      "Enter showed 'Transcribing...'" = $running
      "the engine heard it" = $asked
      "the last error line went" = $errorGone
      "the focus stayed in the field" = @(($focus.name -eq $FIELD_NAME), (Short $focus))
      "a key while it ran typed nothing" = $waited
      "'$DONE_TEXT' after" = $done
      "a key after it typed" = @($took, "the field: '$value'")
      "Backspace took it off again" = $restored
    }) "" "D"
  }

  Try-Check "D" "leave-return" "A transcription goes on when the page is left, and the page comes back on it" {
    Request "transcribe hold on"
    Click-El (Btn $h "Transcribe")
    $running = Shown $h "Transcribing..." "Button" "Transcribing..."
    Open-Page $h "Home"
    $gone = -not (Btn $h "Transcribing...")
    Open-Page $h "Transcribe a file"
    $still = Shown $h "Transcribing..." "Button" "Transcribing... after coming back"
    $path = Field-Value $h
    Request "transcribe hold off"
    $done = Shown $h $DONE_TEXT "Text" "'$DONE_TEXT'"
    Check-All "leave-return" "A transcription goes on when the page is left, and the page comes back on it" ([ordered]@{
      "Transcribe showed 'Transcribing...'" = $running
      "Home showed no page of it" = $gone
      "back on the page it still runs" = $still
      "the path is still typed" = @(($path -eq $FILE_PATH), $path)
      "it finished there" = $done
    }) "" "D"
  }

  Try-Check "D" "error-announced" "An engine refusal: the error line in its words, read out at once" {
    Request "transcribe fail ffmpeg_required $FFMPEG"
    Click-El (Field $h); Press "Enter"
    $said = Shown $h $FFMPEG "Text" "the refusal's line"
    Dump-Tree $h "error"
    $resultGone = -not (Find-El $h $RESULT_NAME "Edit")
    $doneGone = -not (Has-Text $h $DONE_TEXT)
    # The notice is the widest element that says it (a text inside it may
    # say it too); asked at a point inside its left padding.
    $lines = @(Find-All $h "Text" | Where-Object { $_.Current.Name -eq $FFMPEG } | Sort-Object { -(Rect-Of $_).w })
    $live = @("", "", "", "no element says it")
    if ($lines.Count) {
      $r = Rect-Of $lines[0]
      $live = [Live]::At(($r.x + 3), ($r.y + [int]($r.h / 2)))
    }
    Check-All "error-announced" "An engine refusal: the error line in its words, read out at once" ([ordered]@{
      "the line says the engine's words" = $said
      "the last result went" = $resultGone
      "'$DONE_TEXT' went" = $doneGone
      "the element at the line is it" = @(($live[0] -eq $FFMPEG), "'$($live[0])' (control type $($live[2]))$(if ($live[3]) { ', ' + $live[3] })")
      "it is an assertive live region" = @(($live[1] -eq "2"), "live setting '$($live[1])'")
    }) "$($lines.Count) elements say it" "D"
  }

  Try-Check "D" "journal" "The engine heard the page's commands and nothing of the path or the text" {
    $calls = @(Calls)
    $leaks = @($calls | Where-Object { $_ -like "*\*" -or $_ -like "*kite*" -or $_ -like "*Users*" })
    $kinds = @($calls | Where-Object { $_ -notmatch '^(transcribe (fixture|other) path|copy \d+ characters|save (fixture|other) path, \d+ characters)$' })
    Set-Content (Join-Path $out "transcribe-calls.txt") $calls -Encoding utf8
    Check-All "journal" "The engine heard the page's commands and nothing of the path or the text" ([ordered]@{
      "it heard commands" = @(($calls.Count -gt 0), "$($calls.Count) lines")
      "no line holds a path or the text" = @(($leaks.Count -eq 0), "$(if ($leaks.Count) { $leaks -join ' | ' } else { 'none' })")
      "every line is a page command" = @(($kinds.Count -eq 0), "$(if ($kinds.Count) { $kinds -join ' | ' } else { 'all' })")
    }) "" "D"
  }
  Stop-Shell

  Try-Check "M" "memory" "Memory: Home, the page open, a transcription done, the page left, the window closed" {
    Start-Shell "memory"
    $hm = Wait-Window
    [void](Wait-Shown $hm { param($w) [bool](Entry $w "Transcribe a file") } "the sidebar" 20)
    Mouse-Away
    $m1 = Sample "window open on Home"
    Open-Page $hm "Transcribe a file"; Mouse-Away
    $m2 = Sample "Transcribe a file open"
    Click-El (Field $hm); Type-Keys $FILE_PATH; Press "Enter"
    [void](Shown $hm $DONE_TEXT "Text" "'$DONE_TEXT'"); Mouse-Away
    $m3 = Sample "a transcription done"
    Open-Page $hm "Home"; Mouse-Away
    $m4 = Sample "after leaving the page (Home open)"
    Click-El (Btn $hm "Close")
    [void](Wait-Until "the window to close" { -not (Window-Shown) } 10)
    $m5 = Sample "window closed"
    foreach ($m in @($m1, $m2, $m3, $m4, $m5)) { [void]$report.memory.Add($m) }
    $said = ($report.memory | ForEach-Object { "$($_.point): $($_.privateWorkingSetMb) MB (commit $($_.privateBytesMb) MB)" }) -join "; "
    $over = @($m1, $m2, $m3, $m4 | Where-Object { $null -eq $_.privateWorkingSetMb -or $_.privateWorkingSetMb -gt $TR_MEMORY_OPEN_MB })
    Check-All "memory" "Memory: Home, the page open, a transcription done, the page left, the window closed" ([ordered]@{
      "the window was open with the page" = $m2.windowExists
      "the window is gone when closed" = (-not $m5.windowExists)
      "open, at most $TR_MEMORY_OPEN_MB MB private working set" = @(($over.Count -eq 0), "$($over.Count) samples over")
      "closed, at most $TR_MEMORY_CLOSED_MB MB" = (($null -ne $m5.privateWorkingSetMb) -and $m5.privateWorkingSetMb -le $TR_MEMORY_CLOSED_MB)
    }) $said "M"
    Stop-Shell
  }
}

# ---- the look ------------------------------------------------------------------
# Today's scenes (gallery/web/transcribe-scenes.mjs) and the boxes each one
# has, by the names both sides give them (today's `geometry` there, the
# native `write_geometry` in tests/transcribe_pictures.rs). This table is
# the one source of the count each scene's box check expects; a box either
# side has beyond it is unmeasured or over the count, so the check fails.
$TR_SCENE_BOXES = [ordered]@{
  default = @("card", "heading", "description", "field", "transcribe")
  busy = @("card", "heading", "description", "field", "transcribe", "busy")
  done = @("card", "heading", "done", "description", "field", "transcribe", "result", "copy", "save")
  saved = @("card", "heading", "done", "description", "field", "transcribe", "result", "copy", "save", "saved")
  error = @("card", "heading", "description", "field", "transcribe", "error")
}
# Box edges held to a limit of their own instead of the 1.05 device px
# every other edge is held to (native/README.md, lesson 9): the box's name
# to the edge (0 left, 1 top, 2 right, 3 bottom), its limit and why. The
# box's other edges stay at 1.05. The "Done in" pill is `inline-flex` at
# the heading's right, so its left edge is where its text begins: today's
# hinted Segoe UI draws "Done in 3.2 s" narrower as the scale grows, and
# the kit's Badge still draws its 1 px border in whole logical pixels (1.5
# device px each side at 150%, where WebView2 draws one). Run 48253986683
# measured it 1.16 device px off at 125% and 1.14 at 150%. docs/PARITY.md
# has the row.
# TODO(#233): narrow to the normal limit when #233's Badge hairline is on
# main (then only the text's width is left, about 0.14 px at 150%).
$TR_EDGE_LIMITS = @{
  done = @{ edge = 0; limit = 1.5; why = "the 'Done in' pill's left edge is its text's width (hinted Segoe UI narrows as the scale grows) plus the kit Badge's whole-pixel border (#233 fixes it), so it is held to 1.5 device px; its other edges to 1.05" }
}
$TR_EDGE_NAMES = @("left", "top", "right", "bottom")
# The edges each such box compares at the common limit (all but its own).
$TR_EDGES = @{}
foreach ($trOwnBox in @($TR_EDGE_LIMITS.Keys)) { $TR_EDGES[$trOwnBox] = @(@(0, 1, 2, 3) | Where-Object { $_ -ne $TR_EDGE_LIMITS[$trOwnBox].edge }) }
# The memory ceilings, in MB of private working set, taken from the Your
# data page's run 48217766817 (8.53 on Home, 10.37 with its page open, 5.43
# with the window closed) with about half as much again as headroom; this
# page holds one transcript at most.
$TR_MEMORY_OPEN_MB = 16
$TR_MEMORY_CLOSED_MB = 8

# The boxes of a geometry object (`{ card: [x, y, w, h], busy: null, ... }`)
# that are there, as a dictionary.
function Boxes-Of($g) {
  $d = [ordered]@{}
  if ($null -eq $g) { return $d }
  foreach ($p in $g.PSObject.Properties) { if ($null -ne $p.Value) { $d[$p.Name] = @($p.Value | ForEach-Object { [double]$_ }) } }
  $d
}
# The window's client area once two looks 250 ms apart are the same (a
# hover or a theme's change has finished), saved as <name>.png.
function Steady-Shot($h, [string]$name) {
  $still = Wait-Shown $h {
    param($w)
    $c = Client $w
    $one = [Px]::Grab($c.x, $c.y, $c.w, $c.h); Start-Sleep -Milliseconds 250; $two = [Px]::Grab($c.x, $c.y, $c.w, $c.h)
    $d = [Px]::Diff($one, $two, 0, 0, $c.w, $c.h, 0).Split(",")
    $one.Dispose(); $two.Dispose()
    [bool]([int]$d[0] -eq 0)
  } "the window to stop changing before $name"
  if (-not $still) { Note "$name was taken while the window still changed" }
  Shot-Client $h $name
}
# The native page brought to a scene, from the one before it in
# $TR_SCENE_BOXES' order (default, busy, done, saved, error), and what the
# scene shows waited for.
function Look-Scene($h, [string]$scene) {
  switch ($scene) {
    "default" { [void](Shown $h $FIELD_NAME "Edit" "the path field") }
    "busy" {
      Request "transcribe hold on"; Request "transcribe path $FILE_PATH"; Request "transcribe start"
      [void](Shown $h "Transcribing..." "Button" "Transcribing...")
    }
    "done" { Request "transcribe hold off"; [void](Shown $h $DONE_TEXT "Text" "'$DONE_TEXT'") }
    "saved" {
      Request "transcribe copy"; [void](Shown $h "Copied" "Button" "'Copied'")
      Request "transcribe save"; [void](Shown $h $SAVED_TEXT "Text" "'$SAVED_TEXT'")
    }
    "error" { Request "transcribe fail ffmpeg_required $FFMPEG"; Request "transcribe start"; [void](Shown $h $FFMPEG "Text" "the refusal's line") }
  }
}
function Run-Look {
  $fac = [double]$Scale
  $pct = [int][math]::Round($fac * 100)
  $sceneNames = @($TR_SCENE_BOXES.Keys)
  # A scene with an edge held to its own limit says so in its check's
  # title, with the limit and the reason.
  $boxChecks = @(foreach ($scene in $sceneNames) {
      $ownLimits = @($TR_SCENE_BOXES[$scene] | Where-Object { $TR_EDGE_LIMITS.ContainsKey($_) } | ForEach-Object { "$_ $($TR_EDGE_NAMES[$TR_EDGE_LIMITS[$_].edge]) edge within $($TR_EDGE_LIMITS[$_].limit) device px: $($TR_EDGE_LIMITS[$_].why)" })
      $boxTitle = "Every box of the $scene scene within one device pixel of today's, at $pct%"
      if ($ownLimits.Count) { $boxTitle += "; except $($ownLimits -join '; ')" }
      , @("transcribe-boxes-$scene-$pct", $boxTitle)
    })
  $todayDir = Today-Pictures "transcribe" $pct @("transcribe-look-$pct", "The Transcribe a file page beside today's, at $pct%") $boxChecks -pkAllScales
  if (-not $todayDir) { return }
  $tg = Get-Content -Raw (Join-Path $todayDir "geometry.json") | ConvertFrom-Json
  $dir = Join-Path $out "look-$pct"; New-Item -ItemType Directory -Force $dir | Out-Null
  $toPx = { param($b) if (-not $b) { return $null }; @([int][math]::Floor($b[0] * $fac), [int][math]::Floor($b[1] * $fac), [int][math]::Ceiling($b[2] * $fac), [int][math]::Ceiling($b[3] * $fac)) }
  $pairs = New-Object System.Collections.ArrayList
  foreach ($theme in @("midnight", "daylight")) {
    # A fresh shell per theme: the scenes follow one another on one page.
    Start-Shell "look-$theme" $Scale
    $h = Wait-Window
    $script:logicalW = $Width
    Request "size $Width $Height"
    Request "badge off"
    Request "theme $theme"
    [void][W]::SetWindowPos($h, [IntPtr]::Zero, 8, 8, 0, 0, 0x0001 -bor 0x0004)
    [void](Bring-Front $h)
    [void](Wait-Shown $h { param($w) [bool](Entry $w "Transcribe a file") } "the sidebar" 20)
    Open-Page $h "Transcribe a file"
    foreach ($scene in $sceneNames) {
      Look-Scene $h $scene
      Mouse-Away
      $nb = Steady-Shot $h "look-$pct\native-$scene-$theme"
      $tf = Join-Path $todayDir "$scene-$theme.png"
      $pair = [ordered]@{ scene = $scene; theme = $theme; scale = $pct; native = @($nb.Width, $nb.Height) }
      if (Test-Path $tf) {
        $tb = [Drawing.Bitmap]::FromFile($tf)
        $pair.today = @($tb.Width, $tb.Height)
        $regions = [ordered]@{
          whole = @(0, 0, $tb.Width, $tb.Height)
          page = @([int][math]::Round(190 * $fac), [int][math]::Round(32 * $fac), ($tb.Width - [int][math]::Round(190 * $fac)), ($tb.Height - [int][math]::Round(32 * $fac)))
        }
        $g = $tg.$scene
        if ($g -and $g.card) { $regions.card = & $toPx $g.card }
        $pair.differing = [ordered]@{}
        foreach ($k in $regions.Keys) {
          $r = $regions[$k]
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
  }
  $report.look["transcribe$pct"] = $pairs
  $missing = @($pairs | Where-Object { $_.missing })
  $said = ($pairs | ForEach-Object { $p = $_; if ($p.missing) { "$($p.scene) $($p.theme): $($p.missing)" } else { "$($p.scene) $($p.theme): " + ((@($p.differing.Keys) | ForEach-Object { "$_ $($p.differing[$_].percent)%" }) -join ", ") } }) -join "; "
  Check-All "transcribe-look-$pct" "The Transcribe a file page beside today's, at $pct%" ([ordered]@{
    "every scene pictured on both sides" = @(($missing.Count -eq 0 -and $pairs.Count -eq 2 * $sceneNames.Count), "$($pairs.Count) of $(2 * $sceneNames.Count) pairs, side by side under look-$pct")
  }) "the shares are report-only (Chromium's and Slint's text antialiasing differ on every glyph; the boxes checks hold the layout to one device pixel); share of pixels more than 24 of 255 apart in a channel, per region: $said" "L"

  # Box by box, each scene in Midnight: the native boxes as Slint lays them
  # out in the shell's own font at this scale and size
  # (tests/transcribe_pictures.rs, SCRIBE_TRANSCRIBE_FONT=system), today's
  # from its CSS boxes, both in device pixels.
  for ($i = 0; $i -lt $sceneNames.Count; $i++) {
    $scene = $sceneNames[$i]; $boxCheck = $boxChecks[$i]
    $ngFile = Join-Path $NativeGeometry "$scene-geometry-$pct.json"
    $result = $null
    if ($NativeGeometry -and (Test-Path $ngFile) -and $tg.$scene) {
      $result = Compare-Boxes (Boxes-Of (Get-Content -Raw $ngFile | ConvertFrom-Json)) (Boxes-Of $tg.$scene) $fac $Height $TR_EDGES
      $report.look["boxes-$scene-$pct"] = $result
    } else { Note "no boxes for $scene at ${pct}%: native $ngFile there: $(Test-Path $ngFile); today's scene there: $([bool]$tg.$scene)" }
    Tr-Box-Check $boxCheck[0] $boxCheck[1] $result @($TR_SCENE_BOXES[$scene])
  }
}

# The kit's Box-Check (proof-kit.ps1) with the same facts, plus one fact
# per edge of $TR_EDGE_LIMITS in the scene: that box measured, and its edge
# within its own limit. Arguments: id, title, the Compare-Boxes result (or
# $null when no boxes were read), the scene's box names.
function Tr-Box-Check($trId, $trTitle, $trResult, [string[]]$trNames) {
  if (-not $trResult) {
    Check-All $trId $trTitle ([ordered]@{ "boxes were read" = $false }) "" "L"
    return
  }
  $trParts = foreach ($trKey in @($trResult.parts.Keys)) {
    $trPart = $trResult.parts[$trKey]
    if ($trPart.Contains("apart")) {
      $trOnly = if (@($trPart.compared).Count -lt 4) { " (edges " + (@($trPart.compared) -join ",") + " at 1.05)" } else { "" }
      "$trKey $($trPart.apart -join '/')$trOnly"
    }
  }
  $trUnmeasured = @($trResult.unmeasured | ForEach-Object { "$_ ($($trResult.parts[$_].unmeasured))" })
  $trExcused = @($trResult.excused | ForEach-Object { "$($_.box) ($($_.reason))" })
  $trFacts = [ordered]@{}
  $trFacts["compared $($trResult.compared) boxes of the $($trNames.Count) expected"] = ($trResult.compared -eq $trNames.Count)
  $trFacts["unmeasured: $(if ($trUnmeasured.Count) { $trUnmeasured -join ', ' } else { 'none' })"] = ($trUnmeasured.Count -eq 0)
  $trFacts["worst edge $($trResult.worstDevicePx) device px$(if ($trResult.worstBox) { ' (' + $trResult.worstBox + ')' }), at most 1.05"] = ([double]$trResult.worstDevicePx -le 1.05)
  foreach ($trBox in @($trNames | Where-Object { $TR_EDGE_LIMITS.ContainsKey($_) })) {
    $trRule = $TR_EDGE_LIMITS[$trBox]
    $trPart = $trResult.parts[$trBox]
    if ($trPart -and $trPart.Contains("apart")) {
      $trApart = [math]::Abs([double]$trPart.apart[$trRule.edge])
      $trFacts["$trBox $($TR_EDGE_NAMES[$trRule.edge]) edge $trApart device px, at most $($trRule.limit)"] = ($trApart -le $trRule.limit)
    } else {
      $trFacts["$trBox $($TR_EDGE_NAMES[$trRule.edge]) edge measured"] = $false
    }
  }
  $trContext = "per box, left/top/right/bottom apart in device px: $(@($trParts) -join '; ')$(if ($trExcused.Count) { '; excused: ' + ($trExcused -join ', ') })"
  Check-All $trId $trTitle $trFacts $trContext "L"
}

# ---- the run ---------------------------------------------------------------------
try {
  $os = Get-CimInstance Win32_OperatingSystem
  $report.machine.os = "$($os.Caption) $($os.Version)"
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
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
