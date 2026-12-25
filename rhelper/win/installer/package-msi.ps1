<#
.SYNOPSIS
    Builds release binaries for rhelper-daemon and rhelper-win and packages them into a Windows MSI installer.

.DESCRIPTION
    Requires WiX Toolset v5 (`wix` CLI):
        dotnet tool install --global wix --version 5.0.2
    or:
        winget install FireGiant.WiX

.EXAMPLE
    .\rhelper\win\installer\package-msi.ps1
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..")).Path
$cargoToml = Join-Path $repoRoot "Cargo.toml"
$wxsPath = Join-Path $PSScriptRoot "rhelper.wxs"
$assetsDir = Join-Path $repoRoot "rhelper\win\assets"
$binDir = Join-Path $repoRoot "target\release"

# Read workspace version from root Cargo.toml
$versionMatch = Select-String -Path $cargoToml -Pattern '^\s*version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $versionMatch) {
    throw "Could not determine workspace version from $cargoToml"
}
$productVersion = $versionMatch.Matches[0].Groups[1].Value
Write-Host "Packaging RHelper v$productVersion (x64)..." -ForegroundColor Cyan

if (-not $SkipBuild) {
    Write-Host "Building release binaries (rhelper-daemon, rhelper-win)..." -ForegroundColor Cyan
    Push-Location $repoRoot
    try {
        cargo build --release --package rhelper-daemon --package rhelper-win
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

$daemonExe = Join-Path $binDir "rhelper-daemon.exe"
$winExe = Join-Path $binDir "rhelper-win.exe"
if (-not (Test-Path $daemonExe) -or -not (Test-Path $winExe)) {
    throw "Release binaries not found in $binDir. Run without -SkipBuild first."
}

$wix = Get-Command wix -ErrorAction SilentlyContinue
if (-not $wix) {
    throw "WiX Toolset v4+ ('wix') not found on PATH. Install via: dotnet tool install --global wix"
}

$outMsi = Join-Path $binDir "RHelper-$productVersion-x64.msi"
Write-Host "Building MSI -> $outMsi" -ForegroundColor Cyan

& wix build $wxsPath `
    -arch x64 `
    -d "ProductVersion=$productVersion" `
    -d "BinDir=$binDir" `
    -d "AssetsDir=$assetsDir" `
    -o $outMsi

if ($LASTEXITCODE -ne 0) {
    throw "wix build failed with exit code $LASTEXITCODE"
}

Write-Host "Successfully created $outMsi" -ForegroundColor Green
