# Builds the Windows release archives for GitHub Releases and the in-app updater.
#
# Outputs in dist/ (by default):
#   duckx-canvas-windows-x64.zip        (duckx-canvas.exe, duckx-cli.exe, assets/..., license/notice files)
#   duckx-canvas-windows-x64.zip.sha256
#   duckx-cli-windows-x64.zip           (duckx-cli.exe, license/notice files)
#   duckx-cli-windows-x64.zip.sha256
#
# Cargo builds duckx-app-desktop.exe. This script renames it so updates find
# duckx-canvas.exe (see crates/duckx-app-desktop/src/updater).
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts/package-windows.ps1
#   powershell -ExecutionPolicy Bypass -File scripts/package-windows.ps1 -SkipBuild
#   powershell -ExecutionPolicy Bypass -File scripts/package-windows.ps1 -CliOnly

param(
    [switch]$SkipBuild,
    [string]$OutDir,
    [switch]$CliOnly
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$RepoRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "dist"
}
$OutDir = [System.IO.Path]::GetFullPath($OutDir)

$FullZipName = "duckx-canvas-windows-x64.zip"
$CliZipName = "duckx-cli-windows-x64.zip"
$BuiltExe = Join-Path $RepoRoot "target\release\duckx-app-desktop.exe"
$BuiltCliExe = Join-Path $RepoRoot "target\release\duckx-cli.exe"
$AssetsDir = Join-Path $RepoRoot "assets"
$BuiltinPluginsDir = Join-Path $RepoRoot "built-in-plugins"
$LicenseFiles = @("LICENSE", "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.md")

function Get-WorkspaceVersion {
    param([string]$CargoTomlPath)
    if (-not (Test-Path -LiteralPath $CargoTomlPath -PathType Leaf)) {
        return $null
    }
    $content = [System.IO.File]::ReadAllText($CargoTomlPath)
    if ($content -match '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
        return $matches[1]
    }
    return $null
}

function Invoke-FetchIcons {
    $script = Join-Path $PSScriptRoot "fetch-icons.ps1"
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $script
    if ($LASTEXITCODE -ne 0) {
        throw "fetch-icons.ps1 failed with exit code $LASTEXITCODE"
    }
}

function Invoke-FetchOcrModels {
    $script = Join-Path $PSScriptRoot "fetch-ocr-models.ps1"
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $script
    if ($LASTEXITCODE -ne 0) {
        throw "fetch-ocr-models.ps1 failed with exit code $LASTEXITCODE"
    }
}

function New-VerifiedZip {
    param(
        [string]$StageDir,
        [string]$OutDir,
        [string]$ZipName,
        [string[]]$ExpectedExactFiles,
        [switch]$RequireThemes
    )

    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $zipPath = Join-Path $OutDir $ZipName
    if (Test-Path -LiteralPath $zipPath) {
        Remove-Item -LiteralPath $zipPath -Force
    }

    Write-Host "Packing $zipPath..."
    & tar.exe -a -cf $zipPath -C $StageDir .
    if ($LASTEXITCODE -ne 0) {
        throw "tar failed with exit code $LASTEXITCODE"
    }

    $listing = @(& tar.exe -tf $zipPath)
    if ($LASTEXITCODE -ne 0) {
        throw "tar -tf failed with exit code $LASTEXITCODE"
    }
    $normalized = @($listing | ForEach-Object { ($_ -replace '\\', '/').TrimStart('./') })

    foreach ($expected in $ExpectedExactFiles) {
        if (-not ($normalized -contains $expected)) {
            throw "Archive layout is wrong in $ZipName. Expected '$expected' at the zip root."
        }
    }
    if ($RequireThemes) {
        $hasTheme = $normalized | Where-Object { $_ -like "assets/themes/*.json" }
        if (-not $hasTheme) {
            throw "Archive layout is wrong in $ZipName. Expected assets/themes/*.json at the zip root."
        }
    }

    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zipPath).Hash.ToLowerInvariant()
    $checksumPath = "$zipPath.sha256"
    $utf8 = New-Object System.Text.UTF8Encoding $false
    [System.IO.File]::WriteAllText($checksumPath, "$hash  $ZipName`n", $utf8)

    $sizeBytes = (Get-Item -LiteralPath $zipPath).Length
    return [pscustomobject]@{
        ZipName      = $ZipName
        ZipPath      = $zipPath
        ChecksumPath = $checksumPath
        Sha256       = $hash
        SizeMB       = [math]::Round($sizeBytes / 1MB, 2)
    }
}

$version = Get-WorkspaceVersion -CargoTomlPath (Join-Path $RepoRoot "Cargo.toml")

if (-not $CliOnly) {
    Write-Host "Fetching Tabler icons..."
    Invoke-FetchIcons
    Write-Host "Fetching built-in OCR models..."
    Invoke-FetchOcrModels
}

if (-not $SkipBuild) {
    Push-Location $RepoRoot
    try {
        if ($CliOnly) {
            Write-Host "Building duckx-cli (release)..."
            & cargo build -p duckx-cli --release --locked
        } else {
            Write-Host "Building duckx-app-desktop and duckx-cli (release)..."
            & cargo build -p duckx-app-desktop -p duckx-cli --release --locked
        }
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

if (-not $CliOnly) {
    if (-not (Test-Path -LiteralPath $BuiltExe -PathType Leaf)) {
        throw "Release binary not found: $BuiltExe. Build it or omit -SkipBuild."
    }
    if (-not (Test-Path -LiteralPath (Join-Path $AssetsDir "themes") -PathType Container)) {
        throw "assets/themes is missing."
    }
    if (-not (Test-Path -LiteralPath (Join-Path $AssetsDir "icons\tabler") -PathType Container)) {
        throw "assets/icons/tabler is missing. Run scripts/fetch-icons.ps1."
    }
    foreach ($ocrRel in @(
        "models\ocr\shared\det.onnx",
        "models\ocr\openthaiv2\rec.onnx",
        "models\ocr\ppocrv6\rec.onnx"
    )) {
        if (-not (Test-Path -LiteralPath (Join-Path $AssetsDir $ocrRel) -PathType Leaf)) {
            throw "assets/$($ocrRel -replace '\\', '/') is missing. Run scripts/fetch-ocr-models.ps1."
        }
    }
}

if (-not (Test-Path -LiteralPath $BuiltCliExe -PathType Leaf)) {
    throw "Release CLI binary not found: $BuiltCliExe. Build it or omit -SkipBuild."
}
$StaleDebugCliExe = Join-Path $RepoRoot "target\debug\duckx-cli.exe"
if (Test-Path -LiteralPath $StaleDebugCliExe -PathType Leaf) {
    try {
        $debugTime = (Get-Item -LiteralPath $StaleDebugCliExe).LastWriteTimeUtc
        $releaseTime = (Get-Item -LiteralPath $BuiltCliExe).LastWriteTimeUtc
        if ($debugTime -lt $releaseTime) {
            Remove-Item -LiteralPath $StaleDebugCliExe -Force -ErrorAction SilentlyContinue
            $StaleDebugCliPdb = Join-Path $RepoRoot "target\debug\duckx-cli.pdb"
            if (Test-Path -LiteralPath $StaleDebugCliPdb -PathType Leaf) {
                Remove-Item -LiteralPath $StaleDebugCliPdb -Force -ErrorAction SilentlyContinue
            }
            Write-Host "Removed stale debug binary: $StaleDebugCliExe"
        }
    } catch {
        # Best-effort cleanup only.
    }
}
foreach ($licenseFile in $LicenseFiles) {
    $licensePath = Join-Path $RepoRoot $licenseFile
    if (-not (Test-Path -LiteralPath $licensePath -PathType Leaf)) {
        throw "Required license/notice file not found: $licensePath"
    }
}

$artifacts = @()

if (-not $CliOnly) {
    $fullStage = Join-Path ([System.IO.Path]::GetTempPath()) ("duckx-canvas-stage-" + [guid]::NewGuid().ToString("n"))
    New-Item -ItemType Directory -Force -Path $fullStage | Out-Null
    try {
        Copy-Item -LiteralPath $BuiltExe -Destination (Join-Path $fullStage "duckx-canvas.exe")
        Copy-Item -LiteralPath $BuiltCliExe -Destination (Join-Path $fullStage "duckx-cli.exe")
        Copy-Item -LiteralPath $AssetsDir -Destination (Join-Path $fullStage "assets") -Recurse
        if (Test-Path -LiteralPath $BuiltinPluginsDir -PathType Container) {
            $stageBuiltin = Join-Path $fullStage "built-in-plugins"
            Copy-Item -LiteralPath $BuiltinPluginsDir -Destination $stageBuiltin -Recurse
            Get-ChildItem -Path $stageBuiltin -Recurse -Directory -Filter "__pycache__" -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force
        }
        foreach ($licenseFile in $LicenseFiles) {
            Copy-Item -LiteralPath (Join-Path $RepoRoot $licenseFile) -Destination (Join-Path $fullStage $licenseFile)
        }

        $artifacts += New-VerifiedZip `
            -StageDir $fullStage `
            -OutDir $OutDir `
            -ZipName $FullZipName `
            -ExpectedExactFiles (@(
                "duckx-canvas.exe",
                "duckx-cli.exe",
                "assets/models/ocr/shared/det.onnx",
                "assets/models/ocr/openthaiv2/rec.onnx",
                "assets/models/ocr/ppocrv6/rec.onnx"
            ) + $LicenseFiles) `
            -RequireThemes
    } finally {
        if (Test-Path -LiteralPath $fullStage) {
            Remove-Item -LiteralPath $fullStage -Recurse -Force
        }
    }
}

$cliStage = Join-Path ([System.IO.Path]::GetTempPath()) ("duckx-cli-stage-" + [guid]::NewGuid().ToString("n"))
New-Item -ItemType Directory -Force -Path $cliStage | Out-Null
try {
    Copy-Item -LiteralPath $BuiltCliExe -Destination (Join-Path $cliStage "duckx-cli.exe")
    foreach ($licenseFile in $LicenseFiles) {
        Copy-Item -LiteralPath (Join-Path $RepoRoot $licenseFile) -Destination (Join-Path $cliStage $licenseFile)
    }

    $artifacts += New-VerifiedZip `
        -StageDir $cliStage `
        -OutDir $OutDir `
        -ZipName $CliZipName `
        -ExpectedExactFiles (@("duckx-cli.exe") + $LicenseFiles)
} finally {
    if (Test-Path -LiteralPath $cliStage) {
        Remove-Item -LiteralPath $cliStage -Recurse -Force
    }
}

Write-Host ""
if ($version) {
    Write-Host "Release artifacts ready (v$version) in ${OutDir}:"
} else {
    Write-Host "Release artifacts ready in ${OutDir}:"
}
foreach ($item in $artifacts) {
    Write-Host "  - $($item.ZipName) ($($item.SizeMB) MB)  SHA-256: $($item.Sha256)"
    Write-Host "    Checksum: $($item.ChecksumPath)"
}
