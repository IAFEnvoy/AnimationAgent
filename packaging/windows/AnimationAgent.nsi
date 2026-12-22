Unicode True
RequestExecutionLevel user
!define MUI_ICON "${__FILEDIR__}\..\..\crates\app\assets\app.ico"
!define MUI_UNICON "${MUI_ICON}"
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"
!include "Sections.nsh"
!include "${__FILEDIR__}\associations.nsh"
!ifdef AA_TEST_ROOT
!define UNKEY "${AA_TEST_ROOT}\Install"
!else
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AnimationAgent"
!endif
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
!define MUI_COMPONENTSPAGE_NODESC
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

LangString AssocGroup ${LANG_SIMPCHINESE} "文件关联（保留已有默认应用）"
LangString ProjectType ${LANG_SIMPCHINESE} "AnimationAgent 动画工程"
LangString PackType ${LANG_SIMPCHINESE} "AnimationAgent 分享包"
LangString ScriptType ${LANG_SIMPCHINESE} "AnimationAgent 剧本设计稿"
LangString OpenOnly ${LANG_SIMPCHINESE} "仅添加到打开方式"
LangString OpenOnly ${LANG_ENGLISH} "Open with only"
LangString LegacyType ${LANG_SIMPCHINESE} "FAA工程文件"
LangString AssocGroup ${LANG_ENGLISH} "File associations (keep current defaults)"
LangString ProjectType ${LANG_ENGLISH} "AnimationAgent Project"
LangString PackType ${LANG_ENGLISH} "AnimationAgent Share Package"
LangString ScriptType ${LANG_ENGLISH} "AnimationAgent Screenplay"
LangString LegacyType ${LANG_ENGLISH} "FAA Project File"

Section "AnimationAgent"
  SectionIn RO
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File /r "${PAYLOAD}\*"
  ; Retire the former editor module on upgrade.
  Delete "$INSTDIR\aa_editor.dll"
  ReadRegStr $0 HKCU "${UNKEY}" "InstallLocation"
  ${If} $0 == $INSTDIR
    InitPluginsDir
    File /oname=$PLUGINSDIR\retire.ps1 "${__FILEDIR__}\retire.ps1"
    File /oname=$PLUGINSDIR\retired.csv "${__FILEDIR__}\retired.csv"
    nsExec::ExecToLog /TIMEOUT=15000 '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -File "$PLUGINSDIR\retire.ps1" -InstallDir "$INSTDIR"'
    Pop $1
    ${If} $1 != 0
      DetailPrint "Legacy files retained (cleanup unavailable: $1)"
    ${EndIf}
    Delete "$INSTDIR\aa_screenplay.exe"
    Delete "$INSTDIR\aa_infer.exe"
  ${EndIf}
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  ; Test a complete local install without touching existing shell integration.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/NOINTEGRATION" $1
  IfErrors integrate done
integrate:
  !ifndef AA_TEST_ROOT
  CreateShortcut "$SMPROGRAMS\AnimationAgent Script.lnk" "$INSTDIR\screenplay.exe"
  CreateShortcut "$SMPROGRAMS\AnimationAgent.lnk" "$INSTDIR\animation-agent.exe"
  !endif
  WriteRegStr HKCU "${UNKEY}" "DisplayName" "AnimationAgent (${FLAVOR})"
  WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "$INSTDIR\animation-agent.exe"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
done:
SectionEnd

SectionGroup "$(AssocGroup)"
  Section "$(ProjectType) (.aaproj)" SecProject
  SectionEnd
  Section "$(PackType) (.aapack)" SecPack
  SectionEnd
  Section "$(ScriptType) (.aascript)" SecScript
  SectionEnd
  Section /o "$(LegacyType) (.anime) · $(OpenOnly)" SecLegacy
  SectionEnd
SectionGroupEnd

Section -RegisterFiles
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/NOINTEGRATION" $1
  IfErrors +2
  Goto skipFiles
  !insertmacro ApplyAssociations
skipFiles:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  ReadRegStr $0 HKCU "${UNKEY}" "InstallLocation"
  ${If} $0 == $INSTDIR
  !ifndef AA_TEST_ROOT
    Delete "$SMPROGRAMS\AnimationAgent Script.lnk"
    Delete "$SMPROGRAMS\AnimationAgent.lnk"
  !endif
    !insertmacro RemoveAssociations
    DeleteRegKey HKCU "${UNKEY}"
  ${EndIf}
  ; Delete only the enumerated package payload. Never recurse into user data.
  !include "${REMOVE_LIST}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "AnimationAgent requires 64-bit Windows."
    Abort
  ${EndIf}
  !insertmacro RestoreChoice ${SecProject} .aaproj
  !insertmacro RestoreChoice ${SecPack} .aapack
  !insertmacro RestoreChoice ${SecScript} .aascript
  !insertmacro RestoreChoice ${SecLegacy} .anime
FunctionEnd
