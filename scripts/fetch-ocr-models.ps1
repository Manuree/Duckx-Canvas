# Downloads and SHA256-verifies the pinned Apache-2.0 built-in OCR models into
# assets/models/ocr/. The output folder is git-ignored: models are fetched locally
# or during release packaging, never committed to Git.
#
# Models fetched:
#   - shared/det.onnx          (PP-OCRv6_tiny_det, byte-identical in OpenThai 2.2)
#   - openthaiv2/rec.onnx      (OpenThai 2.2 OCR Text, Thai + English)
#   - openthaiv2/rec2.onnx     (OpenThai 2.2 OCR Text loopless Thai fallback)
#   - openthaiv2/rec_dict.txt  (OpenThai 2.2 CTC dictionary, 528 chars)
#   - openthaiv2/NOTICE        (Upstream Apache-2.0 attribution notice)
#   - ppocrv6/rec.onnx         (PP-OCRv6_tiny_rec, 50 languages)
#   - ppocrv6/rec.yml          (PP-OCRv6_tiny_rec CTC dictionary, 6904 chars)
#
# Usage:  powershell -ExecutionPolicy Bypass -File scripts/fetch-ocr-models.ps1 [-Force]

param(
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$BundleVersion = "openthaiv2-20261127+ppocrv6-tiny"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$OutDir = Join-Path $RepoRoot "assets\models\ocr"
$Stamp = Join-Path $OutDir ".version"

$Files = @(
    @{
        RelPath = "shared\det.onnx"
        Url     = "https://huggingface.co/iapp/OpenThai2.2-OCR-Text-20261127/resolve/main/det.onnx"
        Sha256  = "193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8"
    },
    @{
        RelPath = "openthaiv2\rec.onnx"
        Url     = "https://huggingface.co/iapp/OpenThai2.2-OCR-Text-20261127/resolve/main/rec.onnx"
        Sha256  = "82ec89533346faadcb30df96703dad2dd7521de65709e60d83fd9745b8968124"
    },
    @{
        RelPath = "openthaiv2\rec2.onnx"
        Url     = "https://huggingface.co/iapp/OpenThai2.2-OCR-Text-20261127/resolve/main/rec2.onnx"
        Sha256  = "6ec0f96f5ade665fc7eb33a9800ed055bc220870cbf963cf97c4750e64cd27ce"
    },
    @{
        RelPath = "openthaiv2\rec_dict.txt"
        Url     = "https://huggingface.co/iapp/OpenThai2.2-OCR-Text-20261127/resolve/main/rec_dict.txt"
        Sha256  = "259ef2636cec0eeae225ae9fd9a63fa9305285650c22d7ec34fe8a82b24c2f1a"
    },
    @{
        RelPath = "openthaiv2\NOTICE"
        Url     = "https://huggingface.co/iapp/OpenThai2.2-OCR-Text-20261127/resolve/main/NOTICE"
        Sha256  = "bf146b77496b7893d28a5900dc7286631c767429240b61ba04aa1d495a86168d"
    },
    @{
        RelPath = "ppocrv6\rec.onnx"
        Url     = "https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_rec_onnx/resolve/main/inference.onnx"
        Sha256  = "9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6"
    },
    @{
        RelPath = "ppocrv6\rec.yml"
        Url     = "https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_rec_onnx/resolve/main/inference.yml"
        Sha256  = "66170210bad538e83fff3c4a3867e547d6bf20b50d64b20347c4b913f3034ea1"
    }
)

function Test-AllFilesPresentAndValid {
    foreach ($entry in $Files) {
        $dest = Join-Path $OutDir $entry.RelPath
        if (-not (Test-Path -LiteralPath $dest -PathType Leaf)) {
            return $false
        }
        $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $dest).Hash.ToLowerInvariant()
        if ($actual -ne $entry.Sha256) {
            return $false
        }
    }
    return $true
}

if (-not $Force -and (Test-Path -LiteralPath $Stamp -PathType Leaf) -and ((Get-Content -LiteralPath $Stamp -Raw).Trim() -eq $BundleVersion)) {
    if (Test-AllFilesPresentAndValid) {
        Write-Host "Built-in OCR models ($BundleVersion) already present and verified." -ForegroundColor Green
        exit 0
    }
}

function Get-VerifiedFile {
    param(
        [string]$Url,
        [string]$Dest,
        [string]$ExpectedSha256
    )

    $dir = Split-Path -Parent $Dest
    New-Item -ItemType Directory -Force -Path $dir | Out-Null

    if (-not $Force -and (Test-Path -LiteralPath $Dest -PathType Leaf)) {
        $existingHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Dest).Hash.ToLowerInvariant()
        if ($existingHash -eq $ExpectedSha256) {
            Write-Host "  [ok] $Dest (cached)" -ForegroundColor DarkGray
            return
        }
    }

    $part = "$Dest.part"
    if (Test-Path -LiteralPath $part) {
        Remove-Item -LiteralPath $part -Force
    }

    Write-Host "  -> Downloading $Url" -ForegroundColor White
    try {
        Invoke-WebRequest -Uri $Url -OutFile $part -UseBasicParsing -TimeoutSec 180
    } catch {
        if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
            & curl.exe -fsSL --max-time 180 -o $part $Url
            if ($LASTEXITCODE -ne 0) {
                throw "Failed to download $Url (curl exit code $LASTEXITCODE)"
            }
        } else {
            throw
        }
    }

    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $part).Hash.ToLowerInvariant()
    if ($actual -ne $ExpectedSha256) {
        Remove-Item -LiteralPath $part -Force -ErrorAction SilentlyContinue
        throw "SHA-256 mismatch for $Url`n  expected: $ExpectedSha256`n  actual:   $actual"
    }

    Move-Item -LiteralPath $part -Destination $Dest -Force
    Write-Host "  [ok] $Dest" -ForegroundColor Green
}

Write-Host "Fetching built-in OCR models ($BundleVersion)..." -ForegroundColor White
foreach ($entry in $Files) {
    $dest = Join-Path $OutDir $entry.RelPath
    Get-VerifiedFile -Url $entry.Url -Dest $dest -ExpectedSha256 $entry.Sha256
}

Set-Content -LiteralPath $Stamp -Value $BundleVersion -NoNewline
$totalBytes = (Get-ChildItem -LiteralPath $OutDir -Recurse -File | Where-Object { $_.Name -ne ".version" } | Measure-Object -Property Length -Sum).Sum
$totalMB = [math]::Round($totalBytes / 1MB, 2)
Write-Host "Built-in OCR models ready ($totalMB MB) -> $OutDir" -ForegroundColor Green
