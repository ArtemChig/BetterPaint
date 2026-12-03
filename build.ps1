# Builds BetterPaint in release mode and embeds the icon + manifest.
# Output: dist\BetterPaint.exe (the app, also what updates download) and
#         dist\BetterPaint-Setup.exe (the same program; under this name it runs the installer).
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

# The GNU Rust toolchain ships its own linker helpers here.
$selfContained = Join-Path $env:USERPROFILE '.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained'
if (Test-Path $selfContained) { $env:PATH = "$selfContained;$env:PATH" }

cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\BetterPaint.exe dist\BetterPaint.exe -Force
& target\release\bp-embed.exe dist\BetterPaint.exe dist\BetterPaint.ico
if ($LASTEXITCODE -ne 0) { throw 'embedding resources failed' }

Copy-Item dist\BetterPaint.exe dist\BetterPaint-Setup.exe -Force

$size = [math]::Round((Get-Item dist\BetterPaint.exe).Length / 1KB)
Write-Host "Built dist\BetterPaint.exe and dist\BetterPaint-Setup.exe ($size KB each)"
