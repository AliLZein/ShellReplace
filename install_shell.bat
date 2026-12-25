@echo off
:: Makes this app the Windows shell, for your user account only
if not exist "%~dp0target\release\topbar.exe" (
    echo Build first: cargo build --release -p topbar
    pause
    exit /b 1
)
echo This replaces the Windows desktop and taskbar the next time you sign in.
echo To undo: press Ctrl+Shift+Esc, choose "Run new task", and run "%~dp0restore_shell.bat"
set /p ok=Type YES to continue: 
if /i not "%ok%"=="YES" exit /b
reg add "HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /t REG_SZ /d "wscript.exe \"%~dp0run_hidden.vbs\"" /f
echo Done. Sign out and back in.
pause
