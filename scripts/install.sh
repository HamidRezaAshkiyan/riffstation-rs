#!/usr/bin/env bash
set -euo pipefail

REPO="HamidRezaAshkiyan/riffstation-rs"
APP_NAME="Riffstation-rs.app"
INSTALL_DIR="/Applications"

ARCH="$(uname -m)"
if [ "$ARCH" = "arm64" ]; then
  ASSET_FILTER="aarch64.dmg"
else
  ASSET_FILTER="x64.dmg"
fi

echo "Fetching latest Riffstation-rs release for macOS ($ARCH)..."
RELEASE_JSON="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest")"
DMG_URL="$(printf '%s' "$RELEASE_JSON" | grep -Eo "https://github.com/${REPO}/releases/download/[^\"]*${ASSET_FILTER}" | head -n 1 || true)"

if [ -z "$DMG_URL" ]; then
  DMG_URL="$(printf '%s' "$RELEASE_JSON" | grep -Eo "https://github.com/${REPO}/releases/download/[^\"]*\.dmg" | head -n 1 || true)"
fi

if [ -z "$DMG_URL" ]; then
  echo "Error: Could not find a .dmg asset in the latest release of ${REPO}." >&2
  exit 1
fi

TMP_DMG="$(mktemp -t riffstation-rs-XXXXXX).dmg"
MOUNT_DIR="$(mktemp -d -t riffstation-mount-XXXXXX)"

cleanup() {
  hdiutil detach "$MOUNT_DIR" -quiet 2>/dev/null || true
  rm -f "$TMP_DMG"
  rmdir "$MOUNT_DIR" 2>/dev/null || true
}
trap cleanup EXIT

echo "Downloading ${DMG_URL}..."
curl -fL --progress-bar "$DMG_URL" -o "$TMP_DMG"

echo "Mounting disk image..."
hdiutil attach "$TMP_DMG" -nobrowse -readonly -mountpoint "$MOUNT_DIR" -quiet

echo "Installing ${APP_NAME} to ${INSTALL_DIR}..."
rm -rf "${INSTALL_DIR}/${APP_NAME}"
ditto "${MOUNT_DIR}/${APP_NAME}" "${INSTALL_DIR}/${APP_NAME}"
xattr -dr com.apple.quarantine "${INSTALL_DIR}/${APP_NAME}" 2>/dev/null || true

echo "Installed ${INSTALL_DIR}/${APP_NAME} successfully!"
