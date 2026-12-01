# Builds the Windows release archive the in-app updater expects.
#
# Layout (zip root):
#   duckx-canvas.exe
#   assets/...
#
# Cargo builds duckx-app-desktop.exe. This script renames it so updates find
# duckx-canvas.exe (see crates/duckx-app-desktop/src/updater).
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts/package-windows.ps1
#   powershell -ExecutionPolicy Bypass -File scripts/package-windows.ps1 -SkipBuild

param(
    [switch]$SkipBuild,
    [string]$OutDir
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$RepoRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "dist"
}

$ZipName = "duckx-canvas-windows-x64.zip"
$BuiltExe = Join-Path $RepoRoot "target\release\duckx-app-desktop.exe"
$AssetsDir = Join-Path $RepoRoot "assets"

function Invoke-FetchIcons {
    $script = Join-Path $PSScriptRoot "fetch-icons.ps1"
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $script
    if ($LASTEXITCODE -ne 0) {
        throw "fetch-icons.ps1 failed with exit code $LASTEXITCODE"
    }
}

Write-Host "Fetching Tabler icons..."
Invoke-FetchIcons

if (-not $SkipBuild) {
    Write-Host "Building duckx-app-desktop (release)..."
    Push-Location $RepoRoot
    try {
        & cargo build -p duckx-app-desktop --release --locked
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

if (-not (Test-Path -LiteralPath $BuiltExe -PathType Leaf)) {
    throw "Release binary not found: $BuiltExe. Build it or omit -SkipBuild."
}
if (-not (Test-Path -LiteralPath (Join-Path $AssetsDir "themes") -PathType Container)) {
    throw "assets/themes is missing."
}
if (-not (Test-Path -LiteralPath (Join-Path $AssetsDir "icons\tabler") -PathType Container)) {
    throw "assets/icons/tabler is missing. Run scripts/fetch-icons.ps1."
}

$stage = Join-Path ([System.IO.Path]::GetTempPath()) ("duckx-canvas-stage-" + [guid]::NewGuid().ToString("n"))
New-Item -ItemType Directory -Force -Path $stage | Out-Null
try {
    Copy-Item -LiteralPath $BuiltExe -Destination (Join-Path $stage "duckx-canvas.exe")
    Copy-Item -LiteralPath $AssetsDir -Destination (Join-Path $stage "assets") -Recurse

    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $zipPath = Join-Path $OutDir $ZipName
    if (Test-Path -LiteralPath $zipPath) {
        Remove-Item -LiteralPath $zipPath -Force
    }

    Write-Host "Packing $zipPath..."
    & tar.exe -a -cf $zipPath -C $stage .
    if ($LASTEXITCODE -ne 0) {
        throw "tar failed with exit code $LASTEXITCODE"
    }

    $listing = @(& tar.exe -tf $zipPath)
    if ($LASTEXITCODE -ne 0) {
        throw "tar -tf failed with exit code $LASTEXITCODE"
    }
    $normalized = $listing | ForEach-Object { ($_ -replace '\\', '/').TrimStart('./') }
    $hasExe = $normalized | Where-Object { $_ -eq "duckx-canvas.exe" }
    $hasTheme = $normalized | Where-Object { $_ -like "assets/themes/*.json" }
    if (-not $hasExe -or -not $hasTheme) {
        throw "Archive layout is wrong. Expected duckx-canvas.exe and assets/themes/*.json at the zip root."
    }

    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zipPath).Hash.ToLowerInvariant()
    $checksumPath = "$zipPath.sha256"
    $utf8 = New-Object System.Text.UTF8Encoding $false
    [System.IO.File]::WriteAllText($checksumPath, "$hash  $ZipName`n", $utf8)

    Write-Host "Wrote $zipPath"
    Write-Host "SHA-256 $hash"
} finally {
    if (Test-Path -LiteralPath $stage) {
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
}
