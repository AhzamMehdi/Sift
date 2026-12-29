; Installer hooks, inserted by Tauri's NSIS template
; (bundle > windows > nsis > installerHooks in tauri.conf.json).
;
; Adds "Scan with Sift" to File Explorer's right-click menu for folders, the empty space
; inside a folder, and drives. On Windows 11 it is under "Show more options". The menu
; starts Sift with `--scan <folder>` (src/launch.rs). SHCTX is HKCU for the default
; per-user install.

!macro SIFT_SCAN_VERB CLASS ARG
  WriteRegStr SHCTX "Software\Classes\${CLASS}\shell\Sift" "" "Scan with Sift"
  WriteRegStr SHCTX "Software\Classes\${CLASS}\shell\Sift" "Icon" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
  WriteRegStr SHCTX "Software\Classes\${CLASS}\shell\Sift\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" --scan $\"${ARG}$\""
!macroend

; Closes an open Sift. Sift runs as administrator and this installer doesn't, so it can't end
; Sift itself: it asks, through an event Sift listens to (src/closing.rs), and waits for Sift
; to exit. Sift 0.2.0 and earlier don't listen, and Sift stays open while it is changing
; something: then the user is asked to exit it. Open means the window of Tauri's
; single-instance plugin exists; any program may look for that.
;
; UNATTENDED is 1 when there is nobody to ask. SIFT_ID is the identifier in tauri.conf.json;
; the template defines its own copy only after including this file.
!ifndef SIFT_ID
  !define SIFT_ID "com.projectvorp.sift"
!endif

!macro SIFT_CLOSE UNATTENDED
  Push $0
  Push $1
  Push $2
  ${Do}
    System::Call 'user32::FindWindowW(w "${SIFT_ID}-sic", w "${SIFT_ID}-siw") p .r0'
    ${If} $0 P= 0
      ${ExitDo}
    ${EndIf}

    ; EVENT_MODIFY_STATE
    System::Call 'kernel32::OpenEventW(i 0x0002, i 0, w "Local\${SIFT_ID}-close") p .r1'
    ${If} $1 P<> 0
      ${IfNot} ${Silent}
      ${AndIf} ${UNATTENDED} <> 1
        ${If} ${Cmd} `MessageBox MB_OKCANCEL|MB_ICONINFORMATION "Sift is open. Setup needs to close it to continue.$\n$\nIf a scan is running, it stops." IDCANCEL`
          System::Call 'kernel32::CloseHandle(p r1)'
          Abort
        ${EndIf}
      ${EndIf}
      ; SYNCHRONIZE: to wait until the program has ended and its file can be replaced.
      System::Call 'user32::GetWindowThreadProcessId(p r0, *i .r2)'
      System::Call 'kernel32::OpenProcess(i 0x00100000, i 0, i r2) p .r2'
      System::Call 'kernel32::SetEvent(p r1)'
      System::Call 'kernel32::CloseHandle(p r1)'
      ${If} $2 P<> 0
        System::Call 'kernel32::WaitForSingleObject(p r2, i 10000)'
        System::Call 'kernel32::CloseHandle(p r2)'
      ${Else}
        Sleep 3000
      ${EndIf}
      System::Call 'user32::FindWindowW(w "${SIFT_ID}-sic", w "${SIFT_ID}-siw") p .r0'
      ${If} $0 P= 0
        ${ExitDo}
      ${EndIf}
    ${EndIf}

    ; Nobody to ask: Tauri's own check, which comes next, stops the installer.
    ${If} ${Silent}
    ${OrIf} ${UNATTENDED} = 1
      ${ExitDo}
    ${EndIf}
    ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Sift is still open, and Setup can't close it.$\n$\nIn Sift, wait for any change to finish and choose File > Exit. Or right-click its icon next to the clock and choose Exit Sift. Then choose Retry." IDCANCEL`
      Abort
    ${EndIf}
  ${Loop}
  Pop $2
  Pop $1
  Pop $0
!macroend

; When leaving the Welcome page (shown only when there is somebody to ask), because the next one may run the installed version's
; uninstaller, which can't close Sift either. This applies to the first page the template
; adds after including this file.
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE SiftClose
Function SiftClose
  !insertmacro SIFT_CLOSE 0
FunctionEnd

; Again just before copying files: Sift may have been opened since, and silent installs have
; no Welcome page.
!macro NSIS_HOOK_PREINSTALL
  !insertmacro SIFT_CLOSE $PassiveMode
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro SIFT_CLOSE $PassiveMode
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro SIFT_SCAN_VERB "Directory" "%1"
  !insertmacro SIFT_SCAN_VERB "Directory\Background" "%V"
  !insertmacro SIFT_SCAN_VERB "Drive" "%1"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; An update runs the old uninstaller with /UPDATE: keep the menu then.
  ${If} $UpdateMode <> 1
    DeleteRegKey SHCTX "Software\Classes\Directory\shell\Sift"
    DeleteRegKey SHCTX "Software\Classes\Directory\Background\shell\Sift"
    DeleteRegKey SHCTX "Software\Classes\Drive\shell\Sift"
  ${EndIf}
!macroend
