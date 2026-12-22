; Installer of Relay. Per user, no admin rights.  makensis /DVERSION=x installer\relay-native.nsi
; RELAY_TEST_INSTALL=1 leaves shortcuts and the registry alone (tests; give the folder with /D=).
Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!define NAME "Relay Native"
; what people see; the folder keeps the name it had as a preview
!define TITLE "Relay"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"
!define SRC "..\target\release"
Name "${TITLE}"
OutFile "..\target\release\Relay-Native_${VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\${NAME}"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "${TITLE}"
VIAddVersionKey FileDescription "${TITLE} setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey LegalCopyright ""
!define MUI_ICON "..\assets\icon\icon.ico"
!define MUI_UNICON "..\assets\icon\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${NAME}.exe"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; A file in use can't be overwritten but can be renamed: a running Relay keeps going with the old
; one, and the new one is used the next time it opens.
; Unpacked beside it first, so the name is missing for only an instant: a dock that looks up the
; icon in between would remember an empty one.
!macro Put FILE AS
  Delete "$INSTDIR\${AS}.old"
  ; several updates without closing Relay, or several of it open: that one is in use as well
  ${For} $9 2 9
    Delete "$INSTDIR\${AS}.old$9"
    ${If} ${FileExists} "$INSTDIR\${AS}.old"
    ${AndIfNot} ${FileExists} "$INSTDIR\${AS}.old$9"
      Rename "$INSTDIR\${AS}.old" "$INSTDIR\${AS}.old$9"
    ${EndIf}
  ${Next}
  File "/oname=${AS}.new" "${FILE}"
  Delete "$INSTDIR\${AS}"
  ${If} ${FileExists} "$INSTDIR\${AS}"
    Rename "$INSTDIR\${AS}" "$INSTDIR\${AS}.old"
  ${EndIf}
  Rename "$INSTDIR\${AS}.new" "$INSTDIR\${AS}"
!macroend

Section
  SetOutPath "$INSTDIR"
  !insertmacro Put "${SRC}\relay-native.exe" "${NAME}.exe"
  !insertmacro Put "..\conpty-bin\conpty.dll" "conpty.dll"
  !insertmacro Put "..\conpty-bin\OpenConsole.exe" "OpenConsole.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  ReadEnvStr $0 "RELAY_TEST_INSTALL"
  ${If} $0 == ""
    Delete "$SMPROGRAMS\${NAME}.lnk"
    ; the shortcuts of the Relay this one replaces; the app uninstalls that one once it is closed (takeover.rs)
    Delete "$SMPROGRAMS\Relay Session Manager.lnk"
    Delete "$DESKTOP\Relay Session Manager.lnk"
    CreateShortcut "$SMPROGRAMS\${TITLE}.lnk" "$INSTDIR\${NAME}.exe"
    CreateShortcut "$DESKTOP\${TITLE}.lnk" "$INSTDIR\${NAME}.exe"
    ; SHCNE_ASSOCCHANGED: icons and lists are looked up again
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x1000, p 0, p 0)'
    WriteRegStr HKCU "${KEY}" "DisplayName" "${TITLE}"
    WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\${NAME}.exe"
    WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegDWORD HKCU "${KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  ${EndIf}
  ; "Restart and update" (m_updater.rs, and the Relay before this one) wants Relay open again
  ; afterwards: wait for the closing one first, at most 20 seconds, or both would be open at once
  ${GetParameters} $1
  ClearErrors
  ${GetOptions} $1 "--force-run" $2
  ${IfNot} ${Errors}
    StrCpy $3 0
    ${Do}
      StrCpy $4 0
      Delete "$INSTDIR\${NAME}.exe.old"
      ${If} ${FileExists} "$INSTDIR\${NAME}.exe.old"
        StrCpy $4 1
      ${EndIf}
      ${If} $0 == ""
      ${AndIf} ${FileExists} "$LOCALAPPDATA\Relay Session Manager\Relay Session Manager.exe"
        ; a program that runs can't be opened for writing
        ClearErrors
        FileOpen $5 "$LOCALAPPDATA\Relay Session Manager\Relay Session Manager.exe" a
        ${If} ${Errors}
          StrCpy $4 1
        ${Else}
          FileClose $5
        ${EndIf}
      ${EndIf}
      ${If} $4 == 0
        ${ExitDo}
      ${EndIf}
      Sleep 500
      IntOp $3 $3 + 1
    ${LoopUntil} $3 >= 40
    SetOutPath "$PROFILE"
    Exec '"$INSTDIR\${NAME}.exe"'
  ${EndIf}
SectionEnd

; Settings and sessions (~/.relay-native, ~/.claude) stay.
Section "Uninstall"
  Delete "$INSTDIR\${NAME}.exe"
  ${If} ${FileExists} "$INSTDIR\${NAME}.exe"
    MessageBox MB_OK "Close ${TITLE} first, then uninstall again." /SD IDOK
    Abort
  ${EndIf}
  Delete "$INSTDIR\${NAME}.exe.old"
  Delete "$INSTDIR\${NAME}.exe.old?"
  Delete "$INSTDIR\conpty.dll"
  Delete "$INSTDIR\conpty.dll.old"
  Delete "$INSTDIR\conpty.dll.old?"
  Delete "$INSTDIR\OpenConsole.exe"
  Delete "$INSTDIR\OpenConsole.exe.old"
  Delete "$INSTDIR\OpenConsole.exe.old?"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  ReadEnvStr $0 "RELAY_TEST_INSTALL"
  ${If} $0 == ""
    Delete "$SMPROGRAMS\${TITLE}.lnk"
    Delete "$DESKTOP\${TITLE}.lnk"
    DeleteRegKey HKCU "${KEY}"
  ${EndIf}
SectionEnd
