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
