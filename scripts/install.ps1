#!/usr/bin/env pwsh
# eph installer script for Windows (PowerShell)
#
# Usage:
#   irm https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.ps1 | iex
#   $env:Version="0.1.0"; irm https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.ps1 | iex
#   $env:BinDir="C:\Tools"; irm https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.ps1 | iex
#
# Options (set via environment variables or script parameters):
#   Version      Specify a version (default: latest)
#   BinDir       Specify the installation directory (default: $env:LOCALAPPDATA\Programs\eph)
#   Help         Show help message (set $env:Help="true")
#
# Environment overrides (the same ones eph's own `eph update` self-updater
# honors, so a fork and a script-installed user converge on the same bits):
#   EPH_REPO       GitHub owner/repo to install from (default: attunehq/doteph)
#   EPH_BASE_URL   Overrides the download base entirely, replacing
#                  https://github.com/<repo>/releases/download/<tag>. No tag
#                  directory is appended after it: point it at wherever the
#                  archive and checksums.txt already live (a mirror, or a
#                  local test server).

param(
    [string]$Version = $env:Version,
    [string]$BinDir = $env:BinDir,
    [switch]$Help = ($env:Help -eq "true")
)

# GitHub repository configuration
$REPO = if ($env:EPH_REPO) { $env:EPH_REPO } else { "attunehq/doteph" }
$GITHUB_RELEASES = "https://github.com/$REPO/releases"
$GITHUB_DOWNLOAD_DEFAULT = "$GITHUB_RELEASES/download"

function Write-Info {
    param([string]$Message)
    Write-Host $Message -ForegroundColor Green
}

function Write-Error-Message {
    param([string]$Message)
    Write-Host "Error: $Message" -ForegroundColor Red
    exit 1
}

function Write-Warning-Message {
    param([string]$Message)
    Write-Host "Warning: $Message" -ForegroundColor Yellow
}

function Show-Help {
    Write-Host @"
eph installer for Windows

Usage:
  irm https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.ps1 | iex
  `$env:Version="0.1.0"; irm https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.ps1 | iex
  `$env:BinDir="C:\Tools"; irm https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.ps1 | iex

Options (set via environment variables):
  Version      Specify a version (default: latest)
  BinDir       Specify the installation directory (default: `$env:LOCALAPPDATA\Programs\eph)
  Help         Show this help message (set `$env:Help="true")

Examples:
  # Install latest version
  irm https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.ps1 | iex

  # Install specific version
  `$env:Version="0.1.0"; irm https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.ps1 | iex

  # Install to custom directory
  `$env:BinDir="C:\Tools"; irm https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.ps1 | iex
"@
    exit 0
}

# Run a web request, trying again when the server is briefly unavailable (HTTP
# 408, 429, or 5xx, or no answer at all). Windows PowerShell 5.1 has no retry
# option of its own.
function Invoke-WithRetry {
    param([scriptblock]$Request)

    foreach ($delay in 1, 2, 4, 8) {
        try {
            return & $Request
        }
        catch {
            $status = [int]$_.Exception.Response.StatusCode
            if ($status -ge 400 -and $status -lt 500 -and $status -notin 408, 429) {
                throw
            }
            Start-Sleep -Seconds $delay
        }
    }
    & $Request
}

# Get the latest version number from the page GitHub redirects /releases/latest
# to, .../releases/tag/vX.Y.Z. The GitHub API would answer too, but it allows
# only 60 anonymous requests an hour from one address, which people behind a
# shared address and CI runners run out of.
function Get-LatestVersion {
    $latestUrl = "$GITHUB_RELEASES/latest"

    try {
        $response = Invoke-WithRetry {
            Invoke-WebRequest -Uri $latestUrl -UseBasicParsing -ErrorAction Stop
        }
    }
    catch {
        Write-Error-Message "Failed to look up the latest release at $latestUrl. Error: $_"
    }

    # The final address is in a different place in PowerShell 7 and in Windows
    # PowerShell 5.1.
    $finalUrl = if ($response.BaseResponse.RequestMessage) {
        $response.BaseResponse.RequestMessage.RequestUri.AbsoluteUri
    }
    else {
        $response.BaseResponse.ResponseUri.AbsoluteUri
    }

    # Without a published release, GitHub redirects to the release list instead.
    if ($finalUrl -notmatch '/releases/tag/v(.+)$') {
        Write-Error-Message "Could not find a published release at $latestUrl (it led to $finalUrl)"
    }
    return $Matches[1]
}

function Get-Platform {
    $arch = $env:PROCESSOR_ARCHITECTURE

    switch ($arch) {
        "AMD64" { return "x86_64-pc-windows-gnu" }
        "ARM64" { Write-Error-Message "Windows ARM64 is not currently supported. Please build from source or use x64 emulation." }
        default { Write-Error-Message "Unsupported architecture: $arch" }
    }
}

function Install-Binary {
    param(
        [string]$Platform,
        [string]$Version,
        [string]$InstallDir,
        [string]$TempDir
    )

    $Version = $Version -replace '^v', ''
    $archiveName = "eph-$Platform.tar.gz"
    $tag = "v$Version"
    # EPH_BASE_URL, when set, replaces the tag-scoped GitHub download URL
    # entirely (no tag directory appended), mirroring `Updater::download_base`
    # in src/update.rs so a script install and `eph update` agree on where an
    # overridden base points.
    if ($env:EPH_BASE_URL) {
        $downloadBase = $env:EPH_BASE_URL.TrimEnd('/')
    }
    else {
        $downloadBase = "$GITHUB_DOWNLOAD_DEFAULT/$tag"
    }
    $downloadUrl = "$downloadBase/$archiveName"
    $checksumsUrl = "$downloadBase/checksums.txt"

    Write-Info "Downloading eph $Version for $Platform..."

    # Create temporary directory
    $tempExtractDir = Join-Path $TempDir "eph-install-$(Get-Random)"
    New-Item -ItemType Directory -Force -Path $tempExtractDir | Out-Null

    $archivePath = Join-Path $tempExtractDir $archiveName

    try {
        # Download archive
        Invoke-WithRetry {
            Invoke-WebRequest -Uri $downloadUrl -OutFile $archivePath -UseBasicParsing -ErrorAction Stop
        }
    }
    catch {
        Write-Error-Message "Failed to download from $downloadUrl. Error: $_"
    }

    Write-Info "Verifying checksum..."

    # Download checksums
    try {
        $checksums = Invoke-WithRetry {
            Invoke-RestMethod -Uri $checksumsUrl -UseBasicParsing -ErrorAction Stop
        }
    }
    catch {
        Write-Error-Message "Could not download checksums from $checksumsUrl. Error: $_"
    }

    # Calculate hash
    try {
        $hash = (Get-FileHash -Path $archivePath -Algorithm SHA256 -ErrorAction Stop).Hash.ToLower()
    }
    catch {
        Write-Error-Message "Could not calculate checksum for $archivePath. Error: $_"
    }

    # Find expected hash
    $expectedHash = ($checksums -split "`n" | Where-Object { $_ -match $archiveName } | ForEach-Object {
        ($_ -split '\s+')[0]
    } | Select-Object -First 1)

    if ([string]::IsNullOrWhiteSpace($expectedHash)) {
        Write-Error-Message "Could not find checksum for $archiveName in $checksumsUrl"
    }

    if ($hash -ne $expectedHash.ToLower()) {
        Write-Error-Message "Checksum verification failed!`nExpected: $expectedHash`nGot: $hash"
    }

    Write-Info "Checksum verified successfully"

    Write-Info "Extracting archive..."

    # Extract archive
    try {
        # Check if tar is available (Windows 10+)
        if (Get-Command tar -ErrorAction SilentlyContinue) {
            tar -xzf $archivePath -C $tempExtractDir
        }
        else {
            Write-Error-Message "tar command not found. Please install tar or upgrade to Windows 10+"
        }
    }
    catch {
        Write-Error-Message "Failed to extract archive: $_"
    }

    # Create installation directory
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

    # Find and copy binary
    $extractedDir = Join-Path $tempExtractDir "eph-$Platform"
    $binaryPath = Join-Path $extractedDir "eph.exe"
    $targetPath = Join-Path $InstallDir "eph.exe"

    if (-not (Test-Path $binaryPath)) {
        Write-Error-Message "Binary not found in archive at $binaryPath"
    }

    Copy-Item -Force $binaryPath $targetPath

    # Cleanup
    Remove-Item -Recurse -Force $tempExtractDir

    # Add to PATH if not already present
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($userPath -notlike "*$InstallDir*") {
        Write-Info "Adding $InstallDir to PATH..."

        # Add to PATH (remove trailing semicolon if present, then add directory with semicolon)
        $newPath = $userPath.TrimEnd(';') + ";$InstallDir"
        [Environment]::SetEnvironmentVariable("Path", $newPath, "User")

        # Update current session PATH
        $env:Path += ";$InstallDir"

        Write-Info "Added to PATH"
        Write-Host ""
        Write-Warning-Message "You may need to restart your PowerShell session for PATH changes to take effect in other terminals."
        Write-Host ""
    }

    # Display version
    $installedVersion = & $targetPath --version 2>$null
    if ($LASTEXITCODE -eq 0) {
        Write-Info "Installed '$installedVersion' to '$targetPath'"
    }
    else {
        Write-Info "Installed to '$targetPath'"
    }

    Write-Host ""
    Write-Info "Installation complete!"
    Write-Host ""
    Write-Host "Run 'eph --help' to get started"
}

# Main execution
function Main {
    if ($Help) {
        Show-Help
    }

    # Set default bin directory
    if ([string]::IsNullOrEmpty($BinDir)) {
        $BinDir = Join-Path $env:LOCALAPPDATA "Programs\eph"
    }

    # Set default temp directory
    $TempDir = $env:TEMP

    # Detect platform
    $PLATFORM = Get-Platform
    Write-Info "Detected platform: $PLATFORM"

    # Get version
    if ([string]::IsNullOrEmpty($Version)) {
        $Version = Get-LatestVersion
        Write-Info "Installing latest version: $Version"
    }
    else {
        Write-Info "Installing version: $Version"
    }

    # Install
    Install-Binary -Platform $PLATFORM -Version $Version -InstallDir $BinDir -TempDir $TempDir
}

Main
