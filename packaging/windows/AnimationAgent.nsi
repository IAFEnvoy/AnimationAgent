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
!if "${EDITION}" == "Full"
  !define FLAVOR "Full"
!else if "${EDITION}" == "Lite"
  !define FLAVOR "Lite"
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
!define MUI_UNCOMPONENTSPAGE_NODESC
!insertmacro MUI_UNPAGE_COMPONENTS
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

LangString KeepData ${LANG_SIMPCHINESE} "卸载程序，保留工程、素材库、恢复点和个人数据"
LangString KeepData ${LANG_ENGLISH} "Remove application; keep projects, libraries and personal data"
LangString ClearCache ${LANG_SIMPCHINESE} "同时清理视频代理与预览缓存"
LangString ClearCache ${LANG_ENGLISH} "Also clear video proxy and preview caches"
LangString ResetLayout ${LANG_SIMPCHINESE} "同时重置工作区布局"
LangString ResetLayout ${LANG_ENGLISH} "Also reset workspace layouts"
!define PS64 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
!ifdef AA_TEST_ROOT
  !define PROFILE_ROOT "$INSTDIR\test-profile"
!else
  !define PROFILE_ROOT "$LOCALAPPDATA\AnimationAgent"
!endif
!macro Cleanup MODE ROOT EXTRA
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  SetOverwrite on
  File /oname=cleanup.ps1 "${__FILEDIR__}\cleanup.ps1"
  nsExec::ExecToStack /TIMEOUT=30000 '"${PS64}" -NoProfile -NonInteractive -File "$PLUGINSDIR\cleanup.ps1" -Root "${ROOT}" -Mode ${MODE} ${EXTRA}'
  Pop $1
  Pop $2
  ${If} $1 != 0
    DetailPrint "Cleanup incomplete (${MODE}): $1 $2"
  ${EndIf}
!macroend

!macro CheckIdle FILE
  ${If} ${FileExists} "$INSTDIR\${FILE}"
    StrCpy $4 "$INSTDIR\${FILE}"
    ; OPEN_EXISTING, no sharing. Do not truncate files or stop running editors.
    System::Call 'kernel32::CreateFileW(w r4, i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r5'
    ${If} $5 == -1
      MessageBox MB_ICONSTOP "无法更新 $4。请关闭动画编辑器、剧本工作台及相关任务后重试。$\r$\nClose running applications and check permissions." /SD IDOK
      SetErrorLevel 3
      Abort
    ${EndIf}
    System::Call 'kernel32::CloseHandle(p r5)'
  ${EndIf}
!macroend

!macro CheckApplications
  !insertmacro CheckIdle animation-agent.exe
  !insertmacro CheckIdle screenplay.exe
  !insertmacro CheckIdle infer.exe
  !insertmacro CheckIdle aa_audio.dll
  !insertmacro CheckIdle aa_import.dll
  !insertmacro CheckIdle aa_agent.dll
  !insertmacro CheckIdle aa_typography.dll
  !insertmacro CheckIdle aa_project.dll
  !insertmacro CheckIdle onnxruntime.dll
  !insertmacro CheckIdle tools\ffmpeg.exe
!macroend

Section "AnimationAgent"
  SectionIn RO
  SetShellVarContext current
  !insertmacro CheckApplications
  SetOutPath "$INSTDIR"
  SetOverwrite on
  !ifdef AA_PROJECT_HASH
    File /r /x examples "${PAYLOAD}\*"
    SetOutPath "$INSTDIR\examples"
    SetOverwrite off
    File "${PAYLOAD}\examples\stage.aaproj"
    File "${PAYLOAD}\examples\chimes.wav"
    SetOverwrite on
    SetOutPath "$INSTDIR"
  !else
    File /r "${PAYLOAD}\*"
  !endif
  ; Retire the former editor module on upgrade.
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
    Delete "$INSTDIR\aa_editor.dll"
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
  WriteRegStr HKCU "${UNKEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegStr HKCU "${UNKEY}" "Edition" "${EDITION}"
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
done:
SectionEnd

LangString DesktopGroup ${LANG_SIMPCHINESE} "创建桌面快捷方式"
LangString DesktopGroup ${LANG_ENGLISH} "Create desktop shortcuts"
!ifdef AA_TEST_ROOT
  !define LINKDIR "$INSTDIR\test-desktop"
!else
  !define LINKDIR "$DESKTOP"
!endif
SectionGroup "$(DesktopGroup)"
  Section "AnimationAgent" SecDesktop
  SectionEnd
  Section /o "AnimationAgent Script" SecScriptDesktop
  SectionEnd
SectionGroupEnd

!macro ReadDesktopChoice SECTION VALUE OPTION
  ClearErrors
  ${GetOptions} $0 "/${OPTION}=" $1
  ${If} ${Errors}
    ClearErrors
    ReadRegDWORD $1 HKCU "${UNKEY}" "${VALUE}"
  ${EndIf}
  ${IfNot} ${Errors}
    ${If} $1 == 1
      !insertmacro SelectSection ${SECTION}
    ${ElseIf} $1 == 0
      !insertmacro UnselectSection ${SECTION}
    ${EndIf}
  ${EndIf}
!macroend

!macro RemoveDesktopLink VALUE NAME
  ReadRegDWORD $2 HKCU "${UNKEY}" "${VALUE}"
  ${If} $2 == 1
    Delete "${LINKDIR}\${NAME}.lnk"
  ${EndIf}
!macroend

!macro ApplyDesktopLink SECTION VALUE NAME EXE
  ${If} ${SectionIsSelected} ${SECTION}
    ClearErrors
    CreateShortcut "${LINKDIR}\${NAME}.lnk" "$INSTDIR\${EXE}"
    ${If} ${Errors}
      DetailPrint "Failed to create ${NAME} desktop shortcut"
    ${Else}
      WriteRegDWORD HKCU "${UNKEY}" "${VALUE}" 1
    ${EndIf}
  ${Else}
    !insertmacro RemoveDesktopLink ${VALUE} "${NAME}"
    WriteRegDWORD HKCU "${UNKEY}" "${VALUE}" 0
  ${EndIf}
!macroend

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
  SetOutPath "$INSTDIR"
  !ifdef AA_TEST_ROOT
    CreateDirectory "${LINKDIR}"
  !endif
  !insertmacro ApplyDesktopLink ${SecDesktop} DesktopEditor "AnimationAgent" animation-agent.exe
  !insertmacro ApplyDesktopLink ${SecScriptDesktop} DesktopScript "AnimationAgent Script" screenplay.exe
  !insertmacro ApplyAssociations
skipFiles:
SectionEnd

Section "un.$(KeepData)"
  SectionIn RO
  !insertmacro CheckApplications
  !ifdef AA_PROJECT_HASH
    !insertmacro Cleanup Examples "$INSTDIR\examples" "-ProjectHash ${AA_PROJECT_HASH} -AudioHash ${AA_AUDIO_HASH}"
  !endif
  SetShellVarContext current
  ReadRegStr $0 HKCU "${UNKEY}" "InstallLocation"
  ${If} $0 == $INSTDIR
  !ifndef AA_TEST_ROOT
    Delete "$SMPROGRAMS\AnimationAgent Script.lnk"
    Delete "$SMPROGRAMS\AnimationAgent.lnk"
  !endif
    !insertmacro RemoveDesktopLink DesktopEditor "AnimationAgent"
    !insertmacro RemoveDesktopLink DesktopScript "AnimationAgent Script"
    !insertmacro RemoveAssociations
    DeleteRegKey HKCU "${UNKEY}"
  ${EndIf}
  ; Delete only the enumerated package payload. Never recurse into user data.
  !include "${REMOVE_LIST}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd

Section /o "un.$(ClearCache)" unCache
  !insertmacro Cleanup Cache "${PROFILE_ROOT}" ""
SectionEnd
Section /o "un.$(ResetLayout)" unLayout
  !insertmacro Cleanup Layout "${PROFILE_ROOT}" ""
SectionEnd

Function un.onInit
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/CLEARCACHE" $1
  ${IfNot} ${Errors}
    !insertmacro SelectSection ${unCache}
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/RESETLAYOUT" $1
  ${IfNot} ${Errors}
    !insertmacro SelectSection ${unLayout}
  ${EndIf}
FunctionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "AnimationAgent requires 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
    IfFileExists "$WINDIR\Sysnative\vcruntime140.dll" 0 runtimeMissing
    IfFileExists "$WINDIR\Sysnative\vcruntime140_1.dll" 0 runtimeMissing
    IfFileExists "$WINDIR\Sysnative\msvcp140.dll" 0 runtimeMissing
    IfFileExists "$WINDIR\Sysnative\msvcp140_1.dll" runtimeReady runtimeMissing
runtimeMissing:
    MessageBox MB_ICONSTOP "请先安装或修复 Microsoft Visual C++ 2015–2022 Redistributable (x64)。$\r$\nMicrosoft Visual C++ x64 runtime required." /SD IDOK
    SetErrorLevel 2
    Abort
runtimeReady:
  ${GetParameters} $0
  !insertmacro ReadDesktopChoice ${SecDesktop} DesktopEditor DESKTOP
  !insertmacro ReadDesktopChoice ${SecScriptDesktop} DesktopScript SCRIPTDESKTOP
  !insertmacro RestoreChoice ${SecProject} .aaproj
  !insertmacro RestoreChoice ${SecPack} .aapack
  !insertmacro RestoreChoice ${SecScript} .aascript
  !insertmacro RestoreChoice ${SecLegacy} .anime
FunctionEnd
