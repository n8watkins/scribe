; Custom NSIS installer hooks for Scribe.
;
; PUBLISHER CHANGE (natkins -> n8builds.dev). The installer remembers the install
; folder under HKCU\Software\<publisher>\Scribe and reads it back on the next
; install, so changing `bundle.publisher` makes it look under a new key.
; - v0.16.2 and later copies write the new key (n8builds.dev) themselves, so an
;   update from them lands in the same folder.
; - Older copies only have the old key (natkins). SCRIBE_ADOPT_OLD_INSTALL_DIR
;   reads it as a fallback when the new key is empty, so an update never makes
;   a second copy in the default folder. Only a silent or passive run (what the
;   updater does) adopts it, in PREINSTALL: those runs skip the folder page,
;   so nothing the user picked can be overridden. An interactive run keeps
;   the folder page's default, so an interactive install over a version older
;   than 0.16.2 in a custom folder shows the default folder (the user can
;   browse to the old one). A folder passed with /D= wins, except /D= of the
;   default folder itself.
; - POSTINSTALL then removes the old key, and POSTUNINSTALL removes both keys
;   unless the run is an update.
!define SCRIBE_OLD_MANUFACTURER "natkins"

; Sets $INSTDIR to the folder the old publisher key recorded, when $INSTDIR is
; still the default folder (so no other /D= folder was passed), the new key
; records none, and the old folder exists.
;
; This cannot test the template's $CmdLineInstallDir: this file is parsed
; before that variable is declared, so NSIS reads the name as the built-in
; $CMDLINE followed by the text "InstallDir", which is never empty. (Found on a
; Windows runner; see .github/workflows/installer-upgrade.yml.) The one case
; this cannot tell apart is an explicit /D= of the default folder itself over
; an old custom-folder key.
!macro SCRIBE_ADOPT_OLD_INSTALL_DIR
  ${If} $INSTDIR == "$LOCALAPPDATA\${PRODUCTNAME}"
    Push $0
    Push $1
    ReadRegStr $0 HKCU "${MANUPRODUCTKEY}" ""
    ${If} $0 == ""
      ReadRegStr $1 HKCU "Software\${SCRIBE_OLD_MANUFACTURER}\${PRODUCTNAME}" ""
      ${If} $1 != ""
      ${AndIf} ${FileExists} "$1\*.*"
        StrCpy $INSTDIR $1
      ${EndIf}
    ${EndIf}
    Pop $1
    Pop $0
  ${EndIf}
!macroend

; NATIVE BUILD: each hook below ends with a SCRIBE_NATIVE_* macro, which only
; the native build's hooks file (native/installer/hooks.nsh) defines before it
; includes this one. The Tauri build defines none, so `!ifmacrodef` drops the
; lines and its installer compiles exactly as before
; (.github/workflows/native-installer.yml compiles the installer with this
; file and with main's and compares the two setups byte for byte).
!macro NSIS_HOOK_POSTINSTALL
  DeleteRegKey HKCU "Software\${SCRIBE_OLD_MANUFACTURER}\${PRODUCTNAME}"
  DeleteRegKey /ifempty HKCU "Software\${SCRIBE_OLD_MANUFACTURER}"
  !ifmacrodef SCRIBE_NATIVE_POSTINSTALL
    !insertmacro SCRIBE_NATIVE_POSTINSTALL
  !endif
!macroend

; The default uninstall keeps the folder key so a reinstall goes to the same
; place; remove it (and any old-publisher key) on a real uninstall. An update
; skips this because the new installer rewrites the key right after.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegKey HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"
    DeleteRegKey HKCU "Software\${SCRIBE_OLD_MANUFACTURER}\${PRODUCTNAME}"
    DeleteRegKey /ifempty HKCU "Software\${SCRIBE_OLD_MANUFACTURER}"
  ${EndIf}
  !ifmacrodef SCRIBE_NATIVE_POSTUNINSTALL
    !insertmacro SCRIBE_NATIVE_POSTUNINSTALL
  !endif
!macroend

;
; PREINSTALL: kill Scribe's leftover speech engines before overwriting files.
; Each of them (bin/windows/whisper-server.exe, the Parakeet sidecar
; scribe-parakeet.exe and whisper-cli.exe) loads the ggml-*.dll next to it; if
; a previous run exited non-gracefully (crash, force-kill, an interrupted
; update) one can orphan and keep its exe and those DLLs locked, which makes
; the next install fail with "Error opening file for writing:
; ...\bin\windows\ggml-base.dll". Killing them here lets the overwrite succeed.
; Scribe stops its engines itself before it starts an update, so normally there
; is nothing to stop. Match each executable's full path. Killing by image name
; would also terminate an unrelated whisper.cpp program owned by another
; application or the user. Failures are ignored.
!macro NSIS_HOOK_PREINSTALL
  ${If} ${Silent}
  ${OrIf} $PassiveMode = 1
    !insertmacro SCRIBE_ADOPT_OLD_INSTALL_DIR
    SetOutPath $INSTDIR
  ${EndIf}
  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "& { param([string] $$dir) $$names = 'whisper-server.exe', 'scribe-parakeet.exe', 'whisper-cli.exe'; Get-CimInstance Win32_Process | Where-Object { $$names -contains $$_.Name -and $$_.ExecutablePath -and [IO.Path]::GetFullPath($$_.ExecutablePath) -ieq [IO.Path]::GetFullPath((Join-Path $$dir $$_.Name)) } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue } }" "$INSTDIR\bin\windows"`
  Sleep 300
  !ifmacrodef SCRIBE_NATIVE_PREINSTALL
    !insertmacro SCRIBE_NATIVE_PREINSTALL
  !endif
!macroend
