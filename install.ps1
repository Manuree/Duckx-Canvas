# Installs Duckx Canvas for the current user.
#
# Downloads duckx-canvas-windows-x64.zip plus its .sha256 from the latest GitHub
# release, checks the hash, and copies duckx-canvas.exe and assets/ into
# %USERPROFILE%\.duckx-canvas\bin. That folder stays writable so the in-app
# updater can replace the executable.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File install.ps1
#   powershell -ExecutionPolicy Bypass -File install.ps1 -ZipPath dist\duckx-canvas-windows-x64.zip

param(
    [string]$ZipPath,
    [string]$ChecksumPath,
    [string]$InstallDir,
    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$Repo = "Manuree/Duckx-Canvas"
$AssetName = "duckx-canvas-windows-x64.zip"
if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    $InstallDir = Join-Path $HOME ".duckx-canvas\bin"
}
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)

function Merge-UserPath {
    param([AllowNull()][string]$Existing, [string]$Dir)
    $normalized = $Dir.TrimEnd('\')
    $parts = @()
    if (-not [string]::IsNullOrWhiteSpace($Existing)) {
        $parts = @($Existing -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
    }
    foreach ($part in $parts) {
        if ($part.TrimEnd('\') -ieq $normalized) {
            return @{ Path = ($parts -join ';'); Added = $false }
        }
    }
    $parts += $Dir
    return @{ Path = ($parts -join ';'); Added = $true }
}

function Assert-Checksum {
    param([string]$File, [string]$ChecksumFile)
    if (-not (Test-Path -LiteralPath $ChecksumFile -PathType Leaf)) {
        throw "Checksum file not found: $ChecksumFile"
    }
    $raw = [System.IO.File]::ReadAllText($ChecksumFile).Trim().TrimStart([char]0xFEFF)
    $expected = @($raw -split '\s+' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })[0]
    if ($expected -notmatch '^[0-9a-fA-F]{64}$') {
        throw "Checksum file is not a SHA-256 hash: $ChecksumFile"
    }
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $File).Hash
    if ($actual -ine $expected) {
        throw "SHA-256 mismatch for $File. Expected $expected, got $actual."
    }
}

function Test-ZipMagic {
    param([string]$File)
    $stream = [System.IO.File]::OpenRead($File)
    try {
        $b0 = $stream.ReadByte()
        $b1 = $stream.ReadByte()
    } finally {
        $stream.Dispose()
    }
    if ($b0 -ne 0x50 -or $b1 -ne 0x4B) {
        throw "Download is not a zip archive: $File"
    }
}

function Find-ReleasePayload {
    param([string]$Root)
    $names = @('duckx-canvas.exe', 'duckx-app-desktop.exe')
    $roots = @($Root)
    $roots += @(Get-ChildItem -LiteralPath $Root -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -ne '__MACOSX' } |
        Sort-Object Name |
        ForEach-Object { $_.FullName })
    foreach ($dir in $roots) {
        foreach ($name in $names) {
            $candidate = Join-Path $dir $name
            if (Test-Path -LiteralPath $candidate -PathType Leaf) {
                return @{ Root = $dir; Exe = $candidate }
            }
        }
    }
    return $null
}

function Test-FileLocked {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        return $false
    }
    try {
        $stream = [System.IO.File]::Open($Path, 'Open', 'ReadWrite', 'None')
        $stream.Dispose()
        return $false
    } catch {
        return $true
    }
}

function Get-RunningInstallProcesses {
    param([string]$Dir)
    $prefix = $Dir.TrimEnd('\') + '\'
    $found = @()
    foreach ($name in @('duckx-canvas', 'duckx-app-desktop')) {
        $procs = @(Get-Process -Name $name -ErrorAction SilentlyContinue)
        foreach ($proc in $procs) {
            $path = $null
            try { $path = $proc.Path } catch { $path = $null }
            if ($path -and $path.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)) {
                $found += $proc
            }
        }
    }
    return $found
}

function Sync-AssetsDirectory {
    param([string]$Source, [string]$Dest)
    $parent = Split-Path -Parent $Dest
    $staging = Join-Path $parent "assets.new"
    $backup = Join-Path $parent "assets.old"
    if (Test-Path -LiteralPath $staging) {
        Remove-Item -LiteralPath $staging -Recurse -Force
    }
    Copy-Item -LiteralPath $Source -Destination $staging -Recurse
    if (Test-Path -LiteralPath $Dest) {
        if (Test-Path -LiteralPath $backup) {
            Remove-Item -LiteralPath $backup -Recurse -Force
        }
        Rename-Item -LiteralPath $Dest -NewName "assets.old"
        try {
            Rename-Item -LiteralPath $staging -NewName "assets"
        } catch {
            if (-not (Test-Path -LiteralPath $Dest) -and (Test-Path -LiteralPath $backup)) {
                Rename-Item -LiteralPath $backup -NewName "assets"
            }
            throw
        }
        Remove-Item -LiteralPath $backup -Recurse -Force
    } else {
        Rename-Item -LiteralPath $staging -NewName "assets"
    }
}

function Invoke-SelfTest {
    $root = Join-Path ([System.IO.Path]::GetTempPath()) ("duckx-install-selftest-" + [guid]::NewGuid().ToString("n"))
    New-Item -ItemType Directory -Force -Path $root | Out-Null
    try {
        $empty = Merge-UserPath -Existing $null -Dir "C:\Apps\Duckx"
        if (-not $empty.Added -or $empty.Path -ne "C:\Apps\Duckx") {
            throw "null PATH was not appended"
        }
        $again = Merge-UserPath -Existing "C:\Other;c:\apps\duckx" -Dir "C:\Apps\Duckx"
        if ($again.Added) {
            throw "PATH match should be case-insensitive"
        }
        $added = Merge-UserPath -Existing "C:\Other;" -Dir "C:\Apps\Duckx"
        if ($added.Path -ne "C:\Other;C:\Apps\Duckx") {
            throw "PATH append kept an empty entry: $($added.Path)"
        }

        $payload = Join-Path $root "payload"
        New-Item -ItemType Directory -Force -Path (Join-Path $payload "assets\themes") | Out-Null
        Set-Content -LiteralPath (Join-Path $payload "duckx-canvas.exe") -Value "exe" -NoNewline
        Set-Content -LiteralPath (Join-Path $payload "assets\themes\duckx-dark.json") -Value "{}" -NoNewline
        $zip = Join-Path $root "duckx-canvas-windows-x64.zip"
        & tar.exe -a -cf $zip -C $payload .
        if ($LASTEXITCODE -ne 0) { throw "self-test tar failed" }
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
        $sum = "$zip.sha256"
        $utf8 = New-Object System.Text.UTF8Encoding $false
        [System.IO.File]::WriteAllText($sum, "$hash  duckx-canvas-windows-x64.zip`n", $utf8)
        Assert-Checksum -File $zip -ChecksumFile $sum
        Test-ZipMagic -File $zip

        $extract = Join-Path $root "extract"
        New-Item -ItemType Directory -Force -Path $extract | Out-Null
        & tar.exe -xf $zip -C $extract
        if ($LASTEXITCODE -ne 0) { throw "self-test extract failed" }
        $found = Find-ReleasePayload -Root $extract
        if (-not $found -or -not $found.Exe.EndsWith("duckx-canvas.exe")) {
            throw "payload was not found at the archive root"
        }

        $nestedRoot = Join-Path $root "nested-src"
        $nested = Join-Path $nestedRoot "duckx"
        New-Item -ItemType Directory -Force -Path $nested | Out-Null
        Set-Content -LiteralPath (Join-Path $nested "duckx-app-desktop.exe") -Value "exe" -NoNewline
        $nestedExtract = Join-Path $root "nested-extract"
        New-Item -ItemType Directory -Force -Path $nestedExtract | Out-Null
        Copy-Item -LiteralPath $nested -Destination (Join-Path $nestedExtract "duckx") -Recurse
        $nestedFound = Find-ReleasePayload -Root $nestedExtract
        if (-not $nestedFound -or $nestedFound.Root -ne (Join-Path $nestedExtract "duckx")) {
            throw "nested payload was not found"
        }

        $bad = Join-Path $root "bad.sha256"
        [System.IO.File]::WriteAllText($bad, ("0" * 64) + "`n", $utf8)
        $threw = $false
        try { Assert-Checksum -File $zip -ChecksumFile $bad } catch { $threw = $true }
        if (-not $threw) { throw "checksum mismatch was accepted" }

        $install = Join-Path $root "install"
        New-Item -ItemType Directory -Force -Path $install | Out-Null
        $incoming = Join-Path $install "duckx-canvas.exe.incoming"
        Copy-Item -LiteralPath $found.Exe -Destination $incoming -Force
        Sync-AssetsDirectory -Source (Join-Path $found.Root "assets") -Dest (Join-Path $install "assets")
        Move-Item -LiteralPath $incoming -Destination (Join-Path $install "duckx-canvas.exe")
        if (-not (Test-Path -LiteralPath (Join-Path $install "assets\themes\duckx-dark.json"))) {
            throw "assets were not installed beside the executable"
        }
        $replacement = Join-Path $root "replacement-assets"
        New-Item -ItemType Directory -Force -Path (Join-Path $replacement "themes") | Out-Null
        Set-Content -LiteralPath (Join-Path $replacement "themes\duckx-light.json") -Value "{}" -NoNewline
        Sync-AssetsDirectory -Source $replacement -Dest (Join-Path $install "assets")
        if (Test-Path -LiteralPath (Join-Path $install "assets\themes\duckx-dark.json")) {
            throw "old assets folder was kept"
        }
        if (-not (Test-Path -LiteralPath (Join-Path $install "assets\themes\duckx-light.json"))) {
            throw "new assets folder was not swapped in"
        }
        if (Test-Path -LiteralPath (Join-Path $install "assets.old")) {
            throw "assets.old was left behind"
        }

        Write-Host "install.ps1 self-test passed."
    } finally {
        if (Test-Path -LiteralPath $root) {
            Remove-Item -LiteralPath $root -Recurse -Force
        }
    }
}

if ($SelfTest) {
    Invoke-SelfTest
    exit 0
}

Write-Host "Installing Duckx Canvas..."

$TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("duckx-canvas-installer-" + [guid]::NewGuid().ToString("n"))
New-Item -ItemType Directory -Force -Path $TempDir | Out-Null
try {
    if ([string]::IsNullOrWhiteSpace($ZipPath)) {
        $ZipPath = Join-Path $TempDir $AssetName
        $ChecksumPath = "$ZipPath.sha256"
        $headers = @{ "User-Agent" = "Duckx-Canvas-Installer" }
        $base = "https://github.com/$Repo/releases/latest/download"
        Write-Host "Downloading $AssetName..."
        Invoke-WebRequest -Uri "$base/$AssetName" -OutFile $ZipPath -UseBasicParsing -Headers $headers
        Invoke-WebRequest -Uri "$base/$AssetName.sha256" -OutFile $ChecksumPath -UseBasicParsing -Headers $headers
    } else {
        if (-not (Test-Path -LiteralPath $ZipPath -PathType Leaf)) {
            throw "Zip not found: $ZipPath"
        }
        $ZipPath = [System.IO.Path]::GetFullPath($ZipPath)
        if ([string]::IsNullOrWhiteSpace($ChecksumPath)) {
            $ChecksumPath = "$ZipPath.sha256"
        }
    }

    Write-Host "Checking SHA-256..."
    Test-ZipMagic -File $ZipPath
    Assert-Checksum -File $ZipPath -ChecksumFile $ChecksumPath

    $extractDir = Join-Path $TempDir "extracted"
    New-Item -ItemType Directory -Force -Path $extractDir | Out-Null
    Write-Host "Extracting..."
    & tar.exe -xf $ZipPath -C $extractDir
    if ($LASTEXITCODE -ne 0) {
        throw "Could not extract the archive (tar exit code $LASTEXITCODE)."
    }

    $payload = Find-ReleasePayload -Root $extractDir
    if (-not $payload) {
        throw "The archive has no duckx-canvas.exe."
    }

    $running = @(Get-RunningInstallProcesses -Dir $InstallDir | Where-Object { $_ })
    if ($running.Count -gt 0) {
        throw "Duckx Canvas is running from $InstallDir. Close it, then run the installer again."
    }
    $targetExe = Join-Path $InstallDir "duckx-canvas.exe"
    if (Test-FileLocked -Path $targetExe) {
        throw "duckx-canvas.exe is in use. Close Duckx Canvas, then run the installer again."
    }

    if (-not (Test-Path -LiteralPath $InstallDir)) {
        New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    }

    $incoming = Join-Path $InstallDir "duckx-canvas.exe.incoming"
    Copy-Item -LiteralPath $payload.Exe -Destination $incoming -Force
    $assetsSource = Join-Path $payload.Root "assets"
    if (Test-Path -LiteralPath $assetsSource -PathType Container) {
        Write-Host "Installing files to $InstallDir..."
        Sync-AssetsDirectory -Source $assetsSource -Dest (Join-Path $InstallDir "assets")
    } else {
        Write-Host "Archive has no assets folder. Icons and themes beside the app will be missing."
    }
    if (Test-Path -LiteralPath $targetExe) {
        Remove-Item -LiteralPath $targetExe -Force
    }
    Move-Item -LiteralPath $incoming -Destination $targetExe
    $legacyExe = Join-Path $InstallDir "duckx-app-desktop.exe"
    if (Test-Path -LiteralPath $legacyExe) {
        Remove-Item -LiteralPath $legacyExe -Force
    }

    $userPath = [Environment]::GetEnvironmentVariable("PATH", "User")
    $merged = Merge-UserPath -Existing $userPath -Dir $InstallDir
    if ($merged.Added) {
        [Environment]::SetEnvironmentVariable("PATH", $merged.Path, "User")
        Write-Host "Added $InstallDir to User PATH."
    } else {
        Write-Host "$InstallDir is already in User PATH."
    }
    if (-not ($env:Path -split ';' | Where-Object { $_.TrimEnd('\') -ieq $InstallDir.TrimEnd('\') })) {
        $env:Path = "$env:Path;$InstallDir"
    }

    $shortcutPath = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Duckx Canvas.lnk"
    $shortcutDir = Split-Path -Parent $shortcutPath
    if (-not (Test-Path -LiteralPath $shortcutDir)) {
        New-Item -ItemType Directory -Force -Path $shortcutDir | Out-Null
    }
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut($shortcutPath)
    $shortcut.TargetPath = $targetExe
    $shortcut.WorkingDirectory = $InstallDir
    $shortcut.Description = "Duckx Canvas"
    $shortcut.IconLocation = "$targetExe,0"
    $shortcut.Save()
    Write-Host "Created Start Menu shortcut."

    Write-Host ""
    Write-Host "Duckx Canvas is installed."
    Write-Host "Open a new terminal, then run: duckx-canvas"
} finally {
    $incoming = Join-Path $InstallDir "duckx-canvas.exe.incoming"
    if (Test-Path -LiteralPath $incoming) {
        Remove-Item -LiteralPath $incoming -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path -LiteralPath $TempDir) {
        Remove-Item -LiteralPath $TempDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
