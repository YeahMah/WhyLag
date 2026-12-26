# Tests, builds and copies the finished program to dist\WhyLag-<version>.exe.
# 1.0.0 is written as 1.0.
# The version comes from Cargo.toml. A build with the same version replaces the file.
# dist keeps the last three versions.
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "(.+?)"').Groups[1].Value
$version = $version -replace '^(\d+\.\d+)\.0$', '$1'
$program = "dist\WhyLag-$version.exe"
if (-not $version) { throw "No version in Cargo.toml." }
# Windows' linker fails on very long paths, so build in a short one.
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $env:TEMP "whylag-build" }
# Keep this PC's folder and user names out of the program.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "-Ctarget-feature=+crt-static"
    "--remap-path-prefix=$cargoHome=cargo"
    "--remap-path-prefix=$PSScriptRoot=whylag"
) -join [char]0x1f
cargo test --lib --locked
if ($LASTEXITCODE) { exit 1 }
cargo build --release --bins --locked
if ($LASTEXITCODE) { exit 1 }
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item -Force (Join-Path $env:CARGO_TARGET_DIR "release\whylag.exe") $program
Get-ChildItem dist -Filter "WhyLag-*.exe" |
    Where-Object { $_.Name -match '^WhyLag-\d+(\.\d+)+\.exe$' } |
    Sort-Object { [version]$_.BaseName.Substring(7) } -Descending |
    Select-Object -Skip 3 |
    Remove-Item
Write-Host "Ready: $program"