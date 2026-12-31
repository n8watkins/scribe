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
#      refusal read out at once (an assertive live region); and Browse (the
#      fixture answers, no dialog opens) and the sign a dragged file brings
#      (tests/transcribe_drop.rs drops files the way Windows does);
#   K  every control reached by Tab in order and named for a
#      screen reader;
#   M  memory: the window open on Home, the page open, a transcription
#      done, the page left, and the window closed.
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
$PAGES = @("Home", "History", "Timeline", "Stats", "Transcribe a file", "Dictation", "Words", "Microphone", "Listening", "Models & language", "Hotkeys",
  "Local AI", "GitHub backup", "Assistants", "Your data", "Appearance", "General", "About")
$LOG_NAME = "transcribe.log"
$report = [ordered]@{
  machine = [ordered]@{}
  checks = New-Object System.Collections.ArrayList
  memory = New-Object System.Collections.ArrayList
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

# The fixture's invented file, text and time (src/pages/transcribe/fixtures.rs).
$FILE_PATH = "C:\Users\you\Videos\meeting.mp4"
$TEXT = "Thanks everyone for joining. First item: the kite festival moves to Saturday, so we need the banners printed by Thursday. Second item: Priya will bring the spare string and the repair kit. Last item: the picnic tables are booked from ten until two, and the park asks us to leave the lawn as we found it."
$DONE_TEXT = "Done in 3.2 s"
$SAVED_TEXT = "Saved to $FILE_PATH.txt"
$FFMPEG = "This file format needs ffmpeg to decode. Install ffmpeg and add it to PATH, or provide a WAV, MP3, FLAC, or OGG file."
$SAVE_REFUSED = "Could not write $FILE_PATH.txt. Access is denied. (os error 5)"
$DESCRIPTION = "Turn an audio or video file into text, on this computer. WAV, MP3, FLAC and OGG work as they are; other formats such as MP4, MKV and M4A need ffmpeg installed."
$BUSY_NOTE = "Transcribing. Large files can take a while."
$DROP_NOTE = "You can also drop a file anywhere on this page."
$DROP_SIGN = "Drop the file here. Then press Transcribe to turn it into text."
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
    Shot-Client $h "transcribe-default" | ForEach-Object { $_.Dispose() }
    $nameless = @(foreach ($e in (All-Els $h)) { try { $t = Type-Name $e; if ($t -in @("Button", "Edit", "CheckBox", "ComboBox") -and -not $e.Current.Name) { "$t at $((Rect-Of $e) | ConvertTo-Json -Compress)" } } catch {} })
    Check-All "names" "Every control and line is named for a screen reader" ([ordered]@{
      "the path field is an Edit named '$FIELD_NAME'" = [bool](Field $h)
      "Browse is a button" = [bool](Btn $h "Browse")
      "Transcribe is a button" = [bool](Btn $h "Transcribe")
      "the sentence about formats is read out" = (Has-Text $h $DESCRIPTION)
      "the line about dropping a file is read out" = (Has-Text $h $DROP_NOTE)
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
    Shot-Client $h "transcribe-done" | ForEach-Object { $_.Dispose() }
    $box = Find-El $h $RESULT_NAME "Edit"
    Check-All "result-names" "The result, Copy and Save are named for a screen reader" ([ordered]@{
      "the result is an Edit named '$RESULT_NAME'" = [bool]$box
      "Copy is a button" = [bool](Btn $h "Copy")
      "Save is a button named '$SAVE_NAME'" = [bool](Btn $h $SAVE_NAME)
    }) "" "K"
  }

  Try-Check "K" "tab-order" "Tab reaches every control in order, Shift+Tab goes back" {
    Click-El (Field $h)
    $start = Short (Focused)
    $stops = Tab-Path $h 5
    Press "Tab" @("Shift")
    $back = Focused
    $want = @("Button 'Browse'", "Button 'Transcribe'", "Edit '$RESULT_NAME'", "Button 'Copy'", "Button '$SAVE_NAME'")
    Set-Content (Join-Path $out "tab-stops.txt") (@($start) + $stops) -Encoding utf8
    Check-All "tab-order" "Tab reaches every control in order, Shift+Tab goes back" ([ordered]@{
      "a click put the focus in the field" = @(($start -eq "Edit '$FIELD_NAME'"), $start)
      "Tab went Browse, Transcribe, the result, Copy, Save" = @((($stops -join " > ") -eq ($want -join " > ")), ($stops -join " > "))
      "Shift+Tab went back to Copy" = @(($back.name -eq "Copy"), (Short $back))
    }) "" "K"
  }

  Try-Check "D" "copy-save-keys" "Copy by Space, a held Space or Enter copies once, Save by Enter" {
    Click-El (Field $h)
    $path = Tab-To $h "Copy" 6
    $atCopy = Focused
    $wantPath = "Button 'Browse' > Button 'Transcribe' > Edit '$RESULT_NAME' > Button 'Copy'"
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
      "Tab went from the field to Browse, Transcribe, the result, then Copy, which has the focus" = @(((($path -join " > ") -eq $wantPath) -and (Short $atCopy) -eq "Button 'Copy'"), "$($path -join ' > '); focused: $(Short $atCopy)")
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

  Try-Check "D" "browse-and-drag" "Browse fills the field and starts nothing; a dragged file brings the sign, which goes when it leaves" {
    $asked = @(Calls | Where-Object { $_ -like "transcribe *" }).Count
    Click-El (Field $h); Press "End"; Type-Keys "x"
    [void](Wait-Shown $h { param($w) [bool]((Field-Value $w) -eq ($FILE_PATH + "x")) } "the changed path")
    Click-El (Btn $h "Browse")
    $filled = Wait-Shown $h { param($w) [bool]((Field-Value $w) -eq $FILE_PATH) } "the browsed path"
    $errorGone = -not (Has-Text $h $FFMPEG)
    Request "transcribe drag $FILE_PATH"
    $sign = Shown $h $DROP_SIGN "Text" "the drop sign"
    Dump-Tree $h "drag"
    Shot-Client $h "transcribe-drag" | ForEach-Object { $_.Dispose() }
    Request "transcribe drag-left"
    $gone = Wait-Shown $h { param($w) [bool](-not (Find-El $w $DROP_SIGN "Text")) } "the sign gone"
    Check-All "browse-and-drag" "Browse fills the field and starts nothing; a dragged file brings the sign, which goes when it leaves" ([ordered]@{
      "Browse put its file in the field" = $filled
      "the last error line went" = $errorGone
      "a dragged file's sign is read out" = $sign
      "it went when the file left" = $gone
      "no transcription started" = (@(Calls | Where-Object { $_ -like "transcribe *" }).Count -eq $asked)
    }) "" "D"
  }

  Try-Check "D" "journal" "The engine heard the page's commands and nothing of the path or the text" {
    $calls = @(Calls)
    $leaks = @($calls | Where-Object { $_ -like "*\*" -or $_ -like "*kite*" -or $_ -like "*Users*" })
    $kinds = @($calls | Where-Object { $_ -notmatch '^(transcribe (fixture|other) path|copy \d+ characters|save (fixture|other) path, \d+ characters|browse from (no folder|the last folder))$' })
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

# The memory ceilings, in MB of private working set, taken from the Your
# data page's run 48217766817 (8.53 on Home, 10.37 with its page open, 5.43
# with the window closed) with about half as much again as headroom; this
# page holds one transcript at most.
$TR_MEMORY_OPEN_MB = 16
$TR_MEMORY_CLOSED_MB = 8

# ---- the run ---------------------------------------------------------------------
try {
  $os = Get-CimInstance Win32_OperatingSystem
  $report.machine.os = "$($os.Caption) $($os.Version)"
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null } catch { Note "the display resolution could not be set: $($_.Exception.Message)" }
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
