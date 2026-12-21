Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"
!include "WordFunc.nsh"
!include "StrFunc.nsh"
${StrRep}

Name "TunnelDesk"
OutFile "${OUTPUT}"
Icon "..\icons\icon.ico"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "TunnelDesk"
VIAddVersionKey "FileDescription" "TunnelDesk CPUI (${ARCH})"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "TunnelDesk contributors"
BrandingText "TunnelDesk ${VERSION}   /   ${ARCH}"

; Smoke builds have separate files, shortcuts and registry. They never launch the client.
!ifdef TEST_ROOT
  InstallDir "${TEST_ROOT}\app"
  !define KEY "Software\TunnelDesk-Installer-Test-${TEST_ID}"
  !define MENU "${TEST_ROOT}\menu.lnk"
  !define DESK "${TEST_ROOT}\desktop.lnk"
!else
  InstallDir "$LOCALAPPDATA\TunnelDesk"
  !define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\TunnelDesk"
  !define MENU "$SMPROGRAMS\TunnelDesk.lnk"
  !define DESK "$DESKTOP\TunnelDesk.lnk"
!endif

Var Restart
Var Passive
Var Updating
Var Source
Var Destination

!define MUI_ICON "..\icons\icon.ico"
!define MUI_UNICON "..\icons\icon.ico"
!define MUI_ABORTWARNING
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenUpdating
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION Launch
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(DesktopLink)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopShortcut
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenUpdating
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

LangString DesktopLink ${LANG_ENGLISH} "Create a desktop shortcut"
LangString DesktopLink ${LANG_SIMPCHINESE} "创建桌面快捷方式"
LangString Busy ${LANG_ENGLISH} "Exit TunnelDesk (including its tray icon), then retry."
LangString Busy ${LANG_SIMPCHINESE} "请先退出 TunnelDesk（包括托盘中的程序），再重试。"
LangString Invalid ${LANG_ENGLISH} "This installer requires Windows ${ARCH}."
LangString Invalid ${LANG_SIMPCHINESE} "此安装包需要 Windows ${ARCH}。"
LangString Newer ${LANG_ENGLISH} "A newer version of TunnelDesk is already installed."
LangString Newer ${LANG_SIMPCHINESE} "已安装更高版本的 TunnelDesk。"
LangString Failed ${LANG_ENGLISH} "Unable to install TunnelDesk. Check disk space and permissions."
LangString Failed ${LANG_SIMPCHINESE} "安装失败，请检查可用磁盘空间和文件权限。"

Function .onInit
  SetShellVarContext current
  SetRegView 64
  !if "${ARCH}" == "arm64"
    ${IfNot} ${IsNativeARM64}
  !else
    ${IfNot} ${RunningX64}
  !endif
    MessageBox MB_ICONSTOP|MB_OK "$(Invalid)" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}

  ; Reuse the current user's Tauri installation, including a custom directory.
  ; Ignore /D and arbitrary command line paths during an automatic upgrade.
  !ifdef TEST_ROOT
    StrCpy $INSTDIR "${TEST_ROOT}\app"
  !else
    StrCpy $INSTDIR "$LOCALAPPDATA\TunnelDesk"
  !endif
  ReadRegStr $0 HKCU "${KEY}" "InstallLocation"
  ${StrRep} $0 "$0" '"' ""
  ReadRegStr $1 HKCU "${KEY}" "MainBinaryName"
  ${If} $1 == "tunneldesk.exe"
  ${AndIf} $0 != ""
  ${AndIf} ${FileExists} "$0\tunneldesk.exe"
    StrCpy $INSTDIR "$0"
    ReadRegStr $1 HKCU "${KEY}" "DisplayVersion"
    ${VersionCompare} "$1" "${VERSION}" $2
    ${If} $2 == 1
      MessageBox MB_ICONSTOP|MB_OK "$(Newer)" /SD IDOK
      SetErrorLevel 3
      Abort
    ${EndIf}
  ${EndIf}

  ${GetParameters} $0
  ClearErrors
  ${GetOptions} "$0" "/P" $1
  ${IfNot} ${Errors}
    StrCpy $Passive 1
    SetAutoClose true
  ${EndIf}
  ClearErrors
  ${GetOptions} "$0" "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $Updating 1
    StrCpy $Passive 1
    SetAutoClose true
  ${EndIf}
  ClearErrors
  ${GetOptions} "$0" "/R" $1
  ${IfNot} ${Errors}
    StrCpy $Restart 1
  ${EndIf}
  ClearErrors
FunctionEnd

Function SkipWhenUpdating
  ${If} $Passive == 1
    Abort
  ${EndIf}
FunctionEnd

Function Launch
  !ifndef TEST_ROOT
    ExecShell "open" "$INSTDIR\tunneldesk.exe"
  !endif
FunctionEnd

Function DesktopShortcut
  CreateShortcut "${DESK}" "$INSTDIR\tunneldesk.exe"
FunctionEnd

; Never kill a running client. Give the updater time to exit and release its file.
!macro WaitForExit
  StrCpy $1 60
  retry:
  IfFileExists "$INSTDIR\tunneldesk.exe" 0 ready
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\tunneldesk.exe", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r0'
  ${If} $0 P<> -1
    System::Call 'kernel32::CloseHandle(p r0)'
    Goto ready
  ${EndIf}
  IntOp $1 $1 - 1
  ${If} $1 > 0
    Sleep 250
    Goto retry
  ${EndIf}
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(Busy)" /SD IDCANCEL IDRETRY retry
  SetErrorLevel 4
  Abort
  ready:
!macroend

Section "TunnelDesk" Main
  !insertmacro WaitForExit
  ClearErrors
  SetOutPath "$INSTDIR"
  IfErrors failed
  GetTempFileName $Source "$INSTDIR"
  IfErrors failed
  File "/oname=$Source" "${EXE}"
  IfErrors failed
  GetTempFileName $Destination "$INSTDIR"
  IfErrors failed
  WriteUninstaller "$Destination"
  IfErrors failed
  ; Keep the old executable intact on a sharing violation or a failed extraction.
  System::Call 'kernel32::MoveFileExW(w "$Source", w "$INSTDIR\tunneldesk.exe", i 9) i.r0'
  StrCmp $0 0 failed
  System::Call 'kernel32::MoveFileExW(w "$Destination", w "$INSTDIR\uninstall.exe", i 9) i.r0'
  StrCmp $0 0 failed
  WriteRegStr HKCU "${KEY}" "DisplayName" "TunnelDesk"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "Publisher" "TunnelDesk contributors"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" '"$INSTDIR\tunneldesk.exe"'
  WriteRegStr HKCU "${KEY}" "InstallLocation" '"$INSTDIR"'
  WriteRegStr HKCU "${KEY}" "MainBinaryName" "tunneldesk.exe"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  IfErrors failed
  CreateShortcut "${MENU}" "$INSTDIR\tunneldesk.exe"
  IfFileExists "${DESK}" 0 +2
    Call DesktopShortcut
  ${If} $Restart == 1
  ${AndIf} $Updating == 1
    Sleep 1000
    Call Launch
  ${EndIf}
  Goto done
  failed:
    Delete "$Source"
    Delete "$Destination"
    MessageBox MB_ICONSTOP|MB_OK "$(Failed)" /SD IDOK
    SetErrorLevel 5
    Abort
  done:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  SetRegView 64
  !insertmacro WaitForExit
  ReadRegStr $0 HKCU "${KEY}" "InstallLocation"
  ${If} $0 == '"$INSTDIR"'
    !ifndef TEST_ROOT
      ; Remove only a login task that still targets this installation.
      System::Call 'kernel32::SetEnvironmentVariableW(w "TUNNELDESK_STARTUP_EXE", w "$INSTDIR\tunneldesk.exe")'
      nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "$$n = $\'TunnelDesk-$\' + [Security.Principal.WindowsIdentity]::GetCurrent().User.Value; $$t = Get-ScheduledTask -TaskName $$n -TaskPath $\'\$\' -ErrorAction SilentlyContinue; if ($$t.Description -eq $\'TunnelDesk login startup (com.tunneldesk.app)$\' -and $$t.Actions.Count -eq 1 -and $$t.Actions[0].Execute -eq $$env:TUNNELDESK_STARTUP_EXE) { Unregister-ScheduledTask -InputObject $$t -Confirm:$$false -ErrorAction Stop }"'
      Pop $0
      Pop $1
    !endif
    Delete "${MENU}"
    Delete "${DESK}"
    DeleteRegKey HKCU "${KEY}"
  ${EndIf}
  Delete "$INSTDIR\tunneldesk.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
