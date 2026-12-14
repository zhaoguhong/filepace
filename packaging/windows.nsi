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
; Never kill a running file manager. The old updater starts setup just before exit.
Function CheckClosed
    IfFileExists "$0" 0 done
    StrCpy $1 40
    retry:
    System::Call 'kernel32::CreateFileW(w r0, i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r2'
    ${If} $2 P<> -1
        System::Call 'kernel32::CloseHandle(p r2)'
        Return
    ${EndIf}
    Sleep 250
    IntOp $1 $1 - 1
    IntCmp $1 0 busy retry retry
    busy:
    MessageBox MB_ICONSTOP "Please close Filepace and Filepace Native before upgrading." /SD IDOK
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
    ${EndIf}
    Call FindInstallation
!endif
    ${IfNot} ${Silent}
        !insertmacro MUI_LANGDLL_DISPLAY
    ${EndIf}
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
        Exec '"$INSTDIR\filepace.exe"'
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
