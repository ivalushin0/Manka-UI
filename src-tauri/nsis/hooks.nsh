; MankaHubd - LocalSystem service that owns winws/winws2 and the Telegram proxy.
; Installer runs elevated (perMachine), so the SCM calls below need no extra UAC.
;
; `sc stop` is asynchronous: the service is still holding manka.exe while it
; terminates winws and the proxy. A fixed wait is used instead of parsing
; localized `sc query` output; TerminateProcess is immediate, but the service
; allows up to 4 s per child to release WinDivert.

!include LogicLib.nsh

; The running GUI can spot a stopped service and ask the SCM to start it again
; while the installer copies files. The marker makes any such start exit before
; it touches the binary; POSTINSTALL removes it. A stale marker expires after
; 15 minutes (see update_marker in crates/manka-hubd/src/main.rs).
!macro MANKA_UPDATE_MARKER_ON
  CreateDirectory "$INSTDIR\data"
  FileOpen $0 "$INSTDIR\data\hubd.update" w
  FileWrite $0 "installer"
  FileClose $0
!macroend

!macro MANKA_UPDATE_MARKER_OFF
  Delete "$INSTDIR\data\hubd.update"
!macroend

!macro MANKA_SERVICE_STOP
  ; Fresh installs and portable copies have no service: do not spend 10 s on
  ; an `sc stop` that is guaranteed to fail with 1060/1062.
  nsExec::ExecToStack 'sc.exe query MankaHubd'
  Pop $0
  Pop $1
  ${If} $0 == 0
    nsExec::ExecToLog 'sc.exe stop MankaHubd'
    Pop $0
    ; engine + proxy are terminated sequentially; each wait has a 4 s cap.
    Sleep 10000
  ${EndIf}
!macroend

!macro MANKA_SERVICE_DELETE
  nsExec::ExecToLog 'sc.exe delete MankaHubd'
  Pop $0
!macroend

!macro MANKA_SERVICE_CREATE
  ; Install the dedicated pure-Rust service executable alongside manka.exe.
  ; Tauri inlines hooks.nsh into target/<profile>/nsis/x64/installer.nsi, so
  ; resolve manka-hubd.exe relative to both the compiled .nsi directory and cwd,
  ; and fail the build if the binary was not staged (never ship silently without it).
  SetOutPath "$INSTDIR"
  !if /FileExists "${__FILEDIR__}\manka-hubd.exe"
    File "${__FILEDIR__}\manka-hubd.exe"
  !else if /FileExists "${__FILEDIR__}\..\..\manka-hubd.exe"
    File "${__FILEDIR__}\..\..\manka-hubd.exe"
  !else if /FileExists "${__FILEDIR__}\..\..\..\release\manka-hubd.exe"
    File "${__FILEDIR__}\..\..\..\release\manka-hubd.exe"
  !else if /FileExists "nsis\manka-hubd.exe"
    File "nsis\manka-hubd.exe"
  !else if /FileExists "src-tauri\nsis\manka-hubd.exe"
    File "src-tauri\nsis\manka-hubd.exe"
  !else
    !error "manka-hubd.exe not found for NSIS packaging (checked ${__FILEDIR__} and cwd)"
  !endif
  nsExec::ExecToLog 'sc.exe create MankaHubd binPath= "\"$INSTDIR\manka-hubd.exe\"" start= auto DisplayName= "Manka Hub"'
  Pop $0
  nsExec::ExecToLog 'sc.exe description MankaHubd "Manka bypass engine (winws/winws2) and Telegram proxy"'
  Pop $0
  ; A dead service must not leave the network without a bypass until reboot.
  nsExec::ExecToLog 'sc.exe failure MankaHubd reset= 86400 actions= restart/5000/restart/15000/restart/60000'
  Pop $0
  nsExec::ExecToLog 'sc.exe start MankaHubd'
  Pop $0
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro MANKA_UPDATE_MARKER_ON
  !insertmacro MANKA_SERVICE_STOP
  !insertmacro MANKA_SERVICE_DELETE
!macroend

!macro MANKA_DATA_ACL
  CreateDirectory "$INSTDIR\data"
  CreateDirectory "$INSTDIR\data\user"
  CreateDirectory "$INSTDIR\data\logs"
  CreateDirectory "$INSTDIR\data\results"
  ; Components, presets, kits and lists stay admin-only (they feed a SYSTEM
  ; service). Settings, hosts overrides, logs and results are user data.
  nsExec::ExecToLog 'icacls "$INSTDIR\data\user" /grant *S-1-5-32-545:(OI)(CI)M /T /C'
  Pop $0
  nsExec::ExecToLog 'icacls "$INSTDIR\data\logs" /grant *S-1-5-32-545:(OI)(CI)M /T /C'
  Pop $0
  nsExec::ExecToLog 'icacls "$INSTDIR\data\results" /grant *S-1-5-32-545:(OI)(CI)M /T /C'
  Pop $0
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro MANKA_UPDATE_MARKER_OFF
  !insertmacro MANKA_DATA_ACL
  !insertmacro MANKA_SERVICE_CREATE
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro MANKA_UPDATE_MARKER_ON
  !insertmacro MANKA_SERVICE_STOP
  !insertmacro MANKA_SERVICE_DELETE
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Delete "$INSTDIR\manka-hubd.exe"
  !insertmacro MANKA_UPDATE_MARKER_OFF
!macroend
