#!/bin/bash
# Makes the Mac app, its .zip (updates) and .dmg (first install).  installer/mac.sh <program> <arm64|x64> <version> <out folder>
set -euo pipefail
cd "$(dirname "$0")/.."
BIN=$1 ARCH=$2 V=$3 OUT=$4
# the name it had since 0.1: an update or a new download takes the place of the old one
APP="$OUT/stage/Relay Session Manager.app"
rm -rf "$OUT/stage"; mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/Relay"; chmod 755 "$APP/Contents/MacOS/Relay"
cp assets/icon/icon.icns "$APP/Contents/Resources/icon.icns"
cat > "$APP/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Relay</string>
  <key>CFBundleDisplayName</key><string>Relay</string>
  <key>CFBundleIdentifier</key><string>io.github.relay-session-manager</string>
  <key>CFBundleExecutable</key><string>Relay</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$V</string>
  <key>CFBundleVersion</key><string>$V</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSDesktopFolderUsageDescription</key><string>Sessions work in the folders you choose.</string>
  <key>NSDocumentsFolderUsageDescription</key><string>Sessions work in the folders you choose.</string>
  <key>NSDownloadsFolderUsageDescription</key><string>Sessions work in the folders you choose.</string>
</dict></plist>
P
plutil -lint "$APP/Contents/Info.plist"
codesign --force --sign - "$APP"
codesign --verify --strict --verbose=2 "$APP"
ditto -c -k --sequesterRsrc --keepParent "$APP" "$OUT/Relay-Mac-$ARCH-$V.zip"
ln -s /Applications "$OUT/stage/Applications"
hdiutil create -volname Relay -srcfolder "$OUT/stage" -ov -format UDZO "$OUT/Relay-Mac-$ARCH-$V.dmg"
