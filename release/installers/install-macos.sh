#!/usr/bin/env bash
# ==============================================================================
# Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition (Rust)
# macOS Build & Native .app Bundle Installer (~/Applications/AURA.app)
# Copyright (C) 2026 JeffTheNerdDev96 — AGPL-3.0-or-later
# ==============================================================================
#
# Usage:
#   ./release/installers/install-macos.sh             # Build & install to ~/Applications/AURA.app
#   ./release/installers/install-macos.sh --system    # Install to /Applications/AURA.app
#   ./release/installers/install-macos.sh --uninstall # Remove AURA.app

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
CRATE_DIR="${REPO_ROOT}/Adaptive-Underworld-Recon-Array"

APP_PARENT="${HOME}/Applications"
UNINSTALL=0

for arg in "$@"; do
    case "$arg" in
        --system)    APP_PARENT="/Applications" ;;
        --uninstall) UNINSTALL=1 ;;
        -h|--help)
            echo "Usage: $0 [--system] [--uninstall]"
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

APP_BUNDLE="${APP_PARENT}/AURA.app"

if [[ "${UNINSTALL}" -eq 1 ]]; then
    echo "=== Uninstalling A.U.R.A. Standard Edition (macOS) ==="
    rm -rf "${HOME}/Applications/AURA.app"
    if [[ -d "/Applications/AURA.app" ]]; then
        rm -rf "/Applications/AURA.app" || echo "Run with sudo to remove /Applications/AURA.app"
    fi
    echo "Removed AURA.app. User config (~/Library/Application Support) was preserved."
    exit 0
fi

echo "=== A.U.R.A. Standard Edition — macOS Installer ==="

if ! xcode-select -p >/dev/null 2>&1; then
    echo "ERROR: Xcode Command Line Tools are required." >&2
    echo "Install them with: xcode-select --install" >&2
    exit 1
fi

if ! command -v cargo >/dev/null 2>&1; then
    echo "ERROR: Rust toolchain (cargo) not found." >&2
    echo "Install Rust 1.100.1+ via: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2
    exit 1
fi

VERSION="$(grep -E '^version\s*=' "${CRATE_DIR}/Cargo.toml" | head -n1 | sed -E 's/.*"([^"]+)".*/\1/')"
VERSION="${VERSION:-1.0.0-beta-2}"

echo "[1/3] Building release binary (cargo build --release)..."
(cd "${CRATE_DIR}" && cargo build --release)

BUILT_BIN="${CRATE_DIR}/target/release/aura"
if [[ ! -f "${BUILT_BIN}" ]]; then
    echo "ERROR: Expected release binary not found at ${BUILT_BIN}" >&2
    exit 1
fi

echo "[2/3] Creating macOS bundle at ${APP_BUNDLE}..."
mkdir -p "${APP_PARENT}"
rm -rf "${APP_BUNDLE}"
mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Resources"

cp "${BUILT_BIN}" "${APP_BUNDLE}/Contents/MacOS/aura"
chmod 755 "${APP_BUNDLE}/Contents/MacOS/aura"

# Build native .icns from app_icon.png when sips & iconutil are available
ICON_SRC="${CRATE_DIR}/assets/brand/app_icon.png"
ICON_KEY=""
if [[ -f "${ICON_SRC}" ]]; then
    cp "${ICON_SRC}" "${APP_BUNDLE}/Contents/Resources/app_icon.png"
    if command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
        TMP_ICONSET="$(mktemp -d)/AURA.iconset"
        mkdir -p "${TMP_ICONSET}"
        for sz in 16 32 64 128 256 512; do
            sips -z "${sz}" "${sz}" "${ICON_SRC}" --out "${TMP_ICONSET}/icon_${sz}x${sz}.png" >/dev/null 2>&1 || true
            sz2=$((sz * 2))
            sips -z "${sz2}" "${sz2}" "${ICON_SRC}" --out "${TMP_ICONSET}/icon_${sz}x${sz}@2x.png" >/dev/null 2>&1 || true
        done
        if iconutil -c icns "${TMP_ICONSET}" -o "${APP_BUNDLE}/Contents/Resources/AURA.icns" >/dev/null 2>&1; then
            ICON_KEY="    <key>CFBundleIconFile</key>
    <string>AURA</string>"
        fi
        rm -rf "$(dirname "${TMP_ICONSET}")"
    fi
fi

cat > "${APP_BUNDLE}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>A.U.R.A. Standard Edition</string>
    <key>CFBundleDisplayName</key>
    <string>A.U.R.A.</string>
    <key>CFBundleIdentifier</key>
    <string>com.jeffthenerddev96.aura.standard</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleExecutable</key>
    <string>aura</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSMicrophoneUsageDescription</key>
    <string>A.U.R.A. uses the microphone for built-in Mumble VOIP fleet communications.</string>
${ICON_KEY}
</dict>
</plist>
EOF

echo "[3/3] Checking EVE Online log directory..."
EVE_LOGS="${HOME}/Documents/EVE/logs"
if [[ -d "${EVE_LOGS}" ]]; then
    echo "Detected EVE Online logs at: ${EVE_LOGS}"
fi

echo ""
echo "Installation complete!"
echo "  App Bundle: ${APP_BUNDLE}"
echo "  Launch with: open \"${APP_BUNDLE}\""
