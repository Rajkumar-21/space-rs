# install.ps1 — Build and install space-rs from source on Windows.
# No pre-built binaries needed — compiles natively on the target machine.
#
# Usage (PowerShell):
#   iwr -useb https://github.com/Rajkumar-21/space-rs/releases/latest/download/install.ps1 | iex
#   iwr -useb https://github.com/Rajkumar-21/space-rs/releases/download/v0.2.1/install.ps1 | iex
#

[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"

$REPO   = "Rajkumar-21/space-rs"
$BIN_NAME = "space-rs"
$INSTALL_DIR = if ($env:ProgramFiles) { Join-Path $env:ProgramFiles "space-rs" } else { "C:\Program Files\space-rs" }

Write-Host "============================================================" -ForegroundColor Cyan
Write-Host "  space-rs — build & install from source (Windows)" -ForegroundColor Cyan
Write-Host "============================================================" -ForegroundColor Cyan

# ---------------------------------------------------------------------------
# 1. Install Rust if missing
# ---------------------------------------------------------------------------
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Host ""
    Write-Host "==> Rust not found. Installing via rustup..." -ForegroundColor Cyan

    $rustupUrl = "https://win.rustup.rs/x86_64-pc-windows-gnu"
    $rustupInstaller = Join-Path $env:TEMP "rustup-init.exe"

    try {
        Invoke-WebRequest -Uri $rustupUrl -OutFile $rustupInstaller -TimeoutSec 120
        # Install rustup silently (accept defaults)
        & $rustupInstaller -y --profile minimal | Out-Null
    } catch {
        Write-Error "failed to download or run rustup installer"
        exit 1
    }

    # Add cargo to PATH for this session
    $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
} else {
    Write-Host "==> Rust already installed: $(cargo --version 2>$null | Select-Object -First 1)" -ForegroundColor Green
}

# Ensure cargo is on PATH (covers both fresh installs and pre-existing Rust).
$cargoDir = Join-Path $env:USERPROFILE ".cargo\bin"
if (Test-Path $cargoDir) {
    $env:PATH = "$cargoDir;$env:PATH"
}

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Error "cargo not found. Please install Rust (https://rustup.rs/) and try again."
    exit 1
}

# Verify the existing toolchain can actually build before we download sources.
try {
    Write-Host "    cargo: $(cargo --version)" -ForegroundColor Green
    Write-Host "    rustc: $(rustc --version)" -ForegroundColor Green
    $rustVer = rustc --version 2>$null
    if (-not $rustVer -or $rustVer -notmatch "1\.[0-9]+") {
        Write-Error "Rust toolchain seems broken or too old. Run 'rustup update' and try again."
        exit 1
    }
} catch {
    Write-Error "Rust toolchain check failed: $_"
    exit 1
}

# ---------------------------------------------------------------------------
# 2. Download source
# ---------------------------------------------------------------------------
Write-Host ""
Write-Host "==> Downloading source from GitHub..." -ForegroundColor Cyan

$TEMP_DIR = Join-Path $env:TEMP "space-rs-install-$(Get-Random)"
New-Item -ItemType Directory -Path $TEMP_DIR -Force | Out-Null

try {
    if (Get-Command git -ErrorAction SilentlyContinue) {
        Write-Host "    Cloning repository..." -ForegroundColor Green
        git clone --depth 1 --branch master "https://github.com/${REPO}.git" (Join-Path $TEMP_DIR "space-rs") | Out-Null
    } else {
        Write-Host "    git not found, downloading source archive..." -ForegroundColor Yellow
        $archiveUrl = "https://github.com/${REPO}/archive/refs/heads/master.tar.gz"
        $archivePath = Join-Path $TEMP_DIR "space-rs.tar.gz"
        Invoke-WebRequest -Uri $archiveUrl -OutFile $archivePath -TimeoutSec 120

        # Expand tar.gz (Windows 10+ has tar built-in)
        tar -xzf $archivePath -C $TEMP_DIR
        $extracted = Get-ChildItem -Path $TEMP_DIR -Filter "space-rs-*" -Directory | Select-Object -First 1
        Move-Item -Path $extracted.FullName -Destination (Join-Path $TEMP_DIR "space-rs")
    }

    $SRC_DIR = Join-Path $TEMP_DIR "space-rs"
} catch {
    Write-Error "failed to download source: $_"
    exit 1
}

# ---------------------------------------------------------------------------
# 3. Build release
# ---------------------------------------------------------------------------
Write-Host ""
Write-Host "==> Building release binary (this may take several minutes)..." -ForegroundColor Cyan

try {
    & cargo build --release --bin $BIN_NAME -WorkingDirectory $SRC_DIR
} catch {
    Write-Error "cargo build failed: $_"
    exit 1
}

# ---------------------------------------------------------------------------
# 4. Install
# ---------------------------------------------------------------------------
$RELEASE_BIN = Join-Path $SRC_DIR "target\release\${BIN_NAME}.exe"
if (-not (Test-Path $RELEASE_BIN)) {
    Write-Error "built binary not found at $RELEASE_BIN"
    exit 1
}

# Get the version of the newly built binary.
try {
    $NEW_VER = (& $RELEASE_BIN --version 2>$null | Select-Object -First 1).ToString().Trim()
    if (-not $NEW_VER) { $NEW_VER = "unknown" }
} catch {
    $NEW_VER = "unknown"
}

# Check for an existing installation.
$EXISTING_VER = ""
$DEST_EXE = Join-Path $INSTALL_DIR "${BIN_NAME}.exe"
if (Test-Path $DEST_EXE) {
    try {
        $EXISTING_VER = (& $DEST_EXE --version 2>$null | Select-Object -First 1).ToString().Trim()
        if (-not $EXISTING_VER) { $EXISTING_VER = "unknown" }
    } catch {
        $EXISTING_VER = "unknown"
    }
}

Write-Host ""
Write-Host "==> Installing to $INSTALL_DIR..." -ForegroundColor Cyan

if (-not (Test-Path $INSTALL_DIR)) {
    New-Item -ItemType Directory -Path $INSTALL_DIR -Force | Out-Null
}

# Handle install vs upgrade.
$SKIP_INSTALL = $false
if ($EXISTING_VER -and $EXISTING_VER -ne "unknown") {
    if ($EXISTING_VER -eq $NEW_VER) {
        Write-Host "    space-rs $EXISTING_VER is already installed — skipping (same version)." -ForegroundColor Yellow
        $SKIP_INSTALL = $true
    } else {
        Write-Host "    Upgrading space-rs: $EXISTING_VER → $NEW_VER" -ForegroundColor Cyan
        # Back up the old binary before overwriting.
        $TS = Get-Date -Format "yyyyMMdd-HHmmss"
        $BACKUP = Join-Path $INSTALL_DIR "${BIN_NAME}.bak.$TS.exe"
        try {
            Copy-Item -Path $DEST_EXE -Destination $BACKUP -Force -ErrorAction Stop
            Write-Host "    Old binary backed up to: $BACKUP" -ForegroundColor Green
        } catch {
            Write-Host "    Warning: could not back up old binary: $_" -ForegroundColor Yellow
        }
    }
} else {
    Write-Host "    Installing space-rs $NEW_VER (fresh install)." -ForegroundColor Cyan
}

if (-not $SKIP_INSTALL) {
    Copy-Item -Path $RELEASE_BIN -Destination $DEST_EXE -Force
}

# ---------------------------------------------------------------------------
# 5. Add to PATH (user level)
# ---------------------------------------------------------------------------
$currentPath = [Environment]::GetEnvironmentVariable("PATH", "User")
$pathEntries = @($currentPath -split ';' | Where-Object { $_ -ne "" })

if ($pathEntries -notcontains $INSTALL_DIR) {
    $newPath = ($pathEntries + $INSTALL_DIR) -join ';'
    [Environment]::SetEnvironmentVariable("PATH", $newPath, "User")
    Write-Host "    Added $INSTALL_DIR to your PATH (user level)." -ForegroundColor Green
    Write-Host "    Please restart your terminal or run: refreshenv" -ForegroundColor Yellow
} else {
    Write-Host "    $INSTALL_DIR is already in your PATH." -ForegroundColor Green
}

# ---------------------------------------------------------------------------
# 6. Verify
# ---------------------------------------------------------------------------
Write-Host ""
Write-Host "==> Verifying installation..." -ForegroundColor Cyan

if ($SKIP_INSTALL) {
    Write-Host ""
    Write-Host "============================================================" -ForegroundColor Green
    Write-Host "  ✓ space-rs $EXISTING_VER already installed (no change needed)." -ForegroundColor Green
    Write-Host "  Location: $DEST_EXE" -ForegroundColor Green
    Write-Host "============================================================" -ForegroundColor Green
} else {
    try {
        $installedVer = & $DEST_EXE --version 2>$null | Select-Object -First 1
        if (-not $installedVer) { $installedVer = "unknown" }
        Write-Host ""
        Write-Host "============================================================" -ForegroundColor Green
        Write-Host "  ✓ space-rs $installedVer installed successfully!" -ForegroundColor Green
        Write-Host "  Location: $DEST_EXE" -ForegroundColor Green
        Write-Host "============================================================" -ForegroundColor Green
        echo ""
        echo "Usage:"
        echo "  space-rs [PATH]           # scan a directory"
        echo "  space-rs -i               # interactive drill-down TUI"
        echo "  space-rs --export html    # export a detailed report"
    } catch {
        Write-Host ""
        Write-Host "✓ space-rs installed to $DEST_EXE" -ForegroundColor Green
        Write-Host "   Run: & '$DEST_EXE' [PATH]" -ForegroundColor Green
    }
}
