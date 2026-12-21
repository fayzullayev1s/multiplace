; Up to 0.5.0 the app was called MultiPlace and lived in a folder of its own, so this installer does
; not replace it: without this, both would stay in the Start Menu. Its uninstaller removes only the
; files it installed; clones and settings are data and stay, and this version takes them over when it starts.
!macro NSIS_HOOK_POSTINSTALL
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\MultiPlace" "UninstallString"
  StrCmp $0 "" earlier_name_done
  ; an update makes no shortcuts, and the old uninstaller takes the old ones away: whoever had one gets the new one
  ${If} ${FileExists} "$SMPROGRAMS\MultiPlace.lnk"
  ${AndIfNot} ${FileExists} "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
  ${EndIf}
  ${If} ${FileExists} "$DESKTOP\MultiPlace.lnk"
  ${AndIfNot} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
    CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
  ${EndIf}
  ; read again: the shortcut macro above overwrites $0
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\MultiPlace" "UninstallString"
  ExecWait '$0 /S'
  earlier_name_done:
!macroend
