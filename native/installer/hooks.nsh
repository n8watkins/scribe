; The native build's NSIS hooks (Phase 4, docs/NATIVE-PHASE4.md). The config
; the native installer is bundled with (native/installer/stage.ps1) names this
; file; it defines the native-only steps, then includes the shared hooks file
; of the Tauri build, whose hooks call these steps at their end. The Tauri
; build never sees this file, so nothing here changes its installer.
;
; The install folder is not Scribe's own: the folder page and /D= take any
; folder (typing one does not add \Scribe), and SCRIBE_ADOPT_OLD_INSTALL_DIR
; can bring such a folder back. Scribe can live in D:\Apps beside other tools
; that keep D:\Apps\bin. So nothing here deletes or stops anything by folder:
; only the files any Scribe build has shipped under bin\windows, by name, and
; a folder only when it is empty (RMDir without /r). Nothing at all runs when
; $INSTDIR is empty or a drive root.
;
; Keep this file ASCII.

; Every file a Scribe build has shipped under bin\windows. The engine files
; are release.yml's list (its "Build reviewed whisper.cpp source with Vulkan"
; step), which native/installer/stage.ps1 copies; native/installer/
; check-engine-lists.ps1 fails when the three differ. A name a later build
; drops moves to SCRIBE_NATIVE_DELETE_RETIRED, never out of this file.
!define SCRIBE_NATIVE_ENGINE_EXES "'whisper-cli.exe', 'whisper-server.exe', 'scribe-parakeet.exe', 'whisper-vad-speech-segments.exe'"

!macro SCRIBE_NATIVE_DELETE_ENGINE_FILES
  Delete "$INSTDIR\bin\windows\whisper-cli.exe"
  Delete "$INSTDIR\bin\windows\whisper-server.exe"
  Delete "$INSTDIR\bin\windows\scribe-parakeet.exe"
  Delete "$INSTDIR\bin\windows\whisper-vad-speech-segments.exe"
  Delete "$INSTDIR\bin\windows\whisper.dll"
  Delete "$INSTDIR\bin\windows\parakeet.dll"
  Delete "$INSTDIR\bin\windows\ggml.dll"
  Delete "$INSTDIR\bin\windows\ggml-base.dll"
  Delete "$INSTDIR\bin\windows\ggml-cpu.dll"
  Delete "$INSTDIR\bin\windows\ggml-vulkan.dll"
!macroend

; Shipped by an earlier build, not by this one: the Tauri releases' copy of
; the repository placeholder app/src-tauri/resources/bin/windows/README.md.
!macro SCRIBE_NATIVE_DELETE_RETIRED
  Delete "$INSTDIR\bin\windows\README.md"
!macroend

; scribe-mcp.exe, the program Claude, Codex and other assistants start to use
; Scribe (docs/ASSISTANT-ACCESS.md). They keep it open for hours, and Windows
; lets nobody overwrite or delete a running program, but it can be renamed. So
; an update gives the old one a name from the list below and writes the new
; one in its place: a chat that is open keeps the program it started. One that
; still runs keeps its name, and the next takes the first free one. All of
; them, and nothing else, are deleted by the next install that finds them no
; longer running, and by an uninstall.
; native/installer/scribe-mcp.wxs does the same in the MSI;
; native/installer/check-engine-lists.ps1 fails when the names differ.
!macro SCRIBE_NATIVE_MCP_DELETE_OLD
  Delete "$INSTDIR\scribe-mcp-old.exe"
  Delete "$INSTDIR\scribe-mcp-old-2.exe"
  Delete "$INSTDIR\scribe-mcp-old-3.exe"
  Delete "$INSTDIR\scribe-mcp-old-4.exe"
  Delete "$INSTDIR\scribe-mcp-old-5.exe"
!macroend

!macro SCRIBE_NATIVE_MCP_RENAME NAME
  ${If} ${FileExists} "$INSTDIR\scribe-mcp.exe"
  ${AndIfNot} ${FileExists} "$INSTDIR\${NAME}"
    Rename "$INSTDIR\scribe-mcp.exe" "$INSTDIR\${NAME}"
  ${EndIf}
!macroend

; Leaves no scribe-mcp.exe, unless every old name is taken by one that still
; runs, or Windows refuses the rename.
!macro SCRIBE_NATIVE_MCP_SET_ASIDE
  !insertmacro SCRIBE_NATIVE_MCP_DELETE_OLD
  !insertmacro SCRIBE_NATIVE_MCP_RENAME "scribe-mcp-old.exe"
  !insertmacro SCRIBE_NATIVE_MCP_RENAME "scribe-mcp-old-2.exe"
  !insertmacro SCRIBE_NATIVE_MCP_RENAME "scribe-mcp-old-3.exe"
  !insertmacro SCRIBE_NATIVE_MCP_RENAME "scribe-mcp-old-4.exe"
  !insertmacro SCRIBE_NATIVE_MCP_RENAME "scribe-mcp-old-5.exe"
!macroend

; Stops the ones running from this folder, by full path, and waits for them to
; end. Windows may still give a renamed one its first path, so each may have
; any of the names. PowerShell reads what follows -Command as code and splits
; it at spaces, so the folder stands behind a # and is read from the command
; line itself.
!macro SCRIBE_NATIVE_MCP_STOP
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$dir = [Environment]::GetCommandLineArgs()[-1]; $$paths = 'scribe-mcp', 'scribe-mcp-old', 'scribe-mcp-old-2', 'scribe-mcp-old-3', 'scribe-mcp-old-4', 'scribe-mcp-old-5' | ForEach-Object { [IO.Path]::GetFullPath((Join-Path $$dir ($$_ + '.exe'))) }; $$ids = @(Get-CimInstance Win32_Process | Where-Object { $$paths -contains $$_.ExecutablePath } | ForEach-Object { $$_.ProcessId }); if ($$ids) { Stop-Process -Id $$ids -Force -ErrorAction SilentlyContinue; Wait-Process -Id $$ids -Timeout 10 -ErrorAction SilentlyContinue } #" "$INSTDIR"`
  Pop $0
!macroend

; Leaves $0 > 3 when $INSTDIR is a folder below a drive root (NSIS keeps the
; trailing backslash only on a root, so "C:\" is 3 long).
!macro SCRIBE_NATIVE_INSTDIR_LENGTH
  StrLen $0 "$INSTDIR"
!macroend

; PREINSTALL, after the shared step (the old publisher's folder adopted, three
; engines in bin\windows stopped): every engine this or an earlier build
; shipped is stopped by its full path, so the voice detector and any engine a
; later build adds are covered too. The shared step misses them all when the
; folder's path has a space (see SCRIBE_NATIVE_MCP_STOP); this one does not,
; so that file can stay as the Tauri build has it.
; The app itself is stopped first with the
; template's own check (it runs again right after this hook and then finds
; nothing), since a running app could start an engine again.
; Nothing is deleted here: an install that fails or is cancelled from here on
; leaves the old app's files where they were (the ones this build ships are
; overwritten one by one, as in today's update).
; Last, scribe-mcp.exe is moved out of the new one's way. Only when that fails
; are the running ones stopped, and an assistant may start another at once, so
; it is tried a few times. If all of it fails, the install goes on.
!macro SCRIBE_NATIVE_PREINSTALL
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  Push $0
  !insertmacro SCRIBE_NATIVE_INSTDIR_LENGTH
  ${If} $0 > 3
    nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$dir = [Environment]::GetCommandLineArgs()[-1]; $$names = ${SCRIBE_NATIVE_ENGINE_EXES}; Get-CimInstance Win32_Process | Where-Object { $$names -contains $$_.Name -and $$_.ExecutablePath -and [IO.Path]::GetFullPath($$_.ExecutablePath) -ieq [IO.Path]::GetFullPath((Join-Path $$dir $$_.Name)) } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue } #" "$INSTDIR\bin\windows"`
    Sleep 300
    Push $1
    ${For} $1 1 5
      !insertmacro SCRIBE_NATIVE_MCP_SET_ASIDE
      ${IfNot} ${FileExists} "$INSTDIR\scribe-mcp.exe"
        ${ExitFor}
      ${EndIf}
      !insertmacro SCRIBE_NATIVE_MCP_STOP
    ${Next}
    Pop $1
    ClearErrors
  ${EndIf}
  Pop $0
!macroend

; POSTINSTALL, once this build's files are written:
; 1. The files an earlier build shipped and this one does not go (the update
;    never runs the old uninstaller, and the new one deletes only its own
;    files, so nothing else would ever remove them), and so does the old
;    scribe-mcp.exe, unless an assistant still runs it.
; 2. The Tauri build's WebView2 data folder is left over (N8 Tray's D47).
;    Tauri 2 gives WebView2 the app's local data folder,
;    %LOCALAPPDATA%\<identifier>, and WebView2 keeps its data in EBWebView
;    there. Only that one folder goes, only for this build's identifier
;    (${BUNDLEID}): the same folder holds the app's cache and logs, which
;    stay, and another flavor's (Scribe Dev's) folder is never named.
;    The old app has exited (the updater plugin exits right after starting
;    the setup, and the template's check stops a running copy), but its
;    WebView2 processes can outlive it for a moment and hold files open, so
;    the ones started for this folder (their --user-data-dir names it) are
;    stopped first; any other WebView2 process is left alone.
!macro SCRIBE_NATIVE_POSTINSTALL
  Push $0
  !insertmacro SCRIBE_NATIVE_INSTDIR_LENGTH
  ${If} $0 > 3
    !insertmacro SCRIBE_NATIVE_DELETE_RETIRED
    !insertmacro SCRIBE_NATIVE_MCP_DELETE_OLD
  ${EndIf}
  Pop $0
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$dir = [Environment]::GetCommandLineArgs()[-1]; $$want = [IO.Path]::GetFullPath($$dir).TrimEnd('\'); Get-CimInstance Win32_Process | Where-Object { $$_.Name -eq 'msedgewebview2.exe' -and (($$_.CommandLine -replace [char]34, '') -match '--user-data-dir=(.+?)(\s--|$$)') -and [IO.Path]::GetFullPath($$Matches[1]).TrimEnd('\') -ieq $$want } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue } #" "$LOCALAPPDATA\${BUNDLEID}\EBWebView"`
  Sleep 300
  RMDir /r "$LOCALAPPDATA\${BUNDLEID}\EBWebView"
!macroend

; POSTUNINSTALL: on a real uninstall (not the uninstall step of an update),
; every file any Scribe build shipped under bin\windows goes (an earlier
; build's, or one this build lacks), then bin\windows, bin and the install
; folder, each only if that leaves it empty.
; Every scribe-mcp.exe goes too, stopped first if it runs. The template could
; not delete one that runs, so it is renamed, and no assistant can start it
; again between the stop and the delete.
!macro SCRIBE_NATIVE_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    Push $0
    !insertmacro SCRIBE_NATIVE_INSTDIR_LENGTH
    ${If} $0 > 3
      Push $1
      ${For} $1 1 5
        !insertmacro SCRIBE_NATIVE_MCP_SET_ASIDE
        !insertmacro SCRIBE_NATIVE_MCP_DELETE_OLD
        ${IfNot} ${FileExists} "$INSTDIR\scribe-mcp.exe"
        ${AndIfNot} ${FileExists} "$INSTDIR\scribe-mcp-old.exe"
        ${AndIfNot} ${FileExists} "$INSTDIR\scribe-mcp-old-2.exe"
        ${AndIfNot} ${FileExists} "$INSTDIR\scribe-mcp-old-3.exe"
        ${AndIfNot} ${FileExists} "$INSTDIR\scribe-mcp-old-4.exe"
        ${AndIfNot} ${FileExists} "$INSTDIR\scribe-mcp-old-5.exe"
          ${ExitFor}
        ${EndIf}
        !insertmacro SCRIBE_NATIVE_MCP_STOP
      ${Next}
      Pop $1
      !insertmacro SCRIBE_NATIVE_DELETE_ENGINE_FILES
      !insertmacro SCRIBE_NATIVE_DELETE_RETIRED
      RMDir "$INSTDIR\bin\windows"
      RMDir "$INSTDIR\bin"
      RMDir "$INSTDIR"
    ${EndIf}
    Pop $0
  ${EndIf}
!macroend

!include "${__FILEDIR__}\..\..\app\src-tauri\installer-hooks.nsh"
