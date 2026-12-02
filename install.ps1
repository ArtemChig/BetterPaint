# Installs your local build of BetterPaint for the current user (no admin rights needed).
# Regular users don't need this: download BetterPaint.exe from the Releases page, run it,
# and choose "Yes" to install.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$src = Join-Path $PSScriptRoot 'dist\BetterPaint.exe'
if (-not (Test-Path $src)) {
    & (Join-Path $PSScriptRoot 'build.ps1')
}

# The exe installs itself (works even while BetterPaint is open).
$p = Start-Process -FilePath $src -ArgumentList '--install' -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "Install failed (exit code $($p.ExitCode))." }

Write-Host 'BetterPaint installed. Press Win, type "bett", and hit Enter.'
