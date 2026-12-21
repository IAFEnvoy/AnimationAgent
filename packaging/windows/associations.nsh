; One private ProgID per format. Never touch Explorer's UserChoice.
!ifndef AA_TEST_ROOT
  !define CLASSES "Software\Classes"
!else
  !define CLASSES "${AA_TEST_ROOT}\Classes"
!endif

!macro DropType EXT ID
  ReadRegStr $2 HKCU "${CLASSES}\${EXT}" ""
  ${If} $2 == "${ID}"
    DeleteRegValue HKCU "${CLASSES}\${EXT}" ""
  ${EndIf}
  DeleteRegValue HKCU "${CLASSES}\${EXT}\OpenWithProgids" "${ID}"
  DeleteRegKey /ifempty HKCU "${CLASSES}\${EXT}\OpenWithProgids"
  DeleteRegKey /ifempty HKCU "${CLASSES}\${EXT}"
  DeleteRegKey HKCU "${CLASSES}\${ID}"
!macroend

!macro Associate SECTION EXT ID NAME EXE MODE
  ${If} ${SectionIsSelected} ${SECTION}
    WriteRegDWORD HKCU "${UNKEY}" "Associate${EXT}" 1
    WriteRegStr HKCU "${CLASSES}\${ID}" "" "${NAME}"
    WriteRegStr HKCU "${CLASSES}\${ID}\DefaultIcon" "" '"$INSTDIR\${EXE}",0'
    WriteRegStr HKCU "${CLASSES}\${ID}\shell\open\command" "" '"$INSTDIR\${EXE}" ${MODE} "%1"'
    WriteRegStr HKCU "${CLASSES}\${EXT}\OpenWithProgids" "${ID}" ""
    !if "${EXT}" != ".anime"
      !ifdef AA_TEST_ROOT
        ReadRegStr $2 HKCU "${CLASSES}\${EXT}" ""
      !else
        ReadRegStr $2 HKCR "${EXT}" ""
      !endif
      ${If} $2 == ""
        WriteRegStr HKCU "${CLASSES}\${EXT}" "" "${ID}"
      ${EndIf}
    !endif
  ${Else}
    WriteRegDWORD HKCU "${UNKEY}" "Associate${EXT}" 0
    !insertmacro DropType "${EXT}" "${ID}"
  ${EndIf}
!macroend

!macro RestoreChoice SECTION EXT
  ClearErrors
  ReadRegDWORD $2 HKCU "${UNKEY}" "Associate${EXT}"
  ${IfNot} ${Errors}
    ${If} $2 == 1
      !insertmacro SelectSection ${SECTION}
    ${Else}
      !insertmacro UnselectSection ${SECTION}
    ${EndIf}
  ${EndIf}
!macroend

!macro RefreshTypes
  !ifndef AA_TEST_ROOT
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  !endif
!macroend

!macro ApplyAssociations
  !insertmacro Associate ${SecProject} .aaproj AnimationAgent.Project "$(ProjectType)" animation-agent.exe desktop
  !insertmacro Associate ${SecPack} .aapack AnimationAgent.Package "$(PackType)" animation-agent.exe desktop
  !insertmacro Associate ${SecScript} .aascript AnimationAgent.Screenplay "$(ScriptType)" aa_screenplay.exe --open
  !insertmacro Associate ${SecLegacy} .anime AnimationAgent.Legacy "$(LegacyType)" animation-agent.exe desktop
  !insertmacro RefreshTypes
!macroend

!macro RemoveAssociations
  !insertmacro DropType .aaproj AnimationAgent.Project
  !insertmacro DropType .aapack AnimationAgent.Package
  !insertmacro DropType .aascript AnimationAgent.Screenplay
  !insertmacro DropType .anime AnimationAgent.Legacy
  !insertmacro RefreshTypes
!macroend
