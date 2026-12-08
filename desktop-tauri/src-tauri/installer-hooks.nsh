!include "FileFunc.nsh"
!include "LogicLib.nsh"

!macro NSIS_HOOK_PREINSTALL
  ClearErrors
  ${GetOptions} $CMDLINE "/NASDIAGPARENT=" $R0
  ${IfNot} ${Errors}
    System::Call 'kernel32::OpenProcess(i 0x00100000, i 0, i rR0) p.rR1'
    ${If} $R1 P<> 0
      System::Call 'kernel32::WaitForSingleObject(p rR1, i 30000) i.rR2'
      System::Call 'kernel32::CloseHandle(p rR1)'
      ${If} $R2 != 0
        MessageBox MB_ICONEXCLAMATION|MB_OK "旧版 Tauri 进程仍未退出，请退出后重试安装。" /SD IDOK
        SetErrorLevel 1
        Abort
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!define NASDIAG_TAURI_REG "Software\UGREEN\NasDiagTauri"
!define NASDIAG_TAURI_RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!define NASDIAG_TAURI_EXE "$INSTDIR\nasdiag-tauri.exe"

!macro NasDiagAddVerbs ROOT FILTER
  WriteRegStr HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Analyze" "" "用 NAS诊断助手 Tauri 分析"
  WriteRegStr HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Analyze" "MultiSelectModel" "Single"
  !if ${FILTER} == 1
  WriteRegStr HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Analyze" "AppliesTo" 'System.FileName:~>".tgz" OR System.FileName:~>".tar.gz" OR (System.FileName:~=".tgz" AND System.FileName:~>".temp")'
  !endif
  WriteRegStr HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Analyze\command" "" '$\"${NASDIAG_TAURI_EXE}$\" --shell-analyze $\"%1$\"'
  WriteRegStr HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Archive" "" "用 NAS诊断助手 Tauri 归档"
  WriteRegStr HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Archive" "MultiSelectModel" "Single"
  !if ${FILTER} == 1
  WriteRegStr HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Archive" "AppliesTo" 'System.FileName:~>".tgz" OR System.FileName:~>".tar.gz" OR (System.FileName:~=".tgz" AND System.FileName:~>".temp")'
  !endif
  WriteRegStr HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Archive\command" "" '$\"${NASDIAG_TAURI_EXE}$\" --shell-archive $\"%1$\"'
!macroend

!macro NasDiagRemoveVerbs ROOT
  ReadRegStr $R0 HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Analyze\command" ""
  StrCmp $R0 '$\"${NASDIAG_TAURI_EXE}$\" --shell-analyze $\"%1$\"' 0 +2
  DeleteRegKey HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Analyze"
  ReadRegStr $R0 HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Archive\command" ""
  StrCmp $R0 '$\"${NASDIAG_TAURI_EXE}$\" --shell-archive $\"%1$\"' 0 +2
  DeleteRegKey HKCU "Software\Classes\${ROOT}\shell\NasDiagTauri.Archive"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr HKCU "Software\Classes\nasdiag-tauri-report" "" "URL: NAS诊断助手 Tauri 报告"
  WriteRegStr HKCU "Software\Classes\nasdiag-tauri-report" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\nasdiag-tauri-report\shell\open\command" "" '$\"${NASDIAG_TAURI_EXE}$\" --open-report-folder $\"%1$\"'
  WriteRegStr HKCU "${NASDIAG_TAURI_REG}" "Executable" "${NASDIAG_TAURI_EXE}"
  !insertmacro NasDiagAddVerbs "Directory" 0
  !insertmacro NasDiagAddVerbs "AllFilesystemObjects" 1
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ReadRegStr $R0 HKCU "Software\Classes\nasdiag-tauri-report\shell\open\command" ""
  ${If} $R0 == '$\"${NASDIAG_TAURI_EXE}$\" --open-report-folder $\"%1$\"'
    DeleteRegKey HKCU "Software\Classes\nasdiag-tauri-report"
  ${EndIf}
  !insertmacro NasDiagRemoveVerbs "Directory"
  !insertmacro NasDiagRemoveVerbs "AllFilesystemObjects"
  ReadRegStr $R0 HKCU "${NASDIAG_TAURI_RUN}" "UGREEN-NasDiag-Tauri"
  StrCmp $R0 '$\"${NASDIAG_TAURI_EXE}$\" --silent' 0 +2
  DeleteRegValue HKCU "${NASDIAG_TAURI_RUN}" "UGREEN-NasDiag-Tauri"
  ReadRegStr $R0 HKCU "${NASDIAG_TAURI_REG}" "Executable"
  StrCmp $R0 "${NASDIAG_TAURI_EXE}" 0 +2
  DeleteRegValue HKCU "${NASDIAG_TAURI_REG}" "Executable"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend
