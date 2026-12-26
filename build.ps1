$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$drive = 'Y:'
if (-not (Test-Path $drive)) {
    subst $drive $root
}
$winlibs = 'D:\fly-island-build-tools\winlibs-16.2.0\extracted\mingw64\bin'
if (-not (Test-Path (Join-Path $winlibs 'gcc.exe'))) {
    throw "找不到 winlibs GCC: $winlibs"
}
$env:PATH = "$winlibs;$env:PATH"
$env:CARGO_TARGET_DIR = 'C:\dtoggle-lite-target'
Push-Location (Join-Path $drive 'rust-lite')
try {
    rustup run 1.99.1-x86_64-pc-windows-gnu cargo build --release
    New-Item -ItemType Directory -Force -Path (Join-Path $PSScriptRoot 'dist') | Out-Null
    Copy-Item -LiteralPath 'C:\dtoggle-lite-target\release\desktop-icon-toggle-lite.exe' `
        -Destination (Join-Path $PSScriptRoot 'dist\DesktopIconToggle.exe') -Force
    rustup run 1.99.1-x86_64-pc-windows-gnu cargo build --release --bin watchdog
    Copy-Item -LiteralPath 'C:\dtoggle-lite-target\release\watchdog.exe' `
        -Destination (Join-Path $PSScriptRoot 'dist\DesktopIconToggleWatchdog.exe') -Force
    Write-Output 'Built: rust-lite\dist\DesktopIconToggle.exe'
} finally {
    Pop-Location
}
