; The native build's NSIS hooks (Phase 4, docs/NATIVE-PHASE4.md). The config
; the native installer is bundled with (native/installer/make-config.ps1)
; names this file; it defines the native-only steps, then includes the shared
; hooks file of the Tauri build, whose hooks call these steps at their end.
; The Tauri build never sees this file, so nothing here changes its installer.
;
; Keep this file ASCII.

; PREINSTALL, after the shared step (the old publisher's folder adopted, the
; speech engines in bin\windows stopped): the installer owns $INSTDIR\bin
; (spikes/bundle-bridge/RESULTS.md, "What this means for the real switch").
; It is emptied before this build's files are written, so only what this build
; ships is left: the update never runs the old uninstaller, and the new one
; deletes only its own files, so nothing else would ever remove a file an
; earlier build had there and this one does not ship.
; 1. Stop the app first, with the template's own check (it runs again right
;    after this hook and then finds nothing): a running app could start an
;    engine again.
; 2. Stop anything still running from under $INSTDIR\bin, by full path (the
;    shared step names three engines; this also covers the voice detector
;    and any engine a later build drops).
; 3. Empty it. Nothing the user owns lives under bin: models, settings and
;    history are in the data folders.
!macro SCRIBE_NATIVE_PREINSTALL
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "& { param([string] $$dir) $$root = [IO.Path]::GetFullPath($$dir).TrimEnd('\') + '\'; Get-CimInstance Win32_Process | Where-Object { $$_.ExecutablePath -and [IO.Path]::GetFullPath($$_.ExecutablePath).StartsWith($$root, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue } }" "$INSTDIR\bin"`
  Sleep 300
  RMDir /r "$INSTDIR\bin"
!macroend

; POSTINSTALL: the Tauri build's WebView2 data folder is left over (N8 Tray's
; D47). Tauri 2 gives WebView2 the app's local data folder,
; %LOCALAPPDATA%\<identifier>, and WebView2 keeps its data in EBWebView there.
; Only that one folder goes, only for this build's identifier (${BUNDLEID}):
; the same folder holds the app's cache and logs, which stay, and another
; flavor's (Scribe Dev's) folder is never named.
; The old app has exited (the updater plugin exits right after starting the
; setup, and the template's check stops a running copy), but its WebView2
; processes can outlive it for a moment and hold files open, so the ones
; started for this folder (their --user-data-dir names it) are stopped first;
; any other WebView2 process is left alone.
!macro SCRIBE_NATIVE_POSTINSTALL
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "& { param([string] $$dir) $$want = [IO.Path]::GetFullPath($$dir).TrimEnd('\'); Get-CimInstance Win32_Process | Where-Object { $$_.Name -eq 'msedgewebview2.exe' -and (($$_.CommandLine -replace [char]34, '') -match '--user-data-dir=(.+?)(\s--|$$)') -and [IO.Path]::GetFullPath($$Matches[1]).TrimEnd('\') -ieq $$want } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue } }" "$LOCALAPPDATA\${BUNDLEID}\EBWebView"`
  Sleep 300
  RMDir /r "$LOCALAPPDATA\${BUNDLEID}\EBWebView"
!macroend

; POSTUNINSTALL: on a real uninstall (not the uninstall step of an update),
; whatever is left under bin goes too (files of an earlier build), so the
; folder itself can go.
!macro SCRIBE_NATIVE_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    RMDir /r "$INSTDIR\bin"
    RMDir "$INSTDIR"
  ${EndIf}
!macroend

!include "${__FILEDIR__}\..\..\app\src-tauri\installer-hooks.nsh"
