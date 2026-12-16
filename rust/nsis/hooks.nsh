; Relay moved from Electron to Rust. Installing the Rust version removes the Electron one first
; (its per-user install in %LOCALAPPDATA%\Programs), keeping everything the user made: settings,
; sessions and projects live in ~/.relay-session-manager, which neither uninstaller touches.
; RELAY_OLD_INSTALL_DIR overrides the folder (tests).
!macro NSIS_HOOK_PREINSTALL
  ReadEnvStr $R0 "RELAY_OLD_INSTALL_DIR"
  ${If} $R0 == ""
    StrCpy $R0 "$LOCALAPPDATA\Programs\Relay Session Manager"
  ${EndIf}
  ${If} ${FileExists} "$R0\Uninstall Relay Session Manager.exe"
    DetailPrint "Removing the previous Relay (Electron)..."
    ; the old app may still be closing after handing over to this installer
    ; (only processes started from that folder: matched by full path, never by name)
    nsExec::Exec `powershell -NoProfile -NonInteractive -Command "Get-Process | Where-Object { $$_.Path -eq '$R0\Relay Session Manager.exe' } | Stop-Process -Force"`
    Sleep 800
    ; _?= runs the uninstaller in place, so ExecWait really waits for it
    ExecWait '"$R0\Uninstall Relay Session Manager.exe" /S _?=$R0'
    Delete "$R0\Uninstall Relay Session Manager.exe"
    RMDir /r "$R0"
    ; its shortcuts have this app's name; this installer makes new ones after this point
    ReadEnvStr $R1 "RELAY_OLD_INSTALL_DIR"
    ${If} $R1 == ""
      Delete "$SMPROGRAMS\Relay Session Manager.lnk"
      Delete "$DESKTOP\Relay Session Manager.lnk"
    ${EndIf}
  ${EndIf}
!macroend
