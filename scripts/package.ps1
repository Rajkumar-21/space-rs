# package.ps1 — Build space-rs into a distributable package on Windows.
# Produces dist/space-rs-<version>-windows.zip containing space-rs.exe + README.
# If cargo-wix is installed, also builds an .msi installer.
# Target machines do NOT need Rust installed.
#
# To build an MSI installer:  cargo install cargo-wix  ->  cargo wix
# To cross-compile from macOS/Linux: see scripts/package.sh

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

Push-Location (Split-Path -Parent $PSScriptRoot)

$CARGO = if (Get-Command cargo -ErrorAction SilentlyContinue) { "cargo" } else { "cargo.exe" }
$BIN_NAME = "space-rs"
$DIST_DIR = "dist"
$VERSION = (Select-String -Path Cargo.toml -Pattern '^version\s*=' | ForEach-Object { $_.Line -replace '.*=\s*"([^"]*)".*', '$1' } | Select-Object -First 1)
$RELEASE_BIN = "target/release/$BIN_NAME.exe"

Write-Host "==> Version: $VERSION"
Write-Host "==> Building release binary..."
& $CARGO build --release --bin $BIN_NAME

$PKG_NAME = "$BIN_NAME-$VERSION-windows"
$STAGE = [System.IO.Path]::GetTempPath() + "space-rs-pkg-" + [System.IO.Path]::GetRandomFileName()
New-Item -ItemType Directory -Path $STAGE -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $STAGE $PKG_NAME) | Out-Null

Copy-Item $RELEASE_BIN (Join-Path $STAGE $PKG_NAME "$BIN_NAME.exe")
Copy-Item README.md (Join-Path $STAGE $PKG_NAME)

New-Item -ItemType Directory -Path $DIST_DIR -Force | Out-Null
$ARCHIVE = Join-Path (Resolve-Path $DIST_DIR) "$PKG_NAME.zip"

Write-Host "==> Creating $ARCHIVE..."
Compress-Archive -Path (Join-Path $STAGE $PKG_NAME) -DestinationPath $ARCHIVE -Force

Remove-Item -Recurse -Force $STAGE

# ---------------------------------------------------------------
# Build .msi installer if cargo-wix is available.
# ---------------------------------------------------------------
if (Get-Command cargo-wix -ErrorAction SilentlyContinue) {
    Write-Host "==> cargo-wix found: building .msi installer..."
    & $CARGO wix 2>$null || true
    $MSI = Get-ChildItem -Path target -Filter "*.msi" -Recurse | Where-Object { $_.LastWriteTime -gt (Get-Item $RELEASE_BIN).LastWriteTime } | Select-Object -First 1
    if ($MSI) {
        Copy-Item $MSI.FullName (Join-Path (Resolve-Path $DIST_DIR) $MSI.Name)
        Write-Host "==> MSI created: $($MSI.Name)"
    }
} else {
    Write-Host "==> cargo-wix not found: skipping .msi (cargo install cargo-wix)"
}

Write-Host "`n==> Done. Packages in $DIST_DIR/:"
Get-ChildItem -Path $DIST_DIR | ForEach-Object { Write-Host "  $($_.Name)" }

Write-Host "`nUsage on the target machine (no Rust needed):"
Write-Host "  Unzip space-rs-$VERSION-windows.zip"
Write-Host "  space-rs.exe C:\Users\You\Downloads"
Write-Host ""
Write-Host "Or install the .msi: space-rs-$VERSION-windows.msi"
Write-Host ""
Write-Host "Cross-compile Windows from macOS/Linux:"
Write-Host "  rustup target add x86_64-pc-windows-gnu"
Write-Host "  cargo build --release --target x86_64-pc-windows-gnu"
