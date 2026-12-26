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
set "SHELL_BACKUP=%APPDATA%\ShellReplace_shell_backup.txt"
if not exist "%SHELL_BACKUP%" (
    powershell -NoProfile -Command "$key='HKCU:\Software\Microsoft\Windows NT\CurrentVersion\Winlogon'; $v=(Get-ItemProperty -Path $key -Name Shell -ErrorAction SilentlyContinue).Shell; [IO.File]::WriteAllText($env:APPDATA+'\ShellReplace_shell_backup.txt',[string]$v)"
    if errorlevel 1 (
        echo Could not save the existing Windows shell value. Nothing was changed.
        pause
        exit /b 1
    )
)
reg add "HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /t REG_SZ /d "wscript.exe \"%~dp0run_hidden.vbs\"" /f
if errorlevel 1 (
    echo Could not install ShellReplace as the shell.
    pause
    exit /b 1
)
echo Done. Sign out and back in.
pause
