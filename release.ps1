# Tests, builds and copies the finished program to dist\WhyLag.exe.
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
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
Copy-Item (Join-Path $env:CARGO_TARGET_DIR "release\whylag.exe") dist\WhyLag.exe -Force
Write-Host "Ready: dist\WhyLag.exe"