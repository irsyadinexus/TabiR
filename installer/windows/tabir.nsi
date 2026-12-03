; TabiR Windows installer.
;
; Build after staging dist/TabiR-x64:
;   ./scripts/build-windows-installer.sh
;
; The installer is per-machine: it requires elevation, installs under
; Program Files, and creates all-users Start Menu and optional desktop
; shortcuts.

Unicode true
ManifestDPIAware true
RequestExecutionLevel admin
SetCompressor /SOLID lzma
SetCompressorDictSize 64

!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!ifndef VERSION
  !define VERSION "0.1.1"
!endif

Var StartMenuFolder

!define STAGE "..\..\dist\TabiR-x64"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\TabiR"

Name "TabiR"
Caption "TabiR ${VERSION} Setup"
OutFile "..\..\dist\TabiR-x64-setup.exe"
InstallDir "$PROGRAMFILES64\TabiR"
InstallDirRegKey HKLM "Software\TabiR" "InstallDir"
BrandingText "TabiR ${VERSION}"
ShowInstDetails show
ShowUninstDetails show

!define MUI_ICON "..\..\assets\icon.ico"
!define MUI_UNICON "..\..\assets\icon.ico"
!define MUI_ABORTWARNING
!define MUI_STARTMENUPAGE_NODISABLE
!define MUI_STARTMENUPAGE_DEFAULTFOLDER "TabiR"
!define MUI_STARTMENUPAGE_REGISTRY_ROOT "HKLM"
!define MUI_STARTMENUPAGE_REGISTRY_KEY "Software\TabiR"
!define MUI_STARTMENUPAGE_REGISTRY_VALUENAME "StartMenuFolder"
!define MUI_FINISHPAGE_RUN "$INSTDIR\TabiR-x64.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Launch TabiR"
!define MUI_FINISHPAGE_LINK "TabiR on GitHub"
!define MUI_FINISHPAGE_LINK_LOCATION "https://github.com/irsyadinexus/TabiR"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1033 "ProductName" "TabiR"
VIAddVersionKey /LANG=1033 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "FileDescription" "TabiR terminal emulator installer"
VIAddVersionKey /LANG=1033 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "LegalCopyright" "MIT License"
VIAddVersionKey /LANG=1033 "CompanyName" "TabiR Contributors"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "..\..\LICENSE"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_STARTMENU Application $StartMenuFolder
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP|MB_OK "TabiR requires 64-bit Windows."
    Abort
  ${EndIf}
  SetShellVarContext all
  SetRegView 64
FunctionEnd

Function un.onInit
  SetShellVarContext all
  SetRegView 64
FunctionEnd

Section "TabiR Terminal (required)" SecMain
  SectionIn RO

  SetOutPath "$INSTDIR"
  File /r "${STAGE}\*.*"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  !insertmacro MUI_STARTMENU_WRITE_BEGIN Application
    CreateDirectory "$SMPROGRAMS\$StartMenuFolder"
    CreateShortCut "$SMPROGRAMS\$StartMenuFolder\TabiR.lnk" \
      "$INSTDIR\TabiR-x64.exe" "" "$INSTDIR\TabiR-x64.exe" 0 \
      SW_SHOWNORMAL "" "Open the TabiR terminal"
    CreateShortCut "$SMPROGRAMS\$StartMenuFolder\Uninstall TabiR.lnk" \
      "$INSTDIR\uninstall.exe" "" "$INSTDIR\uninstall.exe" 0 \
      SW_SHOWNORMAL "" "Uninstall TabiR"
  !insertmacro MUI_STARTMENU_WRITE_END

  WriteRegStr HKLM "Software\TabiR" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\TabiR" "Version" "${VERSION}"

  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayName" "TabiR"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "Publisher" "TabiR Contributors"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\TabiR-x64.exe,0"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKLM "${UNINSTALL_KEY}" "URLInfoAbout" "https://github.com/irsyadinexus/TabiR"
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoRepair" 1

  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "Desktop shortcut" SecDesktop
  CreateShortCut "$DESKTOP\TabiR.lnk" \
    "$INSTDIR\TabiR-x64.exe" "" "$INSTDIR\TabiR-x64.exe" 0 \
    SW_SHOWNORMAL "" "Open the TabiR terminal"
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} \
    "Install TabiR and its runtime assets in Program Files."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} \
    "Create a TabiR shortcut on the all-users desktop."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  SetShellVarContext all
  SetRegView 64

  !insertmacro MUI_STARTMENU_GETFOLDER Application $StartMenuFolder
  Delete "$SMPROGRAMS\$StartMenuFolder\TabiR.lnk"
  Delete "$SMPROGRAMS\$StartMenuFolder\Uninstall TabiR.lnk"
  RMDir "$SMPROGRAMS\$StartMenuFolder"

  Delete "$DESKTOP\TabiR.lnk"

  DeleteRegKey HKLM "${UNINSTALL_KEY}"
  DeleteRegKey HKLM "Software\TabiR"

  RMDir /r "$INSTDIR"
SectionEnd
