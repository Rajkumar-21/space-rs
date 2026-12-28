#!/usr/bin/env bash
#
# package.sh — Build space-rs into a distributable, OS-specific package.
#
# Auto-detects the host OS and produces the native app format for it:
#   macOS  -> .tar.gz  (+ .app bundle via cargo-bundle if available)
#   Windows-> .zip     (.exe  + .msi via cargo-wix if available)
#   Linux  -> .tar.gz  (+ .deb via cargo-deb if available)
#
# Target machines do NOT need Rust or a compiler installed — just unpack
# and run the `space-rs` binary.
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

# ---------------------------------------------------------------------------
# OS-specific app format
# ---------------------------------------------------------------------------
make_archive() {
  local archive_name="$1"   # e.g. space-rs-0.1.0-macos.tar.gz
  local src_dir="$2"        # directory to archive
  local out_dir="$3"
  case "$archive_name" in
    *.zip)
      (cd "$src_dir/.." && zip -r "$archive_name" "$(basename "$src_dir")" >/dev/null)
      cp "$src_dir/../$archive_name" "$out_dir/"
      ;;
    *.tar.gz|*.tgz)
      (cd "$src_dir/.." && tar czf "$archive_name" "$(basename "$src_dir")")
      cp "$src_dir/../$archive_name" "$out_dir/"
      ;;
  esac
}

mkdir -p "$DIST_DIR"

if command -v cargo-bundle >/dev/null 2>&1 && [ "$OS_LABEL" = "macos" ]; then
  echo "==> cargo-bundle found: building .app bundle..."
  "$CARGO" bundle --release 2>/dev/null || true
  # cargo-bundle outputs to target/release/bundle/macos/space-rs.app
  APP_DIR="target/release/bundle/macos/$BIN_NAME.app"
  if [ -d "$APP_DIR" ]; then
    echo "==> Packaging .app into $PKG_NAME.tar.gz..."
    (cd "$PKG_ROOT/.." && tar czf "$PKG_NAME.tar.gz" -C target/release/bundle/macos "$BIN_NAME.app")
    cp "$PKG_ROOT/../$PKG_NAME.tar.gz" "$DIST_DIR/"
  fi
fi

if command -v cargo-wix >/dev/null 2>&1 && [ "$OS_LABEL" = "windows" ]; then
  echo "==> cargo-wix found: building .msi installer..."
  "$CARGO" wix 2>/dev/null || true
  MSI=$(find target -name "*.msi" -newer "$RELEASE_BIN" 2>/dev/null | head -1 || true)
  if [ -n "$MSI" ]; then
    echo "==> MSI built: $MSI"
    cp "$MSI" "$DIST_DIR/"
  fi
fi

if command -v cargo-deb >/dev/null 2>&1 && [ "$OS_LABEL" = "linux" ]; then
  echo "==> cargo-deb found: building .deb package..."
  "$CARGO" deb 2>/dev/null || true
  DEB=$(find target/debian -name "*.deb" -newer "$RELEASE_BIN" 2>/dev/null | head -1 || true)
  if [ -n "$DEB" ]; then
    echo "==> DEB built: $DEB"
    cp "$DEB" "$DIST_DIR/"
  fi
fi

# Always also produce a plain binary archive (works everywhere).
echo "==> Creating $PKG_NAME.$PRIMARY_EXT..."
make_archive "$PKG_NAME.$PRIMARY_EXT" "$PKG_ROOT" "$DIST_DIR"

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
    ;;
  windows)
    echo "  Unzip space-rs-$VERSION-windows.zip"
    echo "  space-rs.exe C:\Users\You\Downloads"
    ;;
  linux)
    echo "  tar xzf space-rs-$VERSION-linux.tar.gz"
    echo "  ./space-rs ~/Downloads"
    ;;
esac
echo
echo "Cross-compile for other OSes (run on any host with rustup):"
echo "  rustup target add x86_64-pc-windows-gnu   # Windows .exe"
echo "  cargo build --release --target x86_64-pc-windows-gnu"
echo "  rustup target add x86_64-unknown-linux-gnu"
echo "  cargo build --release --target x86_64-unknown-linux-gnu"
