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

:: Start rust-search in the background if you built it
if exist "%RELEASE_DIR%\rust-search.exe" (
    start "" "%RELEASE_DIR%\rust-search.exe"
)

echo Done! All background components are starting.
