#!/usr/bin/env sh
# DebridRelay Linux Installer (AppImage + desktop entry)
# Usage: curl -fsSL https://raw.githubusercontent.com/AbdullahAlsubhi/DebridRelay/main/install.sh | sh
set -eu

REPO="AbdullahAlsubhi/DebridRelay"
API_URL="https://api.github.com/repos/${REPO}/releases/latest"
INSTALL_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
ICON_DIR="${HOME}/.local/share/icons/hicolor/256x256/apps"
BIN_PATH="${INSTALL_DIR}/debridrelay"

printf '\n  DebridRelay Installer (Linux x86_64)\n  https://github.com/%s\n\n' "$REPO"

ARCH="$(uname -m)"
if [ "$ARCH" != "x86_64" ] && [ "$ARCH" != "amd64" ]; then
  printf '  [!] Prebuilt Linux AppImage currently targets x86_64 (detected: %s).\n' "$ARCH" >&2
  exit 1
fi

for tool in curl sha256sum; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    printf '  [!] Required command not found: %s\n' "$tool" >&2
    exit 1
  fi
done

printf '  --> Checking latest release...\n'
RELEASE_JSON="$(curl -fsSL -H 'Accept: application/vnd.github+json' -H 'User-Agent: DebridRelay-Installer' "$API_URL")"
TAG="$(printf '%s' "$RELEASE_JSON" | grep -oE '"tag_name"[[:space:]]*:[[:space:]]*"[^"]+"' | head -n 1 | cut -d'"' -f4)"
APPIMAGE_URL="$(printf '%s' "$RELEASE_JSON" | grep -oE '"browser_download_url"[[:space:]]*:[[:space:]]*"[^"]+\.AppImage"' | head -n 1 | cut -d'"' -f4)"
SUMS_URL="$(printf '%s' "$RELEASE_JSON" | grep -oE '"browser_download_url"[[:space:]]*:[[:space:]]*"[^"]+SHA256SUMS\.txt"' | head -n 1 | cut -d'"' -f4 || true)"

if [ -z "$APPIMAGE_URL" ]; then
  printf '  [!] Could not find Linux AppImage in release %s.\n' "${TAG:-latest}" >&2
  exit 1
fi

APPIMAGE_NAME="$(basename "$APPIMAGE_URL")"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

printf '  --> Downloading %s (%s)...\n' "$APPIMAGE_NAME" "$TAG"
curl -fL --progress-bar "$APPIMAGE_URL" -o "${TMP_DIR}/${APPIMAGE_NAME}"

if [ -n "$SUMS_URL" ]; then
  printf '  --> Verifying SHA-256 checksum...\n'
  curl -fsSL "$SUMS_URL" -o "${TMP_DIR}/SHA256SUMS.txt"
  EXPECTED="$(grep -F " ${APPIMAGE_NAME}" "${TMP_DIR}/SHA256SUMS.txt" | awk '{print $1}' | head -n 1 || true)"
  if [ -n "$EXPECTED" ]; then
    ACTUAL="$(sha256sum "${TMP_DIR}/${APPIMAGE_NAME}" | awk '{print $1}')"
    if [ "$ACTUAL" != "$EXPECTED" ]; then
      printf '  [!] SHA-256 checksum mismatch! Aborting.\n' >&2
      exit 1
    fi
    printf '  [OK] SHA-256 verified\n'
  fi
fi

mkdir -p "$INSTALL_DIR" "$APP_DIR" "$ICON_DIR"
mv "${TMP_DIR}/${APPIMAGE_NAME}" "$BIN_PATH"
chmod +x "$BIN_PATH"

curl -fsSL "https://raw.githubusercontent.com/${REPO}/main/docs/images/logo.png" -o "${ICON_DIR}/debridrelay.png" 2>/dev/null || true

cat > "${APP_DIR}/debridrelay.desktop" <<EOF
[Desktop Entry]
Name=DebridRelay
Comment=Debrid search, cloud manager & multi-connection download manager
Exec=${BIN_PATH} %U
Icon=debridrelay
Terminal=false
Type=Application
Categories=Network;Utility;
MimeType=x-scheme-handler/magnet;application/x-bittorrent;
EOF

printf '\n  [OK] DebridRelay %s installed to %s\n' "$TAG" "$BIN_PATH"
printf '       Run "debridrelay" (ensure ~/.local/bin is in your PATH) or launch from your app menu.\n\n'
