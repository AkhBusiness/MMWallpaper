!include "${TAURIDIR}\..\common\installer\shortcuts.nsh"

!macro NSIS_HOOK_PREINSTALL
  !insertmacro PMM_REMEMBER_SHORTCUTS 0
!macroend

!macro NSIS_HOOK_PREFINISHPAGE
  !insertmacro PMM_SHORTCUTS_PAGE
!macroend

; "Start MMWallpaper with Windows" writes this line. An update keeps it, removing the app takes it away.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  ${EndIf}
!macroend
