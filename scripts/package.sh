#!/usr/bin/env bash
#
# package.sh — Build space-rs into OS-specific distributable packages.
#
# Auto-detects the host OS and produces the native app format for it:
#   macOS  -> .tar.gz (CLI)  +  .app bundle  +  .dmg installer
#   Windows-> .zip  (CLI .exe)  +  .msi installer  (handled by package.ps1)
#   Linux  -> .tar.gz (CLI)  +  .deb package
#
# Target machines do NOT need Rust or a compiler installed — just unpack
# and run the `space-rs` binary (or run the installer).
#
set -euo pipefail

cd "$(dirname "$0")/.."

CARGO=${CARGO:-cargo}
BIN_NAME="space-rs"
DIST_DIR="dist"
VERSION=$(grep -m1 '^version' Cargo.toml | sed 's/.*= *"\([^"]*\)".*/\1/')
RELEASE_BIN="target/release/$BIN_NAME"

HOST=$(rustc -vV | sed -n 's/^host: //p')
echo "==> Host: $HOST"
echo "==> Version: $VERSION"

case "$HOST" in
  *windows*)   OS_LABEL="windows"; EXT=".exe";  PRIMARY_EXT="zip" ;;
  *darwin*|*apple*) OS_LABEL="macos"; EXT="";   PRIMARY_EXT="tar.gz" ;;
  *linux*)      OS_LABEL="linux";   EXT="";   PRIMARY_EXT="tar.gz" ;;
  *)            OS_LABEL="$HOST";   EXT="";   PRIMARY_EXT="tar.gz" ;;
esac

echo "==> Building release binary ($BIN_NAME$EXT)..."
"$CARGO" build --release --bin "$BIN_NAME"

BIN_WITH_EXT="$BIN_NAME$EXT"
PKG_NAME="$BIN_NAME-${VERSION}-$OS_LABEL"
STAGE=$(mktemp -d -t space-rs-pkg.XXXXXX)
PKG_ROOT="$STAGE/$PKG_NAME"
mkdir -p "$PKG_ROOT"

cp "$RELEASE_BIN" "$PKG_ROOT/$BIN_WITH_EXT"
cp README.md "$PKG_ROOT/"
chmod +x "$PKG_ROOT/$BIN_WITH_EXT"

mkdir -p "$DIST_DIR"

# ---------------------------------------------------------------
# Helper: create a tar.gz or zip archive from a directory.
# ---------------------------------------------------------------
make_archive() {
  local archive_name="$1"
  local src_dir="$2"
  local base_dir
  base_dir=$(dirname "$src_dir")
  local base_name
  base_name=$(basename "$src_dir")
  case "$archive_name" in
    *.zip)
      (cd "$base_dir" && zip -r "$archive_name" "$base_name" >/dev/null)
      cp "$base_dir/$archive_name" "$DIST_DIR/"
      ;;
    *.tar.gz|*.tgz)
      (cd "$base_dir" && tar czf "$archive_name" "$base_name")
      cp "$base_dir/$archive_name" "$DIST_DIR/"
      ;;
  esac
}

# ---------------------------------------------------------------
# 1. Always produce a plain binary archive (works everywhere).
# ---------------------------------------------------------------
echo "==> Creating $PKG_NAME.$PRIMARY_EXT..."
make_archive "$PKG_NAME.$PRIMARY_EXT" "$PKG_ROOT"

# ---------------------------------------------------------------
# 2. OS-specific native installers.
# ---------------------------------------------------------------
if [ "$OS_LABEL" = "macos" ]; then
  # --- .app bundle via cargo-bundle ---
  if command -v cargo-bundle >/dev/null 2>&1; then
    echo "==> cargo-bundle found: building .app bundle..."
    "$CARGO" bundle --release 2>/dev/null || true
    APP_DIR="target/release/bundle/macos/$BIN_NAME.app"
    if [ -d "$APP_DIR" ]; then
      echo "==> Packaging .app into $PKG_NAME.app.tar.gz..."
      (cd "$PKG_ROOT/.." && tar czf "$PKG_NAME.app.tar.gz" -C target/release/bundle/macos "$BIN_NAME.app")
      cp "$PKG_ROOT/../$PKG_NAME.app.tar.gz" "$DIST_DIR/"

      # --- .dmg installer via create-dmg ---
      if command -v create-dmg >/dev/null 2>&1; then
        echo "==> create-dmg found: building .dmg installer..."
        DMG_NAME="$PKG_NAME.dmg"
        create-dmg \
          --volname "space-rs $VERSION" \
          --volicon "$APP_DIR/Contents/Resources/$BIN_NAME.icns" 2>/dev/null || true \
          --window-pos 200 120 \
          --window-size 600 300 \
          --icon-size 100 \
          --icon "$BIN_NAME.app" 100 120 \
          --hide-extension "$BIN_NAME.app" \
          --app-drop-link 450 120 \
          "$DIST_DIR/$DMG_NAME" \
          "$APP_DIR" 2>/dev/null || true
        if [ -f "$DIST_DIR/$DMG_NAME" ]; then
          echo "==> DMG created: $DMG_NAME"
        fi
      else
        echo "==> create-dmg not found: skipping .dmg (install brew install create-dmg)"
      fi
    fi
  else
    echo "==> cargo-bundle not found: skipping .app/.dmg (cargo install cargo-bundle)"
  fi
fi

if [ "$OS_LABEL" = "linux" ]; then
  # --- .deb package via cargo-deb ---
  if command -v cargo-deb >/dev/null 2>&1; then
    echo "==> cargo-deb found: building .deb package..."
    "$CARGO" deb 2>/dev/null || true
    DEB=$(find target/debian -name "*.deb" -newer "$RELEASE_BIN" 2>/dev/null | head -1 || true)
    if [ -n "$DEB" ]; then
      echo "==> DEB built: $DEB"
      cp "$DEB" "$DIST_DIR/"
    fi
  else
    echo "==> cargo-deb not found: skipping .deb (cargo install cargo-deb)"
  fi
fi

rm -rf "$STAGE"

echo
echo "==> Done. Packages in $DIST_DIR/:"
ls -1 "$DIST_DIR"
echo
echo "Target machines need NO Rust — just unpack and run:"
case "$OS_LABEL" in
  macos)
    echo "  tar xzf space-rs-$VERSION-macos.tar.gz"
    echo "  ./space-rs ~/Downloads"
    echo "  Or open space-rs-$VERSION.dmg and drag space-rs.app to Applications"
    ;;
  windows)
    echo "  Unzip space-rs-$VERSION-windows.zip"
    echo "  space-rs.exe C:\Users\You\Downloads"
    ;;
  linux)
    echo "  tar xzf space-rs-$VERSION-linux.tar.gz"
    echo "  ./space-rs ~/Downloads"
    echo "  Or install the .deb: sudo dpkg -i space-rs-$VERSION-linux.deb"
    ;;
esac
echo
echo "Cross-compile for other OSes (run on any host with rustup):"
echo "  rustup target add x86_64-pc-windows-gnu   # Windows .exe"
echo "  cargo build --release --target x86_64-pc-windows-gnu"
echo "  rustup target add x86_64-unknown-linux-gnu             # Linux"
echo "  cargo build --release --target x86_64-unknown-linux-gnu"
