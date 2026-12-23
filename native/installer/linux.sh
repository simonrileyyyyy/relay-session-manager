#!/bin/bash
# Makes the AppImage.  installer/linux.sh <program> <version> <out folder>   (LINUXDEPLOY: the linuxdeploy AppImage)
set -euo pipefail
cd "$(dirname "$0")/.."
BIN=$(realpath "$1") V=$2; mkdir -p "$3"; OUT=$(realpath "$3")
W=$(mktemp -d)
cp "$BIN" "$W/relay-native"
cp assets/icon/icon.png "$W/relay-native.png"
# the file's name is the window's app id, so the dock finds the icon
cat > "$W/relay-native.desktop" <<D
[Desktop Entry]
Type=Application
Name=Relay
Comment=Run and organise Claude Code and other coding agents
Exec=relay-native
Icon=relay-native
Categories=Development;
Terminal=false
StartupWMClass=relay-native
D
export APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 LDAI_OUTPUT="$OUT/Relay-Linux-$V.AppImage"
cd "$W"
"$LINUXDEPLOY" --appdir AppDir --executable relay-native --desktop-file relay-native.desktop --icon-file relay-native.png --output appimage
chmod +x "$LDAI_OUTPUT"; ls -la "$OUT" AppDir/usr/lib
