; The native build's NSIS hooks (Phase 4, docs/NATIVE-PHASE4.md). The config
; the native installer is bundled with (native/installer/stage.ps1) names this
; file; it defines the native-only steps, then includes the shared hooks file
; of the Tauri build, whose hooks call these steps at their end. The Tauri
; build never sees this file, so nothing here changes its installer.
;
; The install folder is not Scribe's own: the folder page and /D= take any
; folder (typing one does not add \Scribe), and SCRIBE_ADOPT_OLD_INSTALL_DIR
; can bring such a folder back. Scribe can live in D:\Apps beside other tools
; that keep D:\Apps\bin. So nothing here renames, deletes or stops anything by
; folder: only the files a Scribe build has shipped, by name, and a folder
; only when it is empty (RMDir without /r). None of it is done when $INSTDIR
; is empty or a drive root.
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
    ClearErrors
    Rename "$INSTDIR\scribe-mcp.exe" "$INSTDIR\${NAME}"
    ${IfNot} ${Errors}
      StrCpy $SCRIBE_NATIVE_MCP_AT "${NAME}"
    ${EndIf}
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

; ALL OR NOTHING. The template writes the new files over the old ones, and a
; silent setup skips a file it cannot write: when another program (a virus
; scanner, say) had Scribe.exe open at that moment, the old one stayed,
; Installed apps said the new version, and the setup reported success. So
; before anything is written,
; each old file gets a second name (Scribe.exe.scribe-old). Windows refuses
; that while another program has the file open without allowing it, so this is
; also the test; and once it is done, nobody can be holding the place a new
; file goes to. Then:
; - a file that is held is waited for, up to 30 seconds in all. If it stays
;   held, every old file gets its name back and the setup fails (exit code 2)
;   before it wrote anything.
; - a new file that cannot be written ends the install too (AllowSkipFiles
;   off), and .onInstFailed puts the old ones back.
; - a new version that is written deletes the old files (POSTINSTALL).
; An old file whose new one is missing (the PC lost power in between) is kept
; until the next install has written it.

Var SCRIBE_NATIVE_EXE    ; the app's file name
Var SCRIBE_NATIVE_HAD    ; 1: there was a Scribe here before this setup
Var SCRIBE_NATIVE_ASIDE  ; 1: old files may have their second name
Var SCRIBE_NATIVE_MCP_AT ; the old name scribe-mcp.exe got, if it was renamed
Var SCRIBE_NATIVE_HELD   ; the file another program holds, or empty
Var SCRIBE_NATIVE_LEFT   ; the same, while files are put back
Var SCRIBE_NATIVE_WAITED ; milliseconds waited so far
Var SCRIBE_NATIVE_RUNS   ; how many Scribes run from this folder
Var SCRIBE_NATIVE_CLOSE  ; 1: they may be closed (nobody to ask, or asked)
Var SCRIBE_NATIVE_OTHERS ; other programs last seen with the app's file open
Var SCRIBE_NATIVE_STEP   ; what the setup is doing, for the note a failure leaves

; Every file this build writes but scribe-mcp.exe, which has names of its own
; (above), and uninstall.exe, which the template writes last and which the
; old one can stand in for. check-engine-lists.ps1 fails when one is missing.
!macro SCRIBE_NATIVE_EACH_FILE DO
  !insertmacro ${DO} "$SCRIBE_NATIVE_EXE"
  !insertmacro ${DO} "bin\windows\whisper-cli.exe"
  !insertmacro ${DO} "bin\windows\whisper-server.exe"
  !insertmacro ${DO} "bin\windows\scribe-parakeet.exe"
  !insertmacro ${DO} "bin\windows\whisper-vad-speech-segments.exe"
  !insertmacro ${DO} "bin\windows\whisper.dll"
  !insertmacro ${DO} "bin\windows\parakeet.dll"
  !insertmacro ${DO} "bin\windows\ggml.dll"
  !insertmacro ${DO} "bin\windows\ggml-base.dll"
  !insertmacro ${DO} "bin\windows\ggml-cpu.dll"
  !insertmacro ${DO} "bin\windows\ggml-vulkan.dll"
  !insertmacro ${DO} "models\ggml-silero-v5.1.2.bin"
  !insertmacro ${DO} "models\README.md"
  !insertmacro ${DO} "THIRD-PARTY-NOTICES.txt"
!macroend

!macro SCRIBE_NATIVE_DELETE_ASIDE FILE
  Delete "$INSTDIR\${FILE}.scribe-old"
!macroend

; An earlier update's old file, which something held when it was to go.
!macro SCRIBE_NATIVE_DELETE_LEFTOVER FILE
  ${If} ${FileExists} "$INSTDIR\${FILE}.scribe-old"
  ${AndIf} ${FileExists} "$INSTDIR\${FILE}"
    Delete "$INSTDIR\${FILE}.scribe-old"
    ${If} ${FileExists} "$INSTDIR\${FILE}.scribe-old"
      StrCpy $SCRIBE_NATIVE_HELD "${FILE}.scribe-old"
    ${EndIf}
  ${EndIf}
!macroend

!macro SCRIBE_NATIVE_SET_ASIDE FILE
  ${If} ${FileExists} "$INSTDIR\${FILE}"
    ClearErrors
    Rename "$INSTDIR\${FILE}" "$INSTDIR\${FILE}.scribe-old"
    ${If} ${Errors}
      StrCpy $SCRIBE_NATIVE_HELD "${FILE}"
    ${EndIf}
  ${EndIf}
!macroend

!macro SCRIBE_NATIVE_PUT_BACK FILE
  ${If} ${FileExists} "$INSTDIR\${FILE}.scribe-old"
    Delete "$INSTDIR\${FILE}"
    Rename "$INSTDIR\${FILE}.scribe-old" "$INSTDIR\${FILE}"
    ${If} ${FileExists} "$INSTDIR\${FILE}.scribe-old"
      StrCpy $SCRIBE_NATIVE_LEFT "${FILE}"
    ${EndIf}
  ${EndIf}
!macroend

; Every old file back under its own name. A scanner can hold a new one that
; was only just written, so this waits up to 30 seconds too.
!macro SCRIBE_NATIVE_PUT_ALL_BACK
  StrCpy $SCRIBE_NATIVE_WAITED 0
  ${Do}
    StrCpy $SCRIBE_NATIVE_LEFT ""
    !insertmacro SCRIBE_NATIVE_EACH_FILE SCRIBE_NATIVE_PUT_BACK
    ${If} $SCRIBE_NATIVE_MCP_AT != ""
    ${AndIf} ${FileExists} "$INSTDIR\$SCRIBE_NATIVE_MCP_AT"
      Delete "$INSTDIR\scribe-mcp.exe"
      Rename "$INSTDIR\$SCRIBE_NATIVE_MCP_AT" "$INSTDIR\scribe-mcp.exe"
      ${If} ${FileExists} "$INSTDIR\$SCRIBE_NATIVE_MCP_AT"
        StrCpy $SCRIBE_NATIVE_LEFT "scribe-mcp.exe"
      ${EndIf}
    ${EndIf}
    ${If} $SCRIBE_NATIVE_LEFT == ""
    ${OrIf} $SCRIBE_NATIVE_WAITED >= 30000
      ${ExitDo}
    ${EndIf}
    Sleep 500
    IntOp $SCRIBE_NATIVE_WAITED $SCRIBE_NATIVE_WAITED + 500
  ${Loop}
  StrCpy $SCRIBE_NATIVE_MCP_AT ""
  StrCpy $SCRIBE_NATIVE_ASIDE 0
!macroend

; Names Scribe.exe as held when Windows would not rename it now. Renaming is
; what is asked for (the DELETE right, sharing everything), not writing: a
; Scribe that only runs can be renamed, and is stopped by the next step.
!macro SCRIBE_NATIVE_PROBE_EXE
  ${If} ${FileExists} "$INSTDIR\$SCRIBE_NATIVE_EXE"
    StrCpy $1 "$INSTDIR\$SCRIBE_NATIVE_EXE"
    System::Call 'kernel32::CreateFile(t r1, i 0x10000, i 7, p 0, i 3, i 0, p 0) p .r0'
    ${If} $0 = -1
      StrCpy $SCRIBE_NATIVE_HELD $SCRIBE_NATIVE_EXE
    ${Else}
      System::Call 'kernel32::CloseHandle(p r0)'
    ${EndIf}
  ${EndIf}
!macroend

; Closes the Scribe that runs from this folder, and nothing else. Leaves in
; $SCRIBE_NATIVE_RUNS how many still run; with $SCRIBE_NATIVE_CLOSE not 1 it
; only counts them.
; The template's check asks Windows' Restart Manager to close every program
; that has Scribe.exe open, and ends the setup at once (exit code 2) when one
; may not be closed. Windows itself or Explorer has it open for a few
; milliseconds now and then, so an update failed when that was the moment. Who
; else has the file open does not matter here: either it can be renamed all the
; same, or it is waited for. So Restart Manager only says who has it open, and
; is given the Scribes among them to close.
; Its list has 668 bytes for each program (RM_PROCESS_INFO): the process id and
; start time (12 bytes, RM_UNIQUE_PROCESS), then the name (256 characters).
; The Scribes' first 12 bytes are moved together at the front of the list,
; which is the form Restart Manager takes them in.
Function ScribeNativeCloseApp
  StrCpy $SCRIBE_NATIVE_RUNS 0
  ${If} $SCRIBE_NATIVE_EXE == ""
  ${OrIfNot} ${FileExists} "$INSTDIR\$SCRIBE_NATIVE_EXE"
    Return
  ${EndIf}
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  Push $7
  Push $8
  Push $9
  System::Alloc 21376 ; 32 programs
  Pop $2
  StrCpy $4 0
  !insertmacro RestartManager_StartSession $1
  ${If} $1 != ""
    !insertmacro RestartManager_RegisterFile $1 "$INSTDIR\$SCRIBE_NATIVE_EXE"
    ${If} $0 = 0
      StrCpy $4 32
      System::Call 'RSTRTMGR::RmGetList(i r1, *i .r3, *i r4r4, p r2, *i .r5) i .r0'
      ${If} $0 <> 0
        StrCpy $4 0
      ${EndIf}
    ${EndIf}
    !insertmacro RestartManager_EndSession $1
  ${EndIf}
  ${If} $4 > 0
    StrCpy $3 ""
    StrCpy $5 0
    StrCpy $6 $2
    ${DoWhile} $5 < $4
      System::Call '*$6(i .r7)'
      StrCpy $9 ""
      System::Call 'kernel32::OpenProcess(i 0x1000, i 0, i r7) p .r8'
      ${If} $8 P<> 0
        System::Call 'kernel32::QueryFullProcessImageNameW(p r8, i 0, w .r9, *i ${NSIS_MAX_STRLEN}) i .r0'
        System::Call 'kernel32::CloseHandle(p r8)'
        ${If} $0 = 0
          StrCpy $9 ""
        ${EndIf}
      ${EndIf}
      ${GetFileName} "$9" $9
      ${If} $9 == $SCRIBE_NATIVE_EXE
        IntOp $8 $SCRIBE_NATIVE_RUNS * 12
        IntOp $8 $2 + $8
        System::Call 'kernel32::RtlMoveMemory(p r8, p r6, i 12)'
        IntOp $SCRIBE_NATIVE_RUNS $SCRIBE_NATIVE_RUNS + 1
      ${Else}
        IntOp $8 $6 + 12
        System::Call '*$8(&w256 .r9)'
        StrCpy $3 "$3$9 (process $7); "
      ${EndIf}
      IntOp $6 $6 + 668
      IntOp $5 $5 + 1
    ${Loop}
    ${If} $3 != ""
      StrCpy $SCRIBE_NATIVE_OTHERS $3
    ${EndIf}
  ${EndIf}
  ${If} $SCRIBE_NATIVE_RUNS > 0
  ${AndIf} $SCRIBE_NATIVE_CLOSE = 1
    !insertmacro RestartManager_StartSession $1
    ${If} $1 != ""
      StrCpy $4 $SCRIBE_NATIVE_RUNS
      System::Call 'RSTRTMGR::RmRegisterResources(i r1, i 0, p 0, i r4, p r2, i 0, p 0) i .r0'
      ${If} $0 = 0
        System::Call 'RSTRTMGR::RmShutdown(i r1, i ${RmForceShutdown}, p 0) i .r0'
        ${If} $0 = 0
          StrCpy $SCRIBE_NATIVE_RUNS 0
        ${EndIf}
      ${EndIf}
      !insertmacro RestartManager_EndSession $1
    ${EndIf}
  ${EndIf}
  System::Free $2
  Pop $9
  Pop $8
  Pop $7
  Pop $6
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd

; The same for the setup: a window that is open asks first, once, in the
; template's words. Names Scribe.exe as held when Scribe could not be closed.
!macro SCRIBE_NATIVE_CLOSE_APP
  ${If} ${Silent}
  ${OrIf} $PassiveMode = 1
    StrCpy $SCRIBE_NATIVE_CLOSE 1
  ${EndIf}
  Call ScribeNativeCloseApp
  ${If} $SCRIBE_NATIVE_RUNS > 0
  ${AndIf} $SCRIBE_NATIVE_CLOSE <> 1
    nsis_tauri_utils::StrReplace "$(appRunning)" "{{product_name}}" "${PRODUCTNAME}"
    Pop $R1
    nsis_tauri_utils::StrReplace "$(appRunningOkKill)" "{{product_name}}" "${PRODUCTNAME}"
    Pop $R2
    ${If} ${Cmd} `MessageBox MB_OKCANCEL "$R2" IDCANCEL`
      Abort $R1
    ${EndIf}
    StrCpy $SCRIBE_NATIVE_CLOSE 1
    Call ScribeNativeCloseApp
  ${EndIf}
  ${If} $SCRIBE_NATIVE_RUNS > 0
    StrCpy $SCRIBE_NATIVE_HELD $SCRIBE_NATIVE_EXE
  ${EndIf}
!macroend

; The last resort of a silent or passive setup, when the wait ran out: closes
; the programs that have Scribe.exe open, those Windows lets it close.
!macro SCRIBE_NATIVE_CLOSE_HOLDERS
  !insertmacro RestartManager_StartSession $1
  ${If} $1 != ""
    !insertmacro RestartManager_RegisterFile $1 "$INSTDIR\$SCRIBE_NATIVE_EXE"
    ${If} $0 = 0
      System::Call 'RSTRTMGR::RmShutdown(i r1, i ${RmForceShutdown}, p 0) i .r0'
    ${EndIf}
    !insertmacro RestartManager_EndSession $1
  ${EndIf}
!macroend

!macro SCRIBE_NATIVE_WAIT
  ${If} $SCRIBE_NATIVE_WAITED = 0
    DetailPrint "Another program has $SCRIBE_NATIVE_HELD open. Waiting up to 30 seconds for it..."
  ${EndIf}
  Sleep 500
  IntOp $SCRIBE_NATIVE_WAITED $SCRIBE_NATIVE_WAITED + 500
!macroend

; Every engine this or an earlier build shipped is stopped by its full path,
; so the voice detector and any engine a later build adds are covered too. The
; shared step misses them all when the folder's path has a space (see
; SCRIBE_NATIVE_MCP_STOP); this one does not, so that file can stay as the
; Tauri build has it. No pause after it: a program that is still ending can be
; renamed, and a file that cannot be is waited for.
!macro SCRIBE_NATIVE_STOP_ENGINES
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$dir = [Environment]::GetCommandLineArgs()[-1]; $$names = ${SCRIBE_NATIVE_ENGINE_EXES}; Get-CimInstance Win32_Process | Where-Object { $$names -contains $$_.Name -and $$_.ExecutablePath -and [IO.Path]::GetFullPath($$_.ExecutablePath) -ieq [IO.Path]::GetFullPath((Join-Path $$dir $$_.Name)) } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue } #" "$INSTDIR\bin\windows"`
  Pop $0
!macroend

; One try at having no old file in the way, waiting included. Leaves
; $SCRIBE_NATIVE_HELD empty, or naming the file that stayed held.
; 1. Wait for Scribe.exe while another program keeps it from being renamed. If
;    the wait runs out and there is nobody to ask, that program is closed when
;    Windows lets it be.
; 2. The app is stopped, then the engines, since a running app could start one
;    again. Never with the template's check (see ScribeNativeCloseApp).
; 3. The files are set aside, scribe-mcp.exe last. The app is looked for again
;    right before, in case it was started in the meantime. The running
;    scribe-mcp.exe are stopped only when no rename works, and an assistant
;    may start another at once, so that is tried again too.
!macro SCRIBE_NATIVE_CLEAR_THE_WAY
  StrCpy $SCRIBE_NATIVE_STEP "looking for files another program holds"
  StrCpy $SCRIBE_NATIVE_WAITED 0
  ${Do}
    StrCpy $SCRIBE_NATIVE_HELD ""
    !insertmacro SCRIBE_NATIVE_PROBE_EXE
    !insertmacro SCRIBE_NATIVE_EACH_FILE SCRIBE_NATIVE_DELETE_LEFTOVER
    ${If} $SCRIBE_NATIVE_HELD == ""
    ${OrIf} $SCRIBE_NATIVE_WAITED >= 30000
      ${ExitDo}
    ${EndIf}
    !insertmacro SCRIBE_NATIVE_WAIT
  ${Loop}
  ; With a leftover still there, an old file would have nowhere to go.
  ${If} $SCRIBE_NATIVE_HELD == ""
  ${OrIf} $SCRIBE_NATIVE_HELD == $SCRIBE_NATIVE_EXE
    StrCpy $SCRIBE_NATIVE_STEP "closing Scribe"
    ${If} $SCRIBE_NATIVE_HELD != ""
      ${If} ${Silent}
      ${OrIf} $PassiveMode = 1
        !insertmacro SCRIBE_NATIVE_CLOSE_HOLDERS
      ${EndIf}
    ${EndIf}
    !insertmacro SCRIBE_NATIVE_CLOSE_APP
    !insertmacro SCRIBE_NATIVE_STOP_ENGINES
    StrCpy $SCRIBE_NATIVE_STEP "setting the old files aside"
    StrCpy $SCRIBE_NATIVE_ASIDE 1
    ${Do}
      StrCpy $SCRIBE_NATIVE_HELD ""
      !insertmacro SCRIBE_NATIVE_PROBE_EXE
      ${If} $SCRIBE_NATIVE_HELD == ""
        !insertmacro SCRIBE_NATIVE_CLOSE_APP
      ${EndIf}
      ${If} $SCRIBE_NATIVE_HELD == ""
        !insertmacro SCRIBE_NATIVE_EACH_FILE SCRIBE_NATIVE_SET_ASIDE
      ${EndIf}
      ${If} $SCRIBE_NATIVE_HELD == ""
        !insertmacro SCRIBE_NATIVE_MCP_SET_ASIDE
        ${If} ${FileExists} "$INSTDIR\scribe-mcp.exe"
          StrCpy $SCRIBE_NATIVE_HELD "scribe-mcp.exe"
          !insertmacro SCRIBE_NATIVE_MCP_STOP
          ; about what stopping them took
          IntOp $SCRIBE_NATIVE_WAITED $SCRIBE_NATIVE_WAITED + 500
        ${EndIf}
      ${EndIf}
      ${If} $SCRIBE_NATIVE_HELD == ""
      ${OrIf} $SCRIBE_NATIVE_WAITED >= 30000
        ${ExitDo}
      ${EndIf}
      !insertmacro SCRIBE_NATIVE_WAIT
    ${Loop}
  ${EndIf}
!macroend

; PREINSTALL, after the shared step (the old publisher's folder adopted, three
; engines in bin\windows stopped). A window that is open says what is waited
; for and then asks; a silent or passive setup never asks. (The template's own
; check for a running app runs once more after this and finds nothing.)
!macro SCRIBE_NATIVE_PREINSTALL
  AllowSkipFiles off
  Delete "$TEMP\scribe-setup-failed.txt"
  StrCpy $SCRIBE_NATIVE_EXE "${MAINBINARYNAME}.exe"
  ${If} ${FileExists} "$INSTDIR\$SCRIBE_NATIVE_EXE"
  ${OrIf} ${FileExists} "$INSTDIR\$SCRIBE_NATIVE_EXE.scribe-old"
    StrCpy $SCRIBE_NATIVE_HAD 1
  ${EndIf}
  !insertmacro SCRIBE_NATIVE_INSTDIR_LENGTH
  ${If} $0 > 3
    ${Do}
      !insertmacro SCRIBE_NATIVE_CLEAR_THE_WAY
      ${If} $SCRIBE_NATIVE_HELD == ""
        ${ExitDo}
      ${EndIf}
      ${If} $SCRIBE_NATIVE_ASIDE = 1
        !insertmacro SCRIBE_NATIVE_PUT_ALL_BACK
      ${EndIf}
      ${If} ${Silent}
      ${OrIf} $PassiveMode = 1
      ${OrIf} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Another program has $SCRIBE_NATIVE_HELD open, so Setup cannot replace it. It may be a virus scanner.$\n$\nWait a moment and click Retry, or click Cancel to keep the ${PRODUCTNAME} you have." /SD IDCANCEL IDCANCEL`
        Abort "Another program kept $SCRIBE_NATIVE_HELD open, so nothing was installed. The ${PRODUCTNAME} you had is unchanged."
      ${EndIf}
    ${Loop}
    ClearErrors
  ${Else}
    !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${EndIf}
  StrCpy $SCRIBE_NATIVE_STEP "writing the new files"
!macroend

; An install that failed or was cancelled: the old files get their names back,
; and when Scribe's updater started this setup (/R), the Scribe it closed is
; started again, as the template does after an install that worked. Its next
; start sees that it is still the old version and says the update did not
; finish (crates/scribe-core/src/updates.rs). In a silent setup this runs at
; once, in one with a window when that is closed.
; A silent setup shows nobody why it failed, so a note stays behind in
; %TEMP%\scribe-setup-failed.txt: the step it reached and who had the app's file
; open. The next setup deletes it. A failed setup without a note never got as
; far as its first section.
; This file comes before the template's own definitions, so the app's name is
; a variable here, and ExecShell stands in for the plugin the template uses:
; the two differ only in a setup run as administrator.
Function .onInstFailed
  ${If} $SCRIBE_NATIVE_ASIDE = 1
    !insertmacro SCRIBE_NATIVE_PUT_ALL_BACK
  ${EndIf}
  StrCpy $SCRIBE_NATIVE_CLOSE 0
  Call ScribeNativeCloseApp
  ${If} $SCRIBE_NATIVE_STEP == ""
    StrCpy $SCRIBE_NATIVE_STEP "before the first step"
  ${EndIf}
  ClearErrors
  FileOpen $0 "$TEMP\scribe-setup-failed.txt" w
  ${IfNot} ${Errors}
    FileWrite $0 "Step: $SCRIBE_NATIVE_STEP$\r$\n"
    FileWrite $0 "File that was held: $SCRIBE_NATIVE_HELD$\r$\n"
    FileWrite $0 "Other programs with $SCRIBE_NATIVE_EXE open: $SCRIBE_NATIVE_OTHERS$\r$\n"
    FileWrite $0 "Scribes running from the folder: $SCRIBE_NATIVE_RUNS$\r$\n"
    FileClose $0
  ${EndIf}
  ${If} $SCRIBE_NATIVE_HAD = 1
  ${AndIf} ${FileExists} "$INSTDIR\$SCRIBE_NATIVE_EXE"
    ${GetOptions} $CMDLINE "/P" $R0
    ${IfNot} ${Errors}
    ${OrIf} ${Silent}
      ${GetOptions} $CMDLINE "/R" $R0
      ${IfNot} ${Errors}
        ${GetOptions} $CMDLINE "/ARGS" $R0
        ExecShell "open" "$INSTDIR\$SCRIBE_NATIVE_EXE" "$R0"
      ${EndIf}
    ${EndIf}
  ${EndIf}
FunctionEnd

; POSTINSTALL, once this build's files are written:
; 1. The files an earlier build shipped and this one does not go (the update
;    never runs the old uninstaller, and the new one deletes only its own
;    files, so nothing else would ever remove them), and so does the old
;    scribe-mcp.exe, unless an assistant still runs it. The files set aside
;    above go too, tried again at the end; one that is still held then goes
;    with the next install or the uninstall.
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
    StrCpy $SCRIBE_NATIVE_ASIDE 0
    !insertmacro SCRIBE_NATIVE_EACH_FILE SCRIBE_NATIVE_DELETE_ASIDE
    !insertmacro SCRIBE_NATIVE_DELETE_RETIRED
    !insertmacro SCRIBE_NATIVE_MCP_DELETE_OLD
  ${EndIf}
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$dir = [Environment]::GetCommandLineArgs()[-1]; $$want = [IO.Path]::GetFullPath($$dir).TrimEnd('\'); Get-CimInstance Win32_Process | Where-Object { $$_.Name -eq 'msedgewebview2.exe' -and (($$_.CommandLine -replace [char]34, '') -match '--user-data-dir=(.+?)(\s--|$$)') -and [IO.Path]::GetFullPath($$Matches[1]).TrimEnd('\') -ieq $$want } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue } #" "$LOCALAPPDATA\${BUNDLEID}\EBWebView"`
  Sleep 300
  RMDir /r "$LOCALAPPDATA\${BUNDLEID}\EBWebView"
  !insertmacro SCRIBE_NATIVE_INSTDIR_LENGTH
  ${If} $0 > 3
    !insertmacro SCRIBE_NATIVE_EACH_FILE SCRIBE_NATIVE_DELETE_ASIDE
  ${EndIf}
  Pop $0
!macroend

; POSTUNINSTALL: on a real uninstall (not the uninstall step of an update),
; every file any Scribe build shipped under bin\windows goes (an earlier
; build's, or one this build lacks) and any old file an update left set aside,
; then models, bin\windows, bin and the install folder, each only if that
; leaves it empty.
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
      StrCpy $SCRIBE_NATIVE_EXE "${MAINBINARYNAME}.exe"
      !insertmacro SCRIBE_NATIVE_EACH_FILE SCRIBE_NATIVE_DELETE_ASIDE
      RMDir "$INSTDIR\models"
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
