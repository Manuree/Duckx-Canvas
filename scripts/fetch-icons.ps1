# Downloads the pinned Tabler Icons release into assets/icons/tabler/.
# The output folder is git-ignored and blocked by .githooks/pre-commit:
# icons are fetched locally / in CI, never committed.
#
# Usage:  powershell -ExecutionPolicy Bypass -File scripts/fetch-icons.ps1 [-Force]

param(
    [string]$Version = "3.52.0",
    [switch]$Force
)

$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
$OutDir = Join-Path $RepoRoot "assets\icons\tabler"
$Stamp = Join-Path $OutDir ".version"

if (-not $Force -and (Test-Path $Stamp) -and ((Get-Content $Stamp -Raw).Trim() -eq $Version)) {
    Write-Host "Tabler Icons $Version already present." -ForegroundColor Green
    exit 0
}

$Url = "https://registry.npmjs.org/@tabler/icons/-/icons-$Version.tgz"
$TempDir = Join-Path $env:TEMP "duckx-tabler-$Version"
$Tarball = Join-Path $TempDir "icons.tgz"

if (Test-Path $TempDir) { Remove-Item -Recurse -Force $TempDir }
$null = New-Item -ItemType Directory -Force -Path $TempDir

Write-Host "-> Downloading Tabler Icons $Version..." -ForegroundColor White
Invoke-WebRequest -Uri $Url -OutFile $Tarball -UseBasicParsing

Write-Host "-> Extracting..." -ForegroundColor White
tar -xzf $Tarball -C $TempDir
if ($LASTEXITCODE -ne 0) { throw "tar failed with exit code $LASTEXITCODE" }

$Package = Join-Path $TempDir "package"
foreach ($required in @("icons\outline", "icons\filled", "icons.json")) {
    if (-not (Test-Path (Join-Path $Package $required))) {
        throw "Unexpected package layout: '$required' not found in @tabler/icons@$Version"
    }
}

if (Test-Path $OutDir) { Remove-Item -Recurse -Force $OutDir }
$null = New-Item -ItemType Directory -Force -Path $OutDir

Copy-Item -Recurse (Join-Path $Package "icons\outline") (Join-Path $OutDir "outline")
Copy-Item -Recurse (Join-Path $Package "icons\filled") (Join-Path $OutDir "filled")
Copy-Item (Join-Path $Package "icons.json") $OutDir
$License = Get-ChildItem $Package -Filter "LICENSE*" | Select-Object -First 1
if ($License) { Copy-Item $License.FullName (Join-Path $OutDir "LICENSE") }

Set-Content -Path $Stamp -Value $Version -NoNewline
Remove-Item -Recurse -Force $TempDir

$Outline = (Get-ChildItem (Join-Path $OutDir "outline") -Filter *.svg).Count
$Filled = (Get-ChildItem (Join-Path $OutDir "filled") -Filter *.svg).Count
Write-Host "Tabler Icons $Version ready: $Outline outline, $Filled filled -> $OutDir" -ForegroundColor Green
