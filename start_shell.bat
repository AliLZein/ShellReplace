@echo off
title ShellReplace Launcher
echo Starting ShellReplace suite...

set "RELEASE_DIR=%~dp0target\release"

if not exist "%RELEASE_DIR%\topbar.exe" (
    echo [ERROR] Could not find %RELEASE_DIR%\topbar.exe
    echo Make sure you ran: cargo build --release --workspace
    pause
    exit /b 1
)

:: Replace any already-running instance cleanly
taskkill /f /im topbar.exe >nul 2>&1
ping -n 2 127.0.0.1 >nul

:: Start your custom TopBar (bar, dock, island)
start "" "%RELEASE_DIR%\topbar.exe"

:: WinRust utilities are catalogued by the launcher when built under ..\WinRust\target\release.
:: They remain on-demand so utility windows and shell hooks do not consume memory at idle.
echo Done! TopBar is starting; installed WinRust utilities are available from the launcher.
