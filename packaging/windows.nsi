Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "x64.nsh"

Name "Filepace"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\Filepace"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\FilepaceNative"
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

Function .onInit
    ${IfNot} ${RunningX64}
        SetErrorLevel 1
        Abort
    ${EndIf}
    ${IfNot} ${Silent}
        !insertmacro MUI_LANGDLL_DISPLAY
    ${EndIf}
FunctionEnd

Section "Filepace"
    SetShellVarContext current
    SetOutPath "$INSTDIR"
    File "/oname=filepace.exe" "${APP}"
    File "/oname=LICENSE.txt" "..\LICENSE"
    File "/oname=NOTICE.txt" "..\NOTICE"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\Filepace Native.lnk" "$INSTDIR\filepace.exe"
    SetRegView 64
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "Filepace Native"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\filepace.exe"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
    SetShellVarContext current
    Delete "$INSTDIR\filepace.exe"
    IfFileExists "$INSTDIR\filepace.exe" 0 +3
        SetErrorLevel 1
        Abort
    Delete "$INSTDIR\LICENSE.txt"
    Delete "$INSTDIR\NOTICE.txt"
    Delete "$SMPROGRAMS\Filepace Native.lnk"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    SetRegView 64
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
