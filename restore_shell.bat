@echo off
setlocal
:: Restore shell state before stopping either TopBar implementation.
if exist "%~dp0target\release\topbar.exe" "%~dp0target\release\topbar.exe" --restore
if exist "%~dp0WinRust\target\release\topbar.exe" "%~dp0WinRust\target\release\topbar.exe" --restore

powershell -NoProfile -Command "$key='HKCU:\Software\Microsoft\Windows NT\CurrentVersion\Winlogon'; $backup=$env:APPDATA+'\ShellReplace_shell_backup.txt'; if (Test-Path -LiteralPath $backup) { $v=[IO.File]::ReadAllText($backup); if ($v.Length) { Set-ItemProperty -Path $key -Name Shell -Value $v } else { Remove-ItemProperty -Path $key -Name Shell -ErrorAction SilentlyContinue }; Remove-Item -LiteralPath $backup -Force } else { $v=(Get-ItemProperty -Path $key -Name Shell -ErrorAction SilentlyContinue).Shell; if ($v -like '*run_hidden.vbs*') { Remove-ItemProperty -Path $key -Name Shell -ErrorAction SilentlyContinue } }"
if errorlevel 1 (
    echo Could not restore the previous Windows shell registry value.
    pause
    exit /b 1
)

taskkill /f /im topbar.exe >nul 2>&1
start "" explorer.exe
echo Restored the previous Windows shell and taskbar state.
pause
