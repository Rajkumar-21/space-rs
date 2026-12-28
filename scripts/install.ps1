# install.ps1 — Install space-rs on Windows (no Rust required).
#
# Usage (PowerShell):
#   iwr -useb https://github.com/Rajkumar-21/space-rs/releases/latest/download/install.ps1 | iex
#   iwr -useb https://github.com/Rajkumar-21/space-rs/releases/download/v0.1.3/install.ps1 | iex -v v0.1.3
#
[CmdletBinding()]
param(
  [string]$Version = ""
)

$ErrorActionPreference = "Stop"

$REPO = "Rajkumar-21/space-rs"
$BIN_NAME = "space-rs"
$INSTALL_DIR = if ($env:ProgramFiles) { Join-Path $env:ProgramFiles "space-rs" } else { "C:\Program Files\space-rs" }

Write-Host "==> space-rs installer (Windows)" -ForegroundColor Cyan
Write-Host "    Repo:    $REPO"

# ---------------------------------------------------------------------------
# Resolve version
# ---------------------------------------------------------------------------
if ([string]::IsNullOrWhiteSpace($Version)) {
  try {
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/${REPO}/releases/latest" -TimeoutSec 30
    $Version = $release.tag_name
  } catch {
    Write-Error "could not determine latest release version"
    exit 1
  }
}

# Strip leading 'v' if present
$Tag = $Version -replace '^v', ''

# Determine architecture
$ARCH = [Environment]::Is64BitOperatingSystem ? "x86_64" : "x86"

$ASSET_NAME = "${BIN_NAME}-${Tag}-windows.zip"
$DOWNLOAD_URL = "https://github.com/${REPO}/releases/download/${Version}/${ASSET_NAME}"

Write-Host "    Version: $Version"
Write-Host "    Arch:    $ARCH"
Write-Host "    Install: $INSTALL_DIR"
Write-Host "    URL:     $DOWNLOAD_URL"

# ---------------------------------------------------------------------------
# Download
# ---------------------------------------------------------------------------
$TEMP_DIR = Join-Path $env:TEMP "space-rs-install-$(Get-Random)"
New-Item -ItemType Directory -Path $TEMP_DIR -Force | Out-Null

try {
  Write-Host "==> Downloading $ASSET_NAME..." -ForegroundColor Cyan
  Invoke-WebRequest -Uri $DOWNLOAD_URL -OutFile (Join-Path $TEMP_DIR $ASSET_NAME) -TimeoutSec 120

  Write-Host "==> Extracting..." -ForegroundColor Cyan
  Expand-Archive -Path (Join-Path $TEMP_DIR $ASSET_NAME) -DestinationPath $TEMP_DIR -Force

  # Find the exe inside the archive
  $EXE_PATH = Get-ChildItem -Path $TEMP_DIR -Filter "${BIN_NAME}.exe" -Recurse | Select-Object -First 1
  if (-not $EXE_PATH) {
    throw "could not find ${BIN_NAME}.exe in archive"
  }

  # ---------------------------------------------------------------------------
  # Install
  # ---------------------------------------------------------------------------
  Write-Host "==> Installing to $INSTALL_DIR..." -ForegroundColor Cyan

  if (-not (Test-Path $INSTALL_DIR)) {
    New-Item -ItemType Directory -Path $INSTALL_DIR -Force | Out-Null
  }

  $DEST_EXE = Join-Path $INSTALL_DIR "${BIN_NAME}.exe"
  Copy-Item -Path $EXE_PATH.FullName -Destination $DEST_EXE -Force

  # ---------------------------------------------------------------------------
  # Add to PATH (user level)
  # ---------------------------------------------------------------------------
  $currentPath = [Environment]::GetEnvironmentVariable("PATH", "User")
  $pathEntries = $currentPath -split ';' | Where-Object { $_ -ne "" }
  if ($pathEntries -notcontains $INSTALL_DIR) {
    $newPath = ($pathEntries + $INSTALL_DIR) -join ';'
    [Environment]::SetEnvironmentVariable("PATH", $newPath, "User")
    Write-Host "    Added $INSTALL_DIR to your PATH (user level)." -ForegroundColor Green
    Write-Host "    Please restart your terminal or run: refreshenv" -ForegroundColor Yellow
  } else {
    Write-Host "    $INSTALL_DIR is already in your PATH." -ForegroundColor Green
  }

  # ---------------------------------------------------------------------------
  # Verify
  # ---------------------------------------------------------------------------
  Write-Host "==> Verifying installation..." -ForegroundColor Cyan
  try {
    $installedVer = & $DEST_EXE --version 2>$null
    if (-not $installedVer) { $installedVer = "unknown" }
    Write-Host ""
    Write-Host "✓ space-rs $installedVer installed successfully to $DEST_EXE" -ForegroundColor Green
    Write-Host ""
    Write-Host "Usage: space-rs [PATH]        # scan a directory" -ForegroundColor Green
    Write-Host "       space-rs -i            # interactive drill-down" -ForegroundColor Green
    Write-Host "       space-rs --export html # export a report" -ForegroundColor Green
  } catch {
    Write-Host ""
    Write-Host "✓ space-rs installed to $DEST_EXE" -ForegroundColor Green
    Write-Host "   Run: & '$DEST_EXE' [PATH]" -ForegroundColor Green
  }
} finally {
  Remove-Item -Recurse -Force $TEMP_DIR -ErrorAction SilentlyContinue
}
