@echo off
:: Run once: commits the WinRust files themselves, so a fresh clone can build
cd /d "%~dp0"
if not exist "WinRust\common" (
    echo Run this on the PC that still has the WinRust files.
    pause
    exit /b 1
)
if exist "WinRust\.git" move "WinRust\.git" "..\WinRust-git-backup"
if exist "..\WinRust-git-backup" (
    git rm --cached WinRust
    git add WinRust
    git commit -m "Include WinRust sources"
    echo Check the commit for secrets, then run: git push
) else (
    echo Could not move WinRust\.git - nothing was changed.
)
pause
