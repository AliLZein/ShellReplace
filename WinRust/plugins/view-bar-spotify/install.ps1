# View Bar Spotify, by jefimdev
# Installs the mod into WinRust and starts it. Run it again to update; -Uninstall removes everything.
# Uses the ready "app" folder of the release zip. Without it, builds from src (needs Rust).
param([switch]$Uninstall)
$ErrorActionPreference = 'Stop'
$programs = if ($env:ProgramW6432) { $env:ProgramW6432 } else { $env:ProgramFiles }
$mods = "$env:APPDATA\WinRust\mods"
$dest = "$env:LOCALAPPDATA\WinRust\spotify-widget"
$bin = "$env:LOCALAPPDATA\Microsoft\WindowsApps"
$releases = 'https://github.com/jefimdev/view-bar-spotify/releases'

function Fail($text) { Write-Host $text -ForegroundColor Red; exit 1 }

function Get-Widget {
    $session = (Get-Process -Id $PID).SessionId
    Get-Process view-bar-spotify, SpotifyBarWidget -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session }
}

# Version 1 was called SpotifyBarWidget: it is closed and replaced too.
# Asks the widget to close, like "viewbar off". A killed backdrop leaves Spotify's miniplayer huge and off screen.
function Close-Widget {
    $asked = $false
    for ($i = 0; $i -lt 40 -and (Get-Widget); $i++) {
        if (-not $asked) {
            foreach ($n in 'ViewBarSpotify.rust.close', 'SpotifyBarWidget.single.close') {
                try { $e = [Threading.EventWaitHandle]::OpenExisting($n); $asked = $e.Set() -or $asked; $e.Dispose() } catch { }
            }
        }
        Start-Sleep -Milliseconds 250
    }
    $left = Get-Widget
    if ($left) {
        Write-Host 'The widget did not close by itself and was stopped. If the Spotify miniplayer looks wrong, close and open Spotify.'
        $left | Stop-Process -Force
        $left | Wait-Process -Timeout 5 -ErrorAction SilentlyContinue
    }
}

if ($Uninstall) {
    Close-Widget
    foreach ($f in "$mods\view-bar-spotify.txt", "$bin\viewbar.cmd") { if (Test-Path $f) { Remove-Item $f -Force } }
    # files can take a moment to be let go
    for ($i = 0; $i -lt 10 -and (Test-Path $dest); $i++) {
        Remove-Item $dest -Recurse -Force -ErrorAction SilentlyContinue
        if (Test-Path $dest) { Start-Sleep -Milliseconds 500 }
    }
    if (Test-Path $dest) { Fail "Some files are still in use. Delete this folder later: $dest" }
    Write-Host 'View Bar Spotify was removed.'
    exit 0
}

if (-not [Environment]::Is64BitOperatingSystem -or [Environment]::OSVersion.Version.Build -lt 19041) {
    Fail 'View Bar Spotify needs 64-bit Windows 10 version 2004 or later, or Windows 11.'
}
if (-not (Test-Path "$programs\rs-search\rs-launcher.exe")) {
    Fail 'WinRust was not found. Install it first: https://github.com/HuhDept/WinRust'
}

# everything is ready before the running widget closes: a failed build changes nothing
$exe = "$PSScriptRoot\app\view-bar-spotify.exe"
if (-not (Test-Path -LiteralPath $exe)) {
    if (-not (Test-Path -LiteralPath "$PSScriptRoot\Cargo.toml")) {
        Fail 'Files are missing next to install.ps1. Extract the whole zip to a folder and run install.ps1 from there.'
    }
    # a terminal opened before Rust was installed does not have cargo in its PATH
    $cargo = @(Get-Command cargo -CommandType Application -ErrorAction SilentlyContinue | ForEach-Object { $_.Source }) + @("$env:USERPROFILE\.cargo\bin\cargo.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $cargo) {
        Fail "This copy has to be built with Rust, which was not found.`nEasiest: download the ready version, which needs nothing else: $releases`nOr install Rust (https://rustup.rs) and run this again."
    }
    Write-Host 'Building. The first time needs internet and can take a few minutes...'
    & $cargo build --release --target x86_64-pc-windows-msvc --manifest-path "$PSScriptRoot\Cargo.toml" --target-dir "$PSScriptRoot\target"
    if ($LASTEXITCODE) { Fail "The build failed; the messages above say why. Nothing was changed. The ready version needs no build: $releases" }
    $exe = "$PSScriptRoot\target\x86_64-pc-windows-msvc\release\view-bar-spotify.exe"
}

Close-Widget
New-Item -ItemType Directory -Force $dest, $mods, $bin | Out-Null
# the program files and browser data of version 1 go away; settings.ini and anything else stay
Get-ChildItem $dest | Where-Object { $_.Name -in 'runtimes', 'web', 'videos.txt' -or $_.Extension -in '.dll', '.exe', '.json', '.xml' } | Remove-Item -Recurse -Force
Copy-Item -LiteralPath $exe $dest -Force

Copy-Item -LiteralPath "$PSScriptRoot\view-bar-spotify.txt" $mods -Force
# earlier name of this mod: both files together would start the widget twice
Remove-Item "$mods\spotify-widget.txt" -ErrorAction SilentlyContinue

# "viewbar" opens the widget and "viewbar off" closes it, from Win+R or any terminal
Copy-Item -LiteralPath "$PSScriptRoot\viewbar.cmd" $bin -Force

Start-Process "$dest\view-bar-spotify.exe" -WorkingDirectory $dest
Write-Host 'View Bar Spotify is installed and running. Play something to see it. Next time: viewbar (open) or viewbar off (close).'
if (($env:PATH -split ';').TrimEnd('\') -notcontains $bin) { Write-Host "The viewbar command is not in your PATH. Use its full path: $bin\viewbar.cmd" }
