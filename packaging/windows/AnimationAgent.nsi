Unicode True
RequestExecutionLevel user
!define MUI_ICON "${__FILEDIR__}\..\..\crates\app\assets\app.ico"
!define MUI_UNICON "${MUI_ICON}"
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AnimationAgent"
!if "${EDITION}" == "WithFFmpeg"
  !define FLAVOR "with FFmpeg"
!else if "${EDITION}" == "NoFFmpeg"
  !define FLAVOR "without FFmpeg"
!else
  !error "Unknown installer edition"
!endif
Name "AnimationAgent ${VERSION} (${FLAVOR})"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\AnimationAgent"
InstallDirRegKey HKCU "${UNKEY}" "InstallLocation"
SetCompressor /SOLID lzma
SetCompressorDictSize 32
ShowInstDetails show
ShowUninstDetails show
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${PAYLOAD}\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "AnimationAgent requires 64-bit Windows."
    Abort
  ${EndIf}
FunctionEnd

Section "AnimationAgent"
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File /r "${PAYLOAD}\*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  ; Test a complete local install without touching existing shell integration.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/NOINTEGRATION" $1
  IfErrors integrate done
integrate:
  CreateShortcut "$SMPROGRAMS\AnimationAgent.lnk" "$INSTDIR\animation-agent.exe"
  WriteRegStr HKCU "${UNKEY}" "DisplayName" "AnimationAgent (${FLAVOR})"
  WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "$INSTDIR\animation-agent.exe"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
done:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  ReadRegStr $0 HKCU "${UNKEY}" "InstallLocation"
  ${If} $0 == $INSTDIR
    Delete "$SMPROGRAMS\AnimationAgent.lnk"
    DeleteRegKey HKCU "${UNKEY}"
  ${EndIf}
  ; Delete only the enumerated package payload. Never recurse into user data.
  !include "${REMOVE_LIST}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
