@echo off
rem View Bar Spotify: "viewbar" opens it, "viewbar off" closes it
set "how="
if /i "%~1"=="off" set "how=--close"
start "" "%LOCALAPPDATA%\WinRust\spotify-widget\view-bar-spotify.exe" %how%
