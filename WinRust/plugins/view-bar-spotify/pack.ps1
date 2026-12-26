# View Bar Spotify, by jefimdev
# Makes dist\View-Bar-Spotify.zip for the GitHub release: one program that needs nothing else installed.
$ErrorActionPreference = 'Stop'
$out = "$PSScriptRoot\dist\View-Bar-Spotify"
if (Test-Path -LiteralPath $out) { Remove-Item -LiteralPath $out -Recurse -Force }

# the folders of whoever builds it stay out of the program
$flags = '-Ctarget-feature=+crt-static', '-Clink-arg=/PDBALTPATH:%_PDB%', "--remap-path-prefix=$env:USERPROFILE\.cargo=cargo", "--remap-path-prefix=$env:USERPROFILE\.rustup=rustup", "--remap-path-prefix=$PSScriptRoot=."
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
try { cargo build --release --locked --manifest-path "$PSScriptRoot\Cargo.toml" --target-dir "$PSScriptRoot\target\pack" } finally { $env:CARGO_ENCODED_RUSTFLAGS = $null }
if ($LASTEXITCODE) { throw 'The build failed.' }
New-Item -ItemType Directory "$out\app", "$out\licenses" | Out-Null
Copy-Item "$PSScriptRoot\target\pack\release\view-bar-spotify.exe" "$out\app"

# licenses of what goes inside the program
$packages = (cargo metadata --format-version 1 --locked --manifest-path "$PSScriptRoot\Cargo.toml" | ConvertFrom-Json).packages
foreach ($n in 'windows', 'regex-lite') {
    $dir = Split-Path ($packages | Where-Object { $_.name -eq $n }).manifest_path
    Copy-Item "$dir\license-mit" "$out\licenses\$n-LICENSE-MIT.txt"
}
Copy-Item "$(rustc --print sysroot)\share\doc\rust\COPYRIGHT-library.html" "$out\licenses\rust-COPYRIGHT.html"

foreach ($f in 'install.ps1', 'viewbar.cmd', 'view-bar-spotify.txt') { Copy-Item -LiteralPath "$PSScriptRoot\$f" $out }
Compress-Archive -LiteralPath $out "$out.zip" -Force
Write-Host "Ready: $out.zip"
