; installer-hooks.nsi
; PATH registration is conditional (only when no system codemie exists) and is
; handled by the Tauri app itself on first launch (pathman::inject_bundled_bin_path),
; not by the installer. Uninstall must still remove that entry if it was added,
; otherwise it survives reinstalls and future uninstalls indefinitely.

!macro NSIS_HOOK_POSTINSTALL
  ; PATH registration removed — the app decides at runtime whether to persist it.
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Remove our entry from the user PATH via PowerShell (available on all supported Windows; an NSIS
  ; string would cut a long PATH). The value is read unexpanded and written back with its type, so
  ; %USERPROFILE% entries stay as they are, and only when our entry is in it. The folder goes over
  ; in the environment: a quote in the user's name can't end the script's string. Setting a user
  ; variable to nothing tells running programs that the environment changed. An in-place update
  ; keeps the entry.
  ${If} $UpdateMode <> 1
  System::Call 'kernel32::SetEnvironmentVariable(t "CODEMIE_CONNECT_BIN", t "$INSTDIR\bin")'
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -Command "\
    $$k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $$true); \
    $$p = [string]$$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames'); \
    $$n = @($$p.Split(';') | Where-Object { $$_.TrimEnd('\') -ne $$env:CODEMIE_CONNECT_BIN }) -join ';'; \
    if ($$n -ne $$p) { \
      $$k.SetValue('Path', $$n, $$k.GetValueKind('Path')); \
      [Environment]::SetEnvironmentVariable('CODEMIE_CONNECT_BIN', $$null, 'User') \
    }"`
  Pop $0
  ${EndIf}
  ; Node and the CLI the app downloaded on first launch. Per-user, no admin.
  ; The user's own CodeMie config folder is not touched.
  ; Keep it on an in-place update: the download is ~200 MB.
  ; cmd rmdir, not NSIS RMDir /r: that prints all ~14k files to the details
  ; list and the uninstaller looks hung (users kill it mid-delete).
  StrCmp $UpdateMode 1 +3
  nsExec::Exec 'cmd.exe /d /c rmdir /s /q "$LOCALAPPDATA\CodeMie\runtime"'
  Pop $0
!macroend
