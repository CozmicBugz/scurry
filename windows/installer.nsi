; Scurry for Windows - NSIS installer script
; Build:  makensis /DSTAGE=<app folder> /DVERSION=0.4.9 installer.nsi
; Per-user install (no admin rights needed): program folder, Start menu
; entry, uninstaller, Add/Remove Programs entry.

!ifndef VERSION
  !define VERSION "0.4.9"
!endif
!ifndef STAGE
  !error "Pass /DSTAGE=<folder holding scurry.exe and the GTK runtime>"
!endif

!include "MUI2.nsh"

Name "Scurry ${VERSION}"
OutFile "Scurry-${VERSION}-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Scurry"
InstallDirRegKey HKCU "Software\Scurry" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Scurry"
VIAddVersionKey "FileDescription" "Scurry - a small, keyboard-first file manager"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "GPL-3.0-or-later"

!define MUI_ICON "scurry.ico"
!define MUI_UNICON "scurry.ico"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\scurry.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Run Scurry"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Section "Scurry" SecMain
  SetOutPath "$INSTDIR"
  ; The whole staged tree: scurry.exe, the GTK runtime DLLs, lib\, share\.
  File /r "${STAGE}\*.*"

  WriteRegStr HKCU "Software\Scurry" "InstallDir" "$INSTDIR"

  ; Start menu entry
  CreateDirectory "$SMPROGRAMS\Scurry"
  CreateShortcut "$SMPROGRAMS\Scurry\Scurry.lnk" "$INSTDIR\scurry.exe" "" "$INSTDIR\scurry.exe" 0

  ; Uninstaller + Add/Remove Programs
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Scurry" "DisplayName" "Scurry"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Scurry" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Scurry" "Publisher" "The BugCore Project"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Scurry" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Scurry" "DisplayIcon" "$INSTDIR\scurry.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Scurry" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Scurry" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Scurry" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\Scurry\Scurry.lnk"
  RMDir "$SMPROGRAMS\Scurry"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Scurry"
  DeleteRegKey HKCU "Software\Scurry"
  RMDir /r "$INSTDIR"
SectionEnd
