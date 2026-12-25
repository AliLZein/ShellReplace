@echo off
:: Puts the normal Windows desktop and taskbar back
reg delete "HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /f >nul 2>&1
taskkill /f /im topbar.exe >nul 2>&1
del "%APPDATA%\topbar_taskbar.txt" >nul 2>&1
start "" explorer.exe
echo Restored. If the taskbar stays hidden, turn off "Automatically hide the taskbar" in Settings.
pause
