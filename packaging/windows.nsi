Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

Name "Filepace"
OutFile "${OUTPUT}"
!define APPS "Software\Microsoft\Windows\CurrentVersion\Uninstall"
!ifdef STABLE
    InstallDir "$LOCALAPPDATA\Filepace"
    !define ENTRY "Filepace"
    !define UNINSTALL_KEY "${APPS}\Filepace"
    Var Preview
    Var RestartApp
!else
    InstallDir "$LOCALAPPDATA\Programs\Filepace"
    !define ENTRY "Filepace Native"
    !define UNINSTALL_KEY "${APPS}\FilepaceNative"
!endif
!define MUI_ICON "..\icons\icon.ico"
!define MUI_UNICON "..\icons\icon.ico"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

VIProductVersion "${NUMERIC}"
VIAddVersionKey /LANG=1033 "ProductName" "Filepace"
VIAddVersionKey /LANG=1033 "FileDescription" "Filepace Setup"
VIAddVersionKey /LANG=1033 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "LegalCopyright" "Filepace contributors"

!ifdef STABLE
; $0 is the registered Filepace executable. Never close a process by name.
; Keep $0 intact so CheckClosed can independently verify exclusive access.
Function RequestExit
    StrCpy $3 0
    StrCpy $8 0
    StrCpy $9 0
    next_window:
    System::Call 'user32::FindWindowExW(p 0, p r3, p 0, p 0) p.r3'
    StrCmp $3 0 legacy
    System::Call 'user32::IsWindowVisible(p r3) i.r4'
    StrCmp $4 0 next_window
    System::Call 'user32::GetWindow(p r3, i 4) p.r4' ; GW_OWNER
    StrCmp $4 0 +2
        Goto next_window
    System::Call 'user32::GetWindowThreadProcessId(p r3, *i .r4) i.r7'
    StrCmp $7 0 next_window
    System::Call 'kernel32::OpenProcess(i 0x1000, i 0, i r4) p.r5'
    StrCmp $5 0 next_window
    System::Call 'kernel32::QueryFullProcessImageNameW(p r5, i 0, w .r6, *i ${NSIS_MAX_STRLEN}) i.r7'
    System::Call 'kernel32::CloseHandle(p r5)'
    StrCmp $7 0 next_window
    StrCmp $6 $0 0 next_window
    ; New clients request a single application-wide quit, preserving all windows.
    StrCpy $6 "Local\Filepace.Upgrade.$4"
    System::Call 'kernel32::OpenEventW(i 2, i 0, w r6) p.r5'
    ${If} $5 P<> 0
        System::Call 'kernel32::SetEvent(p r5) i.r7'
        System::Call 'kernel32::CloseHandle(p r5)'
        StrCmp $7 0 done sent
    ${EndIf}
    ; Older builds only understand WM_CLOSE. Never discard a multi-window
    ; session by closing its windows one at a time.
    StrCmp $8 0 +2
        Return
    StrCpy $8 $3
    StrCpy $9 $4
    Goto next_window
    legacy:
    StrCmp $8 0 done
    System::Call 'user32::GetWindowThreadProcessId(p r8, *i .r4) i.r7'
    StrCmp $7 0 done
    StrCmp $4 $9 0 done
    System::Call 'user32::PostMessageW(p r8, i 0x0010, p 0, p 0) i.r7'
    StrCmp $7 0 done
    sent:
    ${IfNot} ${Silent}
        StrCpy $RestartApp 1
    ${EndIf}
    done:
FunctionEnd

LangString FileInUse ${LANG_ENGLISH} "Filepace is still in use. Finish file tasks and check for a terminal prompt. If needed, quit Filepace with Ctrl+Q, then retry."
LangString FileInUse ${LANG_SIMPCHINESE} "Filepace 仍在使用中。请先完成文件任务或处理终端退出提示。如有需要，请在 Filepace 中按 Ctrl+Q 退出，再点重试。"

LangString ConfirmUpdate ${LANG_ENGLISH} "Install Filepace ${VERSION} now? Setup will close Filepace and reopen it after updating."
LangString ConfirmUpdate ${LANG_SIMPCHINESE} "现在安装 Filepace ${VERSION} 吗？安装程序将关闭 Filepace，更新完成后自动重新打开。"
LangString RestartFailed ${LANG_ENGLISH} "Filepace was updated. Please open it from the Start menu."
LangString RestartFailed ${LANG_SIMPCHINESE} "更新已完成。请从开始菜单重新打开 Filepace。"

Function CheckClosed
    IfFileExists "$0" 0 done
    begin:
    StrCpy $1 40
    retry:
    System::Call 'kernel32::CreateFileW(w r0, i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r2'
    ${If} $2 P<> -1
        System::Call 'kernel32::CloseHandle(p r2)'
        Return
    ${EndIf}
    ; Allow an in-app updater to exit on its own. Request exit only once.
    ${If} $1 == 38
        Call RequestExit
    ${EndIf}
    Sleep 250
    IntOp $1 $1 - 1
    IntCmp $1 0 busy retry retry
    busy:
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(FileInUse)" /SD IDCANCEL IDRETRY begin
    SetErrorLevel 2
    Abort
    done:
FunctionEnd

Function FindInstallation
    ; Reuse Tauri's current-user registration and location, including custom installs.
    ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "UninstallString"
    ${If} $0 != ""
        ReadRegStr $1 HKCU "${UNINSTALL_KEY}" "DisplayName"
        StrCmp $1 "Filepace" 0 invalid
        StrCpy $1 $0 -1 1
        ${GetParent} "$1" $2
        StrCmp $0 '"$2\uninstall.exe"' 0 invalid
        ReadRegStr $1 HKCU "${UNINSTALL_KEY}" "InstallLocation"
        StrCmp $1 '"$2"' known
        StrCmp $1 "$2" 0 invalid
        known:
        StrCpy $INSTDIR "$2"
    ${Else}
        StrCpy $INSTDIR "$LOCALAPPDATA\Filepace"
        IfFileExists "$INSTDIR\filepace.exe" invalid
        IfFileExists "$INSTDIR\uninstall.exe" invalid
    ${EndIf}
    StrCpy $0 "$INSTDIR\filepace.exe"
    Call CheckClosed
    ; Only retire the RC at its known location, never run a command from HKCU.
    ReadRegStr $0 HKCU "${APPS}\FilepaceNative" "InstallLocation"
    ReadRegStr $1 HKCU "${APPS}\FilepaceNative" "UninstallString"
    ReadRegStr $2 HKCU "${APPS}\FilepaceNative" "DisplayName"
    ${If} $0 == "$LOCALAPPDATA\Programs\Filepace"
    ${AndIf} $1 == '"$0\uninstall.exe"'
    ${AndIf} $2 == "Filepace Native"
        StrCpy $Preview "$0"
        StrCpy $0 "$Preview\filepace.exe"
        Call CheckClosed
    ${EndIf}
    Return
    invalid:
    MessageBox MB_ICONSTOP "Cannot verify the existing Filepace installation. No files were replaced." /SD IDOK
    SetErrorLevel 3
    Abort
FunctionEnd
!endif

Function .onInit
    ${IfNot} ${RunningX64}
        SetErrorLevel 1
        Abort
    ${EndIf}
    SetShellVarContext current
    SetRegView 64
!ifdef STABLE
    ${GetParameters} $0
    ${GetOptions} "$0" "/UPDATE" $1
    ${IfNot} ${Errors}
        StrCpy $RestartApp 1
        ${IfNot} ${Silent}
            ; Get consent before FindInstallation can ask a running client to quit.
            MessageBox MB_OKCANCEL|MB_ICONINFORMATION|MB_SETFOREGROUND "$(ConfirmUpdate)" IDOK confirmed
            SetErrorLevel 1
            Abort
            confirmed:
            SetAutoClose true
        ${EndIf}
    ${EndIf}
!endif
    ${IfNot} ${Silent}
!ifdef STABLE
    ${AndIf} $RestartApp != 1
!endif
        !insertmacro MUI_LANGDLL_DISPLAY
    ${EndIf}
!ifdef STABLE
    Call FindInstallation
!endif
FunctionEnd

Section "Filepace"
    SetShellVarContext current
    SetOutPath "$INSTDIR"
    ; Extract completely before replacing the previous executable on the same volume.
    GetTempFileName $0 "$INSTDIR"
    File "/oname=$0" "${APP}"
    System::Call 'kernel32::MoveFileExW(w r0, w "$INSTDIR\filepace.exe", i 9) i.r1'
    ${If} $1 == 0
        Delete "$0"
        MessageBox MB_ICONSTOP "Unable to replace Filepace. Close the app and retry." /SD IDOK
        SetErrorLevel 4
        Abort
    ${EndIf}
    File "/oname=LICENSE.txt" "..\LICENSE"
    File "/oname=NOTICE.txt" "..\NOTICE"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\${ENTRY}.lnk" "$INSTDIR\filepace.exe"
    SetRegView 64
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${ENTRY}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\filepace.exe"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
!ifdef STABLE
    ${If} $Preview != ""
        ${If} $Preview != $INSTDIR
            Delete "$Preview\filepace.exe"
            IfFileExists "$Preview\filepace.exe" 0 +3
                SetErrorLevel 5
                Abort
            Delete "$Preview\LICENSE.txt"
            Delete "$Preview\NOTICE.txt"
            Delete "$Preview\uninstall.exe"
            RMDir "$Preview"
        ${EndIf}
        Delete "$SMPROGRAMS\Filepace Native.lnk"
        DeleteRegKey HKCU "${APPS}\FilepaceNative"
    ${EndIf}
    ${If} $RestartApp == 1
        ClearErrors
        Exec '"$INSTDIR\filepace.exe"'
        ${If} ${Errors}
            MessageBox MB_ICONEXCLAMATION|MB_SETFOREGROUND "$(RestartFailed)" /SD IDOK
            SetErrorLevel 6
        ${EndIf}
    ${EndIf}
!endif
SectionEnd

Section "Uninstall"
    SetShellVarContext current
    Delete "$INSTDIR\filepace.exe"
    IfFileExists "$INSTDIR\filepace.exe" 0 +3
        SetErrorLevel 1
        Abort
    Delete "$INSTDIR\LICENSE.txt"
    Delete "$INSTDIR\NOTICE.txt"
    Delete "$SMPROGRAMS\${ENTRY}.lnk"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    SetRegView 64
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
