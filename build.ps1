# Builds BetterPaint in release mode and embeds the icon + manifest.
# Output: dist\BetterPaint.exe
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

$size = [math]::Round((Get-Item dist\BetterPaint.exe).Length / 1KB)
Write-Host "Built dist\BetterPaint.exe ($size KB)"
