#!/usr/bin/env bash
#
# install.sh — Build and install space-rs from source on Linux/macOS.
# No pre-built binaries needed — compiles natively on the target machine.
#
# Usage:
#   curl -fsSL https://github.com/Rajkumar-21/space-rs/releases/latest/download/install.sh | sh
#   curl -fsSL https://github.com/Rajkumar-21/space-rs/releases/download/v0.2.1/install.sh | sh
#
set -euo pipefail

REPO="Rajkumar-21/space-rs"
BIN_NAME="space-rs"
INSTALL_DIR="${INSTALL_DIR:-/usr/local/bin}"

fail() { echo "error: $*" >&2; exit 1; }
need_cmd() { command -v "$1" >/dev/null 2>&1 || fail "required command not found: $1"; }

echo "============================================================"
echo "  space-rs — build & install from source (Linux/macOS)"
echo "============================================================"

# ---------------------------------------------------------------------------
# 1. Detect OS
# ---------------------------------------------------------------------------
OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
case "$OS" in
  linux)   ;;
  darwin)  ;;
  *)       fail "unsupported OS: $OS (this script is for Linux/macOS)" ;;
esac

# ---------------------------------------------------------------------------
# 2. Install Rust if missing
# ---------------------------------------------------------------------------
if ! command -v cargo >/dev/null 2>&1; then
  echo ""
  echo "==> Rust not found. Installing via rustup..."
  need_cmd curl
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
  # shellcheck source=/dev/null
  . "$HOME/.cargo/env"
  export PATH="$HOME/.cargo/bin:$PATH"
else
  echo "==> Rust already installed: $(cargo --version)"
fi

# Make sure cargo is on PATH
export PATH="$HOME/.cargo/bin:$PATH"
need_cmd cargo
need_cmd rustc

echo "    cargo: $(cargo --version)"
echo "    rustc: $(rustc --version)"

# ---------------------------------------------------------------------------
# 3. Download source
# ---------------------------------------------------------------------------
TMPDIR="$(mktemp -d)"
trap 'rm -rf "$TMPDIR"' EXIT

echo ""
echo "==> Downloading source from GitHub..."

if command -v git >/dev/null 2>&1; then
  git clone --depth 1 --branch master "https://github.com/${REPO}.git" "$TMPDIR/space-rs" \
    || fail "git clone failed"
else
  need_cmd curl
  curl -fL "https://github.com/${REPO}/archive/refs/heads/master.tar.gz" \
    -o "$TMPDIR/space-rs.tar.gz" || fail "download failed"
  tar -xzf "$TMPDIR/space-rs.tar.gz" -C "$TMPDIR"
  mv "$TMPDIR"/space-rs-* "$TMPDIR/space-rs"
fi

SRC_DIR="$TMPDIR/space-rs"

# ---------------------------------------------------------------------------
# 4. Build release
# ---------------------------------------------------------------------------
echo ""
echo "==> Building release binary (this may take a few minutes)..."
(cd "$SRC_DIR" && cargo build --release --bin "$BIN_NAME") \
  || fail "cargo build failed"

# ---------------------------------------------------------------------------
# 5. Install
# ---------------------------------------------------------------------------
RELEASE_BIN="$SRC_DIR/target/release/$BIN_NAME"
if [ ! -f "$RELEASE_BIN" ]; then
  fail "built binary not found at $RELEASE_BIN"
fi

echo ""
echo "==> Installing to $INSTALL_DIR..."

if [ ! -d "$INSTALL_DIR" ]; then
  if [ "$(id -u)" -eq 0 ]; then
    mkdir -p "$INSTALL_DIR"
  else
    sudo mkdir -p "$INSTALL_DIR" || fail "cannot create $INSTALL_DIR"
  fi
fi

if [ "$(id -u)" -eq 0 ]; then
  cp "$RELEASE_BIN" "$INSTALL_DIR/$BIN_NAME"
  chmod +x "$INSTALL_DIR/$BIN_NAME"
else
  sudo cp "$RELEASE_BIN" "$INSTALL_DIR/$BIN_NAME" || fail "cannot copy to $INSTALL_DIR"
  sudo chmod +x "$INSTALL_DIR/$BIN_NAME" || fail "cannot chmod"
fi

# ---------------------------------------------------------------------------
# 6. Verify
# ---------------------------------------------------------------------------
echo ""
echo "==> Verifying..."
export PATH="$INSTALL_DIR:$PATH"
if command -v "$BIN_NAME" >/dev/null 2>&1; then
  INSTALLED_VER="$("$BIN_NAME" --version 2>/dev/null || echo "unknown")"
  echo ""
  echo "============================================================"
  echo "  ✓ space-rs $INSTALLED_VER installed successfully!"
  echo "  Location: $INSTALL_DIR/$BIN_NAME"
  echo "============================================================"
  echo ""
  echo "Usage:"
  echo "  $BIN_NAME [PATH]           # scan a directory"
  echo "  $BIN_NAME -i               # interactive drill-down TUI"
  echo "  $BIN_NAME --export html    # export a detailed report"
  echo ""
  echo "If '$BIN_NAME' is not found, add $INSTALL_DIR to your PATH:"
  echo "  export PATH=\"\$PATH:$INSTALL_DIR\""
else
  echo "✓ Installed to $INSTALL_DIR/$BIN_NAME"
  echo "   (add $INSTALL_DIR to your PATH if needed)"
fi
