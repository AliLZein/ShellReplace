# Full build: every plugin into payload\, then the launcher with all of them embedded (one self-contained exe).
#   powershell -ExecutionPolicy Bypass -File scripts\build-all.ps1
# Close a running plugin-launcher.exe first.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
. "$PSScriptRoot\build-plugins.ps1"
$exe = Join-Path $root 'target\release\plugin-launcher.exe'
if ((Build $root '-p', 'plugin-launcher') -notcontains $exe -or -not (Test-Path -LiteralPath $exe -PathType Leaf)) {
    throw "Expected launcher build output not found: $exe"
}
Write-Host "done: $exe"
