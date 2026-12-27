# Installs Duckx Canvas (GUI + CLI) or Duckx CLI only for the current user.
#
# By default, downloads duckx-canvas-windows-x64.zip plus its .sha256 from
# the latest GitHub release, checks the hash, and copies duckx-canvas.exe,
# duckx-cli.exe, assets/, built-in-plugins/, and license/notice files into %USERPROFILE%\.duckx-canvas\bin.
# That folder stays writable so the in-app updater can replace the executable.
#
# With -CliOnly, downloads duckx-cli-windows-x64.zip (or extracts duckx-cli.exe
# from -ZipPath) and installs duckx-cli.exe, license/notice files, and the User PATH entry.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File install.ps1
#   powershell -ExecutionPolicy Bypass -File install.ps1 -CliOnly
#   powershell -ExecutionPolicy Bypass -File install.ps1 -Version v0.5.4
#   powershell -ExecutionPolicy Bypass -File install.ps1 -ZipPath dist\duckx-canvas-windows-x64.zip
#   powershell -ExecutionPolicy Bypass -File install.ps1 -InstallDir D:\Tools\DuckxCanvas
#   powershell -ExecutionPolicy Bypass -File install.ps1 -SelfTest

param(
    [string]$ZipPath,
    [string]$ChecksumPath,
    [string]$InstallDir,
    [string]$Version,
    [switch]$CliOnly,
    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$Repo = "Manuree/Duckx-Canvas"
$AssetName = if ($CliOnly) { "duckx-cli-windows-x64.zip" } else { "duckx-canvas-windows-x64.zip" }
$LicenseFiles = @("LICENSE", "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.md")
if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    $InstallDir = Join-Path $HOME ".duckx-canvas\bin"
}
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)

function Resolve-DownloadBaseUrl {
    param(
        [string]$RepoName,
        [AllowNull()][string]$ReleaseVersion
    )
    if ([string]::IsNullOrWhiteSpace($ReleaseVersion)) {
        return "https://github.com/$RepoName/releases/latest/download"
    }
    $trimmed = $ReleaseVersion.Trim()
    if ($trimmed -match '[/\\\s]') {
        throw "Invalid version tag: $ReleaseVersion"
    }
    $tag = if ($trimmed -match '^[vV]') { "v" + $trimmed.Substring(1) } else { "v$trimmed" }
    if ($tag.Length -lt 2) {
        throw "Invalid version tag: $ReleaseVersion"
    }
    return "https://github.com/$RepoName/releases/download/$tag"
}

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

function Get-SearchRoots {
    param([string]$Root)
    $roots = @($Root)
    $roots += @(Get-ChildItem -LiteralPath $Root -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -ne '__MACOSX' } |
        Sort-Object Name |
        ForEach-Object { $_.FullName })
    return $roots
}

function Find-ReleasePayload {
    param([string]$Root)
    $names = @('duckx-canvas.exe', 'duckx-app-desktop.exe')
    foreach ($dir in (Get-SearchRoots -Root $Root)) {
        foreach ($name in $names) {
            $candidate = Join-Path $dir $name
            if (Test-Path -LiteralPath $candidate -PathType Leaf) {
                return @{ Root = $dir; Exe = $candidate }
            }
        }
    }
    return $null
}

function Find-CliPayload {
    param([string]$Root)
    foreach ($dir in (Get-SearchRoots -Root $Root)) {
        $candidate = Join-Path $dir 'duckx-cli.exe'
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            return @{ Root = $dir; Exe = $candidate }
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

function Remove-StaleDebugCliBinary {
    param(
        [string]$RepoRoot,
        [string]$ReferenceExe
    )
    if ([string]::IsNullOrWhiteSpace($RepoRoot) -or -not (Test-Path -LiteralPath (Join-Path $RepoRoot "Cargo.toml") -PathType Leaf)) {
        return
    }
    $debugExe = Join-Path $RepoRoot "target\debug\duckx-cli.exe"
    if (-not (Test-Path -LiteralPath $debugExe -PathType Leaf)) {
        return
    }
    if (-not (Test-Path -LiteralPath $ReferenceExe -PathType Leaf)) {
        return
    }
    try {
        $debugTime = (Get-Item -LiteralPath $debugExe).LastWriteTimeUtc
        $refTime = (Get-Item -LiteralPath $ReferenceExe).LastWriteTimeUtc
        if ($debugTime -lt $refTime) {
            Remove-Item -LiteralPath $debugExe -Force -ErrorAction SilentlyContinue
            $debugPdb = Join-Path $RepoRoot "target\debug\duckx-cli.pdb"
            if (Test-Path -LiteralPath $debugPdb -PathType Leaf) {
                Remove-Item -LiteralPath $debugPdb -Force -ErrorAction SilentlyContinue
            }
            Write-Host "Removed stale debug binary: $debugExe"
        }
    } catch {
        # Best-effort cleanup only.
    }
}

function Get-RunningInstallProcesses {
    param(
        [string]$Dir,
        [string[]]$ProcessNames = @('duckx-canvas', 'duckx-app-desktop', 'duckx-cli')
    )
    $prefix = $Dir.TrimEnd('\') + '\'
    $found = @()
    foreach ($name in $ProcessNames) {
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

function Install-StagedBinary {
    param([string]$SourceExe, [string]$DestExe)
    $incoming = "$DestExe.incoming"
    if (Test-Path -LiteralPath $incoming) {
        Remove-Item -LiteralPath $incoming -Force
    }
    Copy-Item -LiteralPath $SourceExe -Destination $incoming -Force
    if (Test-Path -LiteralPath $DestExe) {
        Remove-Item -LiteralPath $DestExe -Force
    }
    Move-Item -LiteralPath $incoming -Destination $DestExe
}

function Sync-LicenseFiles {
    param([string]$SourceRoot, [string]$DestDir)
    foreach ($name in $LicenseFiles) {
        $src = Join-Path $SourceRoot $name
        if (Test-Path -LiteralPath $src -PathType Leaf) {
            Copy-Item -LiteralPath $src -Destination (Join-Path $DestDir $name) -Force
        }
    }
}

function Sync-DirectoryAtomic {
    param([string]$Source, [string]$Dest)
    $parent = Split-Path -Parent $Dest
    $leaf = Split-Path -Leaf $Dest
    $staging = Join-Path $parent "$leaf.new"
    $backup = Join-Path $parent "$leaf.old"
    if (Test-Path -LiteralPath $staging) {
        Remove-Item -LiteralPath $staging -Recurse -Force
    }
    Copy-Item -LiteralPath $Source -Destination $staging -Recurse
    if (Test-Path -LiteralPath $Dest) {
        if (Test-Path -LiteralPath $backup) {
            Remove-Item -LiteralPath $backup -Recurse -Force
        }
        Rename-Item -LiteralPath $Dest -NewName "$leaf.old"
        try {
            Rename-Item -LiteralPath $staging -NewName $leaf
        } catch {
            if (-not (Test-Path -LiteralPath $Dest) -and (Test-Path -LiteralPath $backup)) {
                Rename-Item -LiteralPath $backup -NewName $leaf
            }
            throw
        }
        Remove-Item -LiteralPath $backup -Recurse -Force
    } else {
        Rename-Item -LiteralPath $staging -NewName $leaf
    }
}

function Sync-AssetsDirectory {
    param([string]$Source, [string]$Dest)
    Sync-DirectoryAtomic -Source $Source -Dest $Dest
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

        $latestUrl = Resolve-DownloadBaseUrl -RepoName "Manuree/Duckx-Canvas" -ReleaseVersion $null
        if ($latestUrl -ne "https://github.com/Manuree/Duckx-Canvas/releases/latest/download") {
            throw "unexpected latest URL: $latestUrl"
        }
        $bareTagUrl = Resolve-DownloadBaseUrl -RepoName "Manuree/Duckx-Canvas" -ReleaseVersion "0.5.4"
        if ($bareTagUrl -ne "https://github.com/Manuree/Duckx-Canvas/releases/download/v0.5.4") {
            throw "unexpected bare tag URL: $bareTagUrl"
        }
        $vTagUrl = Resolve-DownloadBaseUrl -RepoName "Manuree/Duckx-Canvas" -ReleaseVersion "V0.5.4"
        if ($vTagUrl -ne "https://github.com/Manuree/Duckx-Canvas/releases/download/v0.5.4") {
            throw "unexpected v-prefixed tag URL: $vTagUrl"
        }

        $payload = Join-Path $root "payload"
        New-Item -ItemType Directory -Force -Path (Join-Path $payload "assets\themes") | Out-Null
        New-Item -ItemType Directory -Force -Path (Join-Path $payload "built-in-plugins\hello_plugin") | Out-Null
        Set-Content -LiteralPath (Join-Path $payload "duckx-canvas.exe") -Value "exe" -NoNewline
        Set-Content -LiteralPath (Join-Path $payload "duckx-cli.exe") -Value "cli" -NoNewline
        Set-Content -LiteralPath (Join-Path $payload "assets\themes\duckx-dark.json") -Value "{}" -NoNewline
        Set-Content -LiteralPath (Join-Path $payload "built-in-plugins\hello_plugin\__init__.py") -Value "v1" -NoNewline
        foreach ($name in $LicenseFiles) {
            Set-Content -LiteralPath (Join-Path $payload $name) -Value "license-$name" -NoNewline
        }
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
        $foundCliFromFull = Find-CliPayload -Root $extract
        if (-not $foundCliFromFull -or -not $foundCliFromFull.Exe.EndsWith("duckx-cli.exe")) {
            throw "cli payload was not found inside full archive"
        }

        $cliPayloadDir = Join-Path $root "cli-payload"
        New-Item -ItemType Directory -Force -Path $cliPayloadDir | Out-Null
        Set-Content -LiteralPath (Join-Path $cliPayloadDir "duckx-cli.exe") -Value "cli-only" -NoNewline
        foreach ($name in $LicenseFiles) {
            Set-Content -LiteralPath (Join-Path $cliPayloadDir $name) -Value "cli-license-$name" -NoNewline
        }
        $cliZip = Join-Path $root "duckx-cli-windows-x64.zip"
        & tar.exe -a -cf $cliZip -C $cliPayloadDir .
        if ($LASTEXITCODE -ne 0) { throw "self-test cli tar failed" }
        $cliHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $cliZip).Hash.ToLowerInvariant()
        $cliSum = "$cliZip.sha256"
        [System.IO.File]::WriteAllText($cliSum, "$cliHash  duckx-cli-windows-x64.zip`n", $utf8)
        Assert-Checksum -File $cliZip -ChecksumFile $cliSum
        $cliExtract = Join-Path $root "cli-extract"
        New-Item -ItemType Directory -Force -Path $cliExtract | Out-Null
        & tar.exe -xf $cliZip -C $cliExtract
        if ($LASTEXITCODE -ne 0) { throw "self-test cli extract failed" }
        $foundCli = Find-CliPayload -Root $cliExtract
        if (-not $foundCli -or -not $foundCli.Exe.EndsWith("duckx-cli.exe")) {
            throw "cli payload was not found at cli archive root"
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
        Sync-AssetsDirectory -Source (Join-Path $found.Root "assets") -Dest (Join-Path $install "assets")
        Sync-DirectoryAtomic -Source (Join-Path $found.Root "built-in-plugins") -Dest (Join-Path $install "built-in-plugins")
        Install-StagedBinary -SourceExe $found.Exe -DestExe (Join-Path $install "duckx-canvas.exe")
        Install-StagedBinary -SourceExe $foundCliFromFull.Exe -DestExe (Join-Path $install "duckx-cli.exe")
        Sync-LicenseFiles -SourceRoot $found.Root -DestDir $install
        if (-not (Test-Path -LiteralPath (Join-Path $install "assets\themes\duckx-dark.json"))) {
            throw "assets were not installed beside the executable"
        }
        if (-not (Test-Path -LiteralPath (Join-Path $install "built-in-plugins\hello_plugin\__init__.py"))) {
            throw "built-in-plugins were not installed beside the executable"
        }
        if (-not (Test-Path -LiteralPath (Join-Path $install "duckx-cli.exe"))) {
            throw "duckx-cli.exe was not installed beside duckx-canvas.exe"
        }
        foreach ($name in $LicenseFiles) {
            if (-not (Test-Path -LiteralPath (Join-Path $install $name) -PathType Leaf)) {
                throw "license/notice file was not installed: $name"
            }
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
        $replacementPlugins = Join-Path $root "replacement-plugins"
        New-Item -ItemType Directory -Force -Path (Join-Path $replacementPlugins "hello_plugin") | Out-Null
        Set-Content -LiteralPath (Join-Path $replacementPlugins "hello_plugin\__init__.py") -Value "v2" -NoNewline
        Sync-DirectoryAtomic -Source $replacementPlugins -Dest (Join-Path $install "built-in-plugins")
        $installedPluginVal = [System.IO.File]::ReadAllText((Join-Path $install "built-in-plugins\hello_plugin\__init__.py"))
        if ($installedPluginVal -ne "v2") {
            throw "new built-in-plugins folder was not swapped in"
        }
        if (Test-Path -LiteralPath (Join-Path $install "built-in-plugins.old")) {
            throw "built-in-plugins.old was left behind"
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

if ($CliOnly) {
    Write-Host "Installing Duckx CLI..."
} else {
    Write-Host "Installing Duckx Canvas..."
}

$TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("duckx-canvas-installer-" + [guid]::NewGuid().ToString("n"))
New-Item -ItemType Directory -Force -Path $TempDir | Out-Null
try {
    if ([string]::IsNullOrWhiteSpace($ZipPath)) {
        $ZipPath = Join-Path $TempDir $AssetName
        $ChecksumPath = "$ZipPath.sha256"
        $headers = @{ "User-Agent" = "Duckx-Canvas-Installer" }
        $base = Resolve-DownloadBaseUrl -RepoName $Repo -ReleaseVersion $Version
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

    $targetExe = Join-Path $InstallDir "duckx-canvas.exe"
    $targetCliExe = Join-Path $InstallDir "duckx-cli.exe"
    $installedCli = $false

    if ($CliOnly) {
        $cliPayload = Find-CliPayload -Root $extractDir
        if (-not $cliPayload) {
            throw "The archive has no duckx-cli.exe."
        }

        $running = @(Get-RunningInstallProcesses -Dir $InstallDir -ProcessNames @('duckx-cli') | Where-Object { $_ })
        if ($running.Count -gt 0) {
            throw "duckx-cli is running from $InstallDir (such as an MCP server). Close it, then run the installer again."
        }
        if (Test-FileLocked -Path $targetCliExe) {
            throw "duckx-cli.exe is in use. Close any running duckx-cli or MCP server processes, then run the installer again."
        }

        if (-not (Test-Path -LiteralPath $InstallDir)) {
            New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
        }

        Write-Host "Installing duckx-cli.exe to $InstallDir..."
        Install-StagedBinary -SourceExe $cliPayload.Exe -DestExe $targetCliExe
        Sync-LicenseFiles -SourceRoot $cliPayload.Root -DestDir $InstallDir
        $installedCli = $true
    } else {
        $payload = Find-ReleasePayload -Root $extractDir
        if (-not $payload) {
            throw "The archive has no duckx-canvas.exe."
        }

        $running = @(Get-RunningInstallProcesses -Dir $InstallDir -ProcessNames @('duckx-canvas', 'duckx-app-desktop', 'duckx-cli') | Where-Object { $_ })
        if ($running.Count -gt 0) {
            throw "Duckx Canvas or duckx-cli is running from $InstallDir. Close Duckx Canvas and any running duckx-cli / MCP server processes, then run the installer again."
        }
        if (Test-FileLocked -Path $targetExe) {
            throw "duckx-canvas.exe is in use. Close Duckx Canvas, then run the installer again."
        }
        if (Test-FileLocked -Path $targetCliExe) {
            throw "duckx-cli.exe is in use. Close any running duckx-cli or MCP server processes, then run the installer again."
        }

        if (-not (Test-Path -LiteralPath $InstallDir)) {
            New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
        }

        $assetsSource = Join-Path $payload.Root "assets"
        if (Test-Path -LiteralPath $assetsSource -PathType Container) {
            Write-Host "Installing files to $InstallDir..."
            Sync-AssetsDirectory -Source $assetsSource -Dest (Join-Path $InstallDir "assets")
        } else {
            Write-Host "Archive has no assets folder. Icons and themes beside the app will be missing."
        }
        $builtinPluginsSource = Join-Path $payload.Root "built-in-plugins"
        if (Test-Path -LiteralPath $builtinPluginsSource -PathType Container) {
            Sync-DirectoryAtomic -Source $builtinPluginsSource -Dest (Join-Path $InstallDir "built-in-plugins")
        }
        Install-StagedBinary -SourceExe $payload.Exe -DestExe $targetExe
        $cliSource = Join-Path $payload.Root "duckx-cli.exe"
        if (Test-Path -LiteralPath $cliSource -PathType Leaf) {
            Install-StagedBinary -SourceExe $cliSource -DestExe $targetCliExe
            $installedCli = $true
        }
        Sync-LicenseFiles -SourceRoot $payload.Root -DestDir $InstallDir
        $legacyExe = Join-Path $InstallDir "duckx-app-desktop.exe"
        if (Test-Path -LiteralPath $legacyExe) {
            Remove-Item -LiteralPath $legacyExe -Force
        }
    }

    if ($installedCli) {
        Remove-StaleDebugCliBinary -RepoRoot $PSScriptRoot -ReferenceExe $targetCliExe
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

    if (-not $CliOnly) {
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
    }

    Write-Host ""
    if ($CliOnly) {
        Write-Host "Duckx CLI is installed."
        Write-Host "Open a new terminal, then run: duckx-cli --help"
    } else {
        Write-Host "Duckx Canvas is installed."
        Write-Host "Open a new terminal, then run: duckx-canvas"
        if ($installedCli) {
            Write-Host "CLI / MCP server is also available: duckx-cli --help"
        }
    }
} finally {
    foreach ($stale in @("duckx-canvas.exe.incoming", "duckx-cli.exe.incoming")) {
        $incoming = Join-Path $InstallDir $stale
        if (Test-Path -LiteralPath $incoming) {
            Remove-Item -LiteralPath $incoming -Force -ErrorAction SilentlyContinue
        }
    }
    if (Test-Path -LiteralPath $TempDir) {
        Remove-Item -LiteralPath $TempDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
