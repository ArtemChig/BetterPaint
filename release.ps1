# Publishes a GitHub release for the version in Cargo.toml.
#   1. Bump `version` in Cargo.toml and commit.
#   2. .\release.ps1 "What changed in this version"
# Installed copies of BetterPaint see the new release and show an "Update" button.
# GitHub Actions then builds the macOS app and attaches BetterPaint-macOS.dmg / .zip.
param([string]$Notes = '')
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$tag = "v$version"
if (git status --porcelain) { throw 'Commit your changes before releasing.' }
if (git tag --list $tag) { throw "$tag already exists. Bump the version in Cargo.toml first." }

& (Join-Path $PSScriptRoot 'build.ps1')

git tag -a $tag -m "BetterPaint $tag"
if ($LASTEXITCODE -ne 0) { throw 'git tag failed' }
git push origin HEAD
git push origin $tag
if ($LASTEXITCODE -ne 0) { throw 'git push failed' }

if (-not $Notes) { $Notes = "BetterPaint $tag" }
gh release create $tag 'dist\BetterPaint-Setup.exe' 'dist\BetterPaint.exe' --title "BetterPaint $tag" --notes $Notes
if ($LASTEXITCODE -ne 0) { throw 'gh release create failed' }
Write-Host "Released $tag"
