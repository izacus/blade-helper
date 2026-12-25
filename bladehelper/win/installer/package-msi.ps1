<#
.SYNOPSIS
    Builds release binaries for bladehelper-daemon and bladehelper-win and packages them into a Windows MSI installer.

.DESCRIPTION
    Requires WiX Toolset v5 (`wix` CLI):
        dotnet tool install --global wix --version 5.0.2
    or:
        winget install FireGiant.WiX

.EXAMPLE
    .\bladehelper\win\installer\package-msi.ps1
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..")).Path
$bladeHelperCargoToml = Join-Path $repoRoot "bladehelper\win\Cargo.toml"
$rootCargoToml = Join-Path $repoRoot "Cargo.toml"
$wxsPath = Join-Path $PSScriptRoot "bladehelper.wxs"
$assetsDir = Join-Path $repoRoot "bladehelper\win\assets"
$binDir = Join-Path $repoRoot "target\release"

# Read BladeHelper version from bladehelper/win/Cargo.toml (falling back to workspace Cargo.toml)
$versionMatch = Select-String -Path $bladeHelperCargoToml -Pattern '^\s*version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $versionMatch) {
    $versionMatch = Select-String -Path $rootCargoToml -Pattern '^\s*version\s*=\s*"([^"]+)"' | Select-Object -First 1
}
if (-not $versionMatch) {
    throw "Could not determine BladeHelper version from $bladeHelperCargoToml or $rootCargoToml"
}
$productVersion = $versionMatch.Matches[0].Groups[1].Value
Write-Host "Packaging BladeHelper v$productVersion (x64)..." -ForegroundColor Cyan

if (-not $SkipBuild) {
    Write-Host "Building release binaries (bladehelper-daemon, bladehelper-win)..." -ForegroundColor Cyan
    Push-Location $repoRoot
    try {
        cargo build --release --locked --package bladehelper-daemon --package bladehelper-win
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

$daemonExe = Join-Path $binDir "bladehelper-daemon.exe"
$winExe = Join-Path $binDir "bladehelper.exe"
if (-not (Test-Path $daemonExe) -or -not (Test-Path $winExe)) {
    throw "Release binaries not found in $binDir. Run without -SkipBuild first."
}

$wix = Get-Command wix -ErrorAction SilentlyContinue
if (-not $wix) {
    throw "WiX Toolset v5 ('wix') not found on PATH. Install via: dotnet tool install --global wix --version 5.0.2"
}

$outMsi = Join-Path $binDir "BladeHelper-$productVersion-x64.msi"
Write-Host "Building MSI -> $outMsi" -ForegroundColor Cyan

& wix build $wxsPath `
    -arch x64 `
    -ext WixToolset.Util.wixext `
    -d "ProductVersion=$productVersion" `
    -d "BinDir=$binDir" `
    -d "AssetsDir=$assetsDir" `
    -d "RepoRoot=$repoRoot" `
    -o $outMsi

if ($LASTEXITCODE -ne 0) {
    throw "wix build failed with exit code $LASTEXITCODE"
}

Write-Host "Successfully created $outMsi" -ForegroundColor Green
