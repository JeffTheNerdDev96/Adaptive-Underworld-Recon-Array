#!/usr/bin/env bash
# ==============================================================================
# Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition (Rust)
# Linux Build & User Installer (Desktop Entry + Icon + Optional Proton Hint)
# Copyright (C) 2026 JeffTheNerdDev96 — AGPL-3.0-or-later
# ==============================================================================
#
# Usage:
#   ./release/installers/install-linux.sh              # Build release & install to ~/.local
#   ./release/installers/install-linux.sh --install-deps  # Also install system dev packages (sudo)
#   ./release/installers/install-linux.sh --uninstall  # Remove installed binary & desktop entry

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
CRATE_DIR="${REPO_ROOT}/Adaptive-Underworld-Recon-Array"

BIN_DIR="${HOME}/.local/bin"
ICON_DIR="${HOME}/.local/share/icons/hicolor/256x256/apps"
APP_DIR="${HOME}/.local/share/applications"

INSTALL_DEPS=0
UNINSTALL=0

for arg in "$@"; do
    case "$arg" in
        --install-deps) INSTALL_DEPS=1 ;;
        --uninstall)    UNINSTALL=1 ;;
        -h|--help)
            echo "Usage: $0 [--install-deps] [--uninstall]"
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

if [[ "${UNINSTALL}" -eq 1 ]]; then
    echo "=== Uninstalling A.U.R.A. Standard Edition (Linux) ==="
    rm -f "${BIN_DIR}/aura"
    rm -f "${ICON_DIR}/aura.png"
    rm -f "${APP_DIR}/aura.desktop"
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "${APP_DIR}" >/dev/null 2>&1 || true
    echo "Removed binary, icon, and desktop launcher. User config (~/.config/aura) was preserved."
    exit 0
fi

echo "=== A.U.R.A. Standard Edition — Linux Installer ==="

install_linux_deps() {
    if command -v apt-get >/dev/null 2>&1; then
        echo "Installing Debian/Ubuntu build dependencies..."
        sudo apt-get update
        sudo apt-get install -y build-essential pkg-config libssl-dev libasound2-dev libgtk-3-dev libxkbcommon-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
    elif command -v dnf >/dev/null 2>&1; then
        echo "Installing Fedora/RHEL build dependencies..."
        sudo dnf install -y gcc pkgconf-pkg-config openssl-devel alsa-lib-devel gtk3-devel libxkbcommon-devel wayland-devel libxcb-devel
    elif command -v pacman >/dev/null 2>&1; then
        echo "Installing Arch Linux build dependencies..."
        sudo pacman -S --needed base-devel pkgconf openssl alsa-lib gtk3 libxkbcommon wayland libxcb
    elif command -v zypper >/dev/null 2>&1; then
        echo "Installing openSUSE build dependencies..."
        sudo zypper install -y gcc pkg-config libopenssl-devel alsa-devel gtk3-devel libxkbcommon-devel wayland-devel libxcb-devel
    else
        echo "WARNING: Unsupported package manager. Ensure OpenSSL, ALSA, GTK3, XCB/Wayland dev headers are installed."
    fi
}

if [[ "${INSTALL_DEPS}" -eq 1 ]]; then
    install_linux_deps
fi

if ! command -v cargo >/dev/null 2>&1; then
    echo "ERROR: Rust toolchain (cargo) not found." >&2
    echo "Install Rust 1.100.1+ via: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2
    exit 1
fi

echo "[1/3] Building release binary (cargo build --release)..."
(cd "${CRATE_DIR}" && cargo build --release)

BUILT_BIN="${CRATE_DIR}/target/release/aura"
if [[ ! -f "${BUILT_BIN}" ]]; then
    echo "ERROR: Expected release binary not found at ${BUILT_BIN}" >&2
    exit 1
fi

echo "[2/3] Installing binary and desktop entry to ~/.local..."
mkdir -p "${BIN_DIR}" "${ICON_DIR}" "${APP_DIR}"
install -m 755 "${BUILT_BIN}" "${BIN_DIR}/aura"

ICON_SRC="${CRATE_DIR}/assets/brand/app_icon.png"
if [[ -f "${ICON_SRC}" ]]; then
    install -m 644 "${ICON_SRC}" "${ICON_DIR}/aura.png"
fi

cat > "${APP_DIR}/aura.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=A.U.R.A. Standard Edition
Comment=Adaptive Underworld Recon Array — EVE Online Offline-First Tactical Companion
Exec=${BIN_DIR}/aura
Icon=aura
Terminal=false
Categories=Game;Utility;Network;
StartupNotify=true
EOF

command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "${APP_DIR}" >/dev/null 2>&1 || true

echo "[3/3] Checking EVE Online Proton log directory..."
PROTON_LOGS="${HOME}/.local/share/Steam/steamapps/compatdata/8500/pfx/drive_c/users/steamuser/Documents/EVE/logs"
if [[ -d "${PROTON_LOGS}" ]]; then
    echo "Detected Steam Proton EVE logs at:"
    echo "  ${PROTON_LOGS}"
    echo "Set this path in A.U.R.A. -> Settings -> EVE Logs Directory."
fi

echo ""
echo "Installation complete!"
echo "  Binary:   ${BIN_DIR}/aura"
echo "  Launcher: ${APP_DIR}/aura.desktop"
if [[ ":${PATH}:" != *":${BIN_DIR}:"* ]]; then
    echo "  Note: Add ~/.local/bin to your PATH to run 'aura' from any terminal."
fi
