# Removes the per-user Duckx Canvas install created by install.ps1.
#
# Deletes %USERPROFILE%\.duckx-canvas\bin (including duckx-canvas.exe,
# duckx-cli.exe, assets/, and license/notice files), the Start Menu shortcut, and the User PATH
# entry. Settings under %APPDATA%\Duckx\DuckxCanvas are left in place.
# The parent .duckx-canvas folder is removed only when it is empty afterward.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File uninstall.ps1

param(
    [string]$InstallDir,
    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'

if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    $InstallDir = Join-Path $HOME ".duckx-canvas\bin"
}
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)

function Remove-UserPathEntry {
    param([AllowNull()][string]$Existing, [string]$Dir)
    $normalized = $Dir.TrimEnd('\')
    if ([string]::IsNullOrWhiteSpace($Existing)) {
        return @{ Path = $null; Removed = $false }
    }
    $removed = $false
    $kept = @()
    foreach ($part in @($Existing -split ';')) {
        if ([string]::IsNullOrWhiteSpace($part)) { continue }
        if ($part.TrimEnd('\') -ieq $normalized) {
            $removed = $true
            continue
        }
        $kept += $part
    }
    $path = if ($kept.Count -eq 0) { $null } else { $kept -join ';' }
    return @{ Path = $path; Removed = $removed }
}

function Get-RunningInstallProcesses {
    param([string]$Dir)
    $prefix = $Dir.TrimEnd('\') + '\'
    $found = @()
    foreach ($name in @('duckx-canvas', 'duckx-app-desktop', 'duckx-cli')) {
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

function Invoke-SelfTest {
    $untouched = Remove-UserPathEntry -Existing $null -Dir "C:\Apps\Duckx"
    if ($untouched.Removed -or $null -ne $untouched.Path) {
        throw "null PATH should stay unset"
    }
    $kept = Remove-UserPathEntry -Existing "C:\Other;C:\Apps\Duckx" -Dir "D:\Elsewhere"
    if ($kept.Removed -or $kept.Path -ne "C:\Other;C:\Apps\Duckx") {
        throw "unrelated PATH entries were changed: $($kept.Path)"
    }
    $cleared = Remove-UserPathEntry -Existing "c:\apps\duckx" -Dir "C:\Apps\Duckx"
    if (-not $cleared.Removed -or $null -ne $cleared.Path) {
        throw "sole PATH entry was not removed"
    }
    $rest = Remove-UserPathEntry -Existing "C:\Other;C:\Apps\Duckx;" -Dir "C:\Apps\Duckx"
    if (-not $rest.Removed -or $rest.Path -ne "C:\Other") {
        throw "PATH removal left empty entries: $($rest.Path)"
    }
    Write-Host "uninstall.ps1 self-test passed."
}

if ($SelfTest) {
    Invoke-SelfTest
    exit 0
}

Write-Host "Uninstalling Duckx Canvas..."

$running = @(Get-RunningInstallProcesses -Dir $InstallDir | Where-Object { $_ })
if ($running.Count -gt 0) {
    throw "Duckx Canvas or duckx-cli is running from $InstallDir. Close it (including any running MCP server), then run the uninstaller again."
}

$appRoot = Split-Path -Parent $InstallDir
if ((Split-Path -Leaf $InstallDir) -eq "bin" -and (Test-Path -LiteralPath $InstallDir)) {
    Write-Host "Removing $InstallDir..."
    Remove-Item -LiteralPath $InstallDir -Recurse -Force
    Write-Host "Removed application files."
} elseif (Test-Path -LiteralPath $InstallDir) {
    Write-Host "Removing $InstallDir..."
    Remove-Item -LiteralPath $InstallDir -Recurse -Force
    Write-Host "Removed application files."
} else {
    Write-Host "Application directory not found."
}

if ((Split-Path -Leaf $InstallDir) -eq "bin" -and (Test-Path -LiteralPath $appRoot)) {
    $remaining = @(Get-ChildItem -LiteralPath $appRoot -Force -ErrorAction SilentlyContinue)
    if ($remaining.Count -eq 0) {
        Remove-Item -LiteralPath $appRoot -Force
    } else {
        Write-Host "Left $appRoot in place because it still has other files."
    }
}

$shortcutPath = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Duckx Canvas.lnk"
if (Test-Path -LiteralPath $shortcutPath) {
    Remove-Item -LiteralPath $shortcutPath -Force
    Write-Host "Removed Start Menu shortcut."
} else {
    Write-Host "Start Menu shortcut not found."
}

$userPath = [Environment]::GetEnvironmentVariable("PATH", "User")
$updated = Remove-UserPathEntry -Existing $userPath -Dir $InstallDir
if ($updated.Removed) {
    [Environment]::SetEnvironmentVariable("PATH", $updated.Path, "User")
    Write-Host "Removed $InstallDir from User PATH."
} else {
    Write-Host "$InstallDir was not in User PATH."
}

Write-Host ""
Write-Host "Duckx Canvas has been uninstalled."
Write-Host "Settings in $env:APPDATA\Duckx\DuckxCanvas were left in place."
