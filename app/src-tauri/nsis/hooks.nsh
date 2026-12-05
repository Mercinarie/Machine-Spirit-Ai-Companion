; Machine Spirit: hooks into Tauri's NSIS installer (standalone plan, milestone 6).
; Built by tools/release.ps1; the steps they run are in src/install.rs.
;
; What they add to Tauri's own installer and uninstaller:
; - a running companion quits cleanly before files are replaced or removed (its guard too);
; - the app's own folders (the voice service, its Python and models) are replaced whole, so
;   an upgrade leaves no stale files behind; the user's data folder is never touched;
; - after install: bin\ (machine-spirit-say) on the user's PATH, and the Run key entry on the
;   installed program when Start with Windows is on (the default), replacing a dev copy's;
; - uninstall: PATH and Run entry removed; the personal data folder deleted only when the
;   owner ticks the box; an uninstall started by this installer during an upgrade always
;   keeps the data.

; The companion's colours (app/src/theme.css): dark slate, brass, bone.
!define MUI_BGCOLOR "081012"
!define MUI_TEXTCOLOR "E3C58E"
!define MUI_INSTFILESPAGE_COLORS "ECDCAE 081012"
!define MUI_HEADERIMAGE_RIGHT

; Shorter than the stock welcome text, which runs off the page under a long product name.
!define MUI_WELCOMEPAGE_TEXT "This installs ${PRODUCTNAME} for you alone; it needs no administrator.$\r$\n$\r$\nIf the companion is running, he is asked to quit first. Your memory, reminders, settings and models are kept.$\r$\n$\r$\nClick Next to continue."

; The finish page's tick boxes ("Run ...", "Create desktop shortcut"): with visual styles on,
; Windows draws their text black, which vanishes on the dark page. Classic controls take a
; text colour; white, so they read clearly.
!define MUI_FORCECLASSICCONTROLS
!macro NSIS_HOOK_PREFINISHPAGE
  !define MUI_PAGE_CUSTOMFUNCTION_SHOW MS_FinishShow
!macroend
Function MS_FinishShow
  ; nsDialogs numbers the page's controls from 1200: image, title, text, then the two boxes.
  FindWindow $R0 "#32770" "" $HWNDPARENT
  GetDlgItem $R1 $R0 1203
  SetCtlColors $R1 "FFFFFF" "081012"
  GetDlgItem $R1 $R0 1204
  SetCtlColors $R1 "FFFFFF" "081012"
FunctionEnd

; An uninstall started by this installer (its "uninstall before installing" step during an
; upgrade) inherits this variable and keeps the user's data and start-up entry.
!define MUI_CUSTOMFUNCTION_GUIINIT MS_MarkInstaller
Function MS_MarkInstaller
  System::Call 'Kernel32::SetEnvironmentVariable(t "MACHINE_SPIRIT_SETUP_RUNNING", t "1") i'
FunctionEnd

!macro MS_RemoveAppFolders
  ; Only the app's own folders inside the install folder.
  RMDir /r "$INSTDIR\voice-runtime"
  RMDir /r "$INSTDIR\voice"
  RMDir /r "$INSTDIR\voice-models"
  RMDir /r "$INSTDIR\tools"
  RMDir /r "$INSTDIR\resources"
  RMDir /r "$INSTDIR\bin"
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; An installed companion quits cleanly first (exit code 0, so its guard ends too).
  ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    DetailPrint "Asking a running ${PRODUCTNAME} to quit..."
    nsExec::ExecToLog '"$INSTDIR\${MAINBINARYNAME}.exe" --installer quit'
    Pop $0
  ${EndIf}
  !insertmacro MS_RemoveAppFolders
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; A companion of this product still running from elsewhere (the dev copy) quits too, so
  ; the installed one is the only one; then the PATH and Start with Windows.
  nsExec::ExecToLog '"$INSTDIR\${MAINBINARYNAME}.exe" --installer quit'
  Pop $0
  nsExec::ExecToLog '"$INSTDIR\${MAINBINARYNAME}.exe" --installer after-install'
  Pop $0
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ReadEnvStr $R0 MACHINE_SPIRIT_SETUP_RUNNING
  ${If} $R0 == "1"
    DetailPrint "Removing the old version for an upgrade: your data and start-up entry stay."
    StrCpy $UpdateMode 1
    StrCpy $DeleteAppDataCheckboxState 0
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    nsExec::ExecToLog '"$INSTDIR\${MAINBINARYNAME}.exe" --installer quit'
    Pop $R1
    ${If} $UpdateMode <> 1
      nsExec::ExecToLog '"$INSTDIR\${MAINBINARYNAME}.exe" --installer before-uninstall'
      Pop $R1
      ${If} $DeleteAppDataCheckboxState = 1
        DetailPrint "Deleting your personal data (memory, reminders, settings, models)..."
        nsExec::ExecToLog '"$INSTDIR\${MAINBINARYNAME}.exe" --installer delete-data'
        Pop $R1
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  !insertmacro MS_RemoveAppFolders
  RMDir "$INSTDIR"
!macroend
