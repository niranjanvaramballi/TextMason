; TextMason — per-user Windows installer (built with makensis; no Wine needed).
; Usage: makensis -DVERSION=0.1.0 -DSRC=<dist/win-unpacked> -DOUT=<file.exe> installer.nsi
Unicode true
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "FileFunc.nsh"

!define APPNAME "TextMason"
!define EXE "TextMason.exe"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\TextMason"
Name "${APPNAME} ${VERSION}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\${APPNAME}"
InstallDirRegKey HKCU "Software\TextMason" "InstallDir"
RequestExecutionLevel user
BrandingText "${APPNAME} ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APPNAME}"
VIAddVersionKey "FileDescription" "${APPNAME} Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 TextMason contributors"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${LICENSEFILE}"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "TextMason (required)" SecMain
  SectionIn RO
  ; close a running instance politely
  nsExec::Exec 'taskkill /IM "${EXE}"'
  SetOutPath "$INSTDIR"
  File /r "${SRC}\*.*"
  WriteUninstaller "$INSTDIR\Uninstall TextMason.exe"
  WriteRegStr HKCU "Software\TextMason" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${APPNAME}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "TextMason contributors"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" '"$INSTDIR\Uninstall TextMason.exe"'
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" $0
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\App Paths\textmason.exe" "" "$INSTDIR\${EXE}"
  CreateDirectory "$SMPROGRAMS\${APPNAME}"
  CreateShortcut "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk" "$INSTDIR\${EXE}"
SectionEnd

Section "Desktop shortcut" SecDesktop
  CreateShortcut "$DESKTOP\${APPNAME}.lnk" "$INSTDIR\${EXE}"
SectionEnd

Section "Add 'Open with TextMason' to Explorer context menu" SecContext
  WriteRegStr HKCU "Software\Classes\*\shell\TextMason" "" "Open with TextMason"
  WriteRegStr HKCU "Software\Classes\*\shell\TextMason" "Icon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "Software\Classes\*\shell\TextMason\command" "" '"$INSTDIR\${EXE}" "%1"'
  WriteRegStr HKCU "Software\Classes\Directory\shell\TextMason" "" "Open Folder in TextMason"
  WriteRegStr HKCU "Software\Classes\Directory\shell\TextMason" "Icon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "Software\Classes\Directory\shell\TextMason\command" "" '"$INSTDIR\${EXE}" "%V"'
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\TextMason" "" "Open Folder in TextMason"
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\TextMason" "Icon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\TextMason\command" "" '"$INSTDIR\${EXE}" "%V"'
  WriteRegStr HKCU "Software\Classes\Applications\${EXE}\shell\open\command" "" '"$INSTDIR\${EXE}" "%1"'
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} "Application files."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "Create a desktop shortcut."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecContext} "Right-click any file or folder in File Explorer to open it in TextMason."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  nsExec::Exec 'taskkill /IM "${EXE}"'
  RMDir /r "$INSTDIR"
  Delete "$DESKTOP\${APPNAME}.lnk"
  RMDir /r "$SMPROGRAMS\${APPNAME}"
  DeleteRegKey HKCU "${UNINSTKEY}"
  DeleteRegKey HKCU "Software\TextMason"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\App Paths\textmason.exe"
  DeleteRegKey HKCU "Software\Classes\*\shell\TextMason"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\TextMason"
  DeleteRegKey HKCU "Software\Classes\Directory\Background\shell\TextMason"
  DeleteRegKey HKCU "Software\Classes\Applications\${EXE}"
SectionEnd
