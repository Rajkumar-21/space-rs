#!/usr/bin/env bash
#
# install.sh — Install space-rs on Linux or macOS (no Rust required).
#
# Usage:
#   curl -fsSL https://github.com/Rajkumar-21/space-rs/releases/latest/download/install.sh | sh
#   curl -fsSL https://github.com/Rajkumar-21/space-rs/releases/download/v0.1.3/install.sh | sh -s -- v0.1.3
#
set -euo pipefail

REPO="Rajkumar-21/space-rs"
BIN_NAME="space-rs"
INSTALL_DIR="${INSTALL_DIR:-/usr/local/bin}"

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------
fail() {
  echo "error: $*" >&2
  exit 1
}

need_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    fail "required command not found: $1"
  fi
}

# ---------------------------------------------------------------------------
# Detect OS & architecture
# ---------------------------------------------------------------------------
OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
ARCH="$(uname -m)"

case "$OS" in
  linux)   OS_LABEL="linux" ;;
  darwin)  OS_LABEL="macos" ;;
  *)       fail "unsupported operating system: $OS" ;;
esac

case "$ARCH" in
  x86_64|amd64)   ARCH_LABEL="x86_64" ;;
  aarch64|arm64)  ARCH_LABEL="aarch64" ;;
  *)              fail "unsupported architecture: $ARCH" ;;
esac

# ---------------------------------------------------------------------------
# Resolve version
# ---------------------------------------------------------------------------
VERSION="${1:-}"
if [ -z "$VERSION" ]; then
  need_cmd curl
  VERSION="$(curl -fsS "https://api.github.com/repos/${REPO}/releases/latest" \
    | grep '"tag_name":' \
    | sed -E 's/.*"([^"]+)".*/\1/' 2>/dev/null)" \
    || fail "could not determine latest release version"
fi

# Strip leading 'v' if present for filename matching, but keep it for the URL tag
TAG="${VERSION#v}"

# ---------------------------------------------------------------------------
# Determine the asset filename
# ---------------------------------------------------------------------------
case "$OS_LABEL" in
  macos)
    ASSET_NAME="${BIN_NAME}-${TAG}-macos.tar.gz"
    ;;
  linux)
    ASSET_NAME="${BIN_NAME}-${TAG}-linux.tar.gz"
    ;;
esac

DOWNLOAD_URL="https://github.com/${REPO}/releases/download/${VERSION}/${ASSET_NAME}"

echo "==> space-rs installer"
echo "    Repo:    ${REPO}"
echo "    Version: ${VERSION}"
echo "    OS:      ${OS_LABEL}"
echo "    Arch:    ${ARCH_LABEL}"
echo "    Install: ${INSTALL_DIR}"
echo "    URL:     ${DOWNLOAD_URL}"

# ---------------------------------------------------------------------------
# Download & install
# ---------------------------------------------------------------------------
TMPDIR="$(mktemp -d)"
trap 'rm -rf "$TMPDIR"' EXIT

need_cmd curl
need_cmd tar

echo "==> Downloading ${ASSET_NAME}..."
curl -fL --progress-bar -o "$TMPDIR/$ASSET_NAME" "$DOWNLOAD_URL" \
  || fail "download failed: $DOWNLOAD_URL"

echo "==> Extracting..."
tar -xzf "$TMPDIR/$ASSET_NAME" -C "$TMPDIR"

# Find the binary inside the archive
BIN_PATH=""
for candidate in "$TMPDIR/${BIN_NAME}-${TAG}-${OS_LABEL}/${BIN_NAME}" \
                 "$TMPDIR/${BIN_NAME}" \
                 "$TMPDIR/${BIN_NAME}-${TAG}-${OS_LABEL}/${BIN_NAME}${EXT}"; do
  if [ -f "$candidate" ]; then
    BIN_PATH="$candidate"
    break
  fi
done

if [ -z "$BIN_PATH" ]; then
  fail "could not find ${BIN_NAME} binary in archive"
fi

# ---------------------------------------------------------------------------
# Install
# ---------------------------------------------------------------------------
echo "==> Installing to ${INSTALL_DIR}..."

if [ ! -d "$INSTALL_DIR" ]; then
  if [ "$(id -u)" -eq 0 ]; then
    mkdir -p "$INSTALL_DIR"
  else
    sudo mkdir -p "$INSTALL_DIR" || fail "cannot create ${INSTALL_DIR}"
  fi
fi

if [ "$(id -u)" -eq 0 ]; then
  cp "$BIN_PATH" "$INSTALL_DIR/${BIN_NAME}"
  chmod +x "$INSTALL_DIR/${BIN_NAME}"
else
  sudo cp "$BIN_PATH" "$INSTALL_DIR/${BIN_NAME}" || fail "cannot copy to ${INSTALL_DIR}"
  sudo chmod +x "$INSTALL_DIR/${BIN_NAME}" || fail "cannot chmod ${INSTALL_DIR}/${BIN_NAME}"
fi

# ---------------------------------------------------------------------------
# Verify
# ---------------------------------------------------------------------------
echo "==> Verifying installation..."
if command -v "${BIN_NAME}" >/dev/null 2>&1; then
  INSTALLED_VERSION="$(${BIN_NAME} --version 2>/dev/null || echo "unknown")"
  echo ""
  echo "✓ space-rs ${INSTALLED_VERSION} installed successfully to ${INSTALL_DIR}/${BIN_NAME}"
  echo ""
  echo "Usage: ${BIN_NAME} [PATH]        # scan a directory"
  echo "       ${BIN_NAME} -i            # interactive drill-down"
  echo "       ${BIN_NAME} --export html # export a report"
else
  echo ""
  echo "✓ space-rs installed to ${INSTALL_DIR}/${BIN_NAME}"
  echo "   Note: ${INSTALL_DIR} may not be in your PATH. Add it:"
  echo "   export PATH=\"\$PATH:${INSTALL_DIR}\""
fi
