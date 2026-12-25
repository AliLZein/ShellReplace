@echo off
cd /d "%~dp0"

set "STATE_DIR=%~dp0target\update"
set "STATE_FILE=%STATE_DIR%\last_built_commit.txt"
set "LOG=%STATE_DIR%\auto_update.log"
set "GIT_TERMINAL_PROMPT=0"

if not exist "%STATE_DIR%" mkdir "%STATE_DIR%" >nul 2>&1

if exist "%USERPROFILE%\Wallpapers.jpeg" powershell -WindowStyle Hidden -Command "Add-Type -TypeDefinition 'using System.Runtime.InteropServices; public class W { [DllImport(\"user32.dll\",CharSet=CharSet.Auto)] public static extern int SystemParametersInfo(int u,int p,string s,int f); }'; [W]::SystemParametersInfo(20,0,($env:USERPROFILE+'\Wallpapers.jpeg'),3)"

:: Seed last_built_commit.txt on first run so we don't trigger a redundant rebuild at login
if not exist "%STATE_FILE%" if exist "target\release\topbar.exe" (
    for /f "delims=" %%i in ('git rev-parse HEAD 2^>nul') do >"%STATE_FILE%" echo %%i
)

call :start

:loop
timeout /t 60 /nobreak >nul 2>&1 || ping -n 61 127.0.0.1 >nul

git fetch origin main >nul 2>&1
if errorlevel 1 goto loop

:: Pull if origin/main has commits not yet in HEAD
git merge-base --is-ancestor origin/main HEAD >nul 2>&1
if errorlevel 1 (
    call :log "New commits found on origin/main, pulling..."
    git pull --ff-only origin main >>"%LOG%" 2>&1
    if errorlevel 1 (
        call :log "git pull --ff-only failed (uncommitted changes or diverged branch). Will retry later."
        goto loop
    )
)

:: Check current HEAD against the last commit we built (covers both remote pulls and local commits/pushes)
set "HEAD_REV="
for /f "delims=" %%i in ('git rev-parse HEAD 2^>nul') do set "HEAD_REV=%%i"
if "%HEAD_REV%"=="" goto loop

set "LAST_BUILT="
if exist "%STATE_FILE%" (
    for /f "delims=" %%i in ('type "%STATE_FILE%" 2^>nul') do set "LAST_BUILT=%%i"
)
if /i "%HEAD_REV%"=="%LAST_BUILT%" goto loop

call :log "Building topbar for commit %HEAD_REV%..."
call :ensure_msvc
if errorlevel 1 (
    call :log "MSVC build tools (vcvars64.bat) / link.exe not found; cannot build."
    goto loop
)

:: Build into a separate folder because Windows locks the running exe
cargo build --release -p topbar --target-dir target\update >>"%LOG%" 2>&1
if errorlevel 1 (
    call :log "cargo build failed; keeping current topbar running."
    goto loop
)
if not exist "target\update\release\topbar.exe" (
    call :log "Build reported success but target\update\release\topbar.exe is missing."
    goto loop
)

:: Back up current exe before replacing so we never leave the user without a shell
if exist "target\release\topbar.exe" (
    copy /y "target\release\topbar.exe" "target\release\topbar.exe.bak" >nul 2>&1
)

taskkill /f /im topbar.exe >nul 2>&1

set "TRIES=0"
:copy_retry
set /a TRIES+=1
ping -n 2 127.0.0.1 >nul
copy /y "target\update\release\topbar.exe" "target\release\topbar.exe" >nul 2>&1
if not errorlevel 1 goto swap_ok
if %TRIES% LSS 5 goto copy_retry

call :log "Failed to copy new topbar.exe after 5 attempts; restoring backup."
if not exist "target\release\topbar.exe" if exist "target\release\topbar.exe.bak" (
    copy /y "target\release\topbar.exe.bak" "target\release\topbar.exe" >nul 2>&1
)
call :start
goto loop

:swap_ok
>"%STATE_FILE%" echo %HEAD_REV%
if exist "target\release\topbar.exe.bak" del /f /q "target\release\topbar.exe.bak" >nul 2>&1
call :log "Updated and restarted topbar at commit %HEAD_REV%."
call :start
goto loop

:ensure_msvc
where cargo >nul 2>&1
if errorlevel 1 (
    if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
)
where link.exe >nul 2>&1
if not errorlevel 1 exit /b 0
if exist "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" (
    call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul 2>&1
    where link.exe >nul 2>&1
    if not errorlevel 1 exit /b 0
)
if exist "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" (
    call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul 2>&1
    where link.exe >nul 2>&1
    if not errorlevel 1 exit /b 0
)
exit /b 1

:start
tasklist /fi "imagename eq topbar.exe" 2>nul | find /i "topbar.exe" >nul
if not errorlevel 1 exit /b 0
if exist "target\release\topbar.exe" start "" "target\release\topbar.exe"
exit /b 0

:log
>>"%LOG%" echo [%date% %time%] %~1
exit /b 0
