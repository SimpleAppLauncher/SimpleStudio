#!/usr/bin/env bash
# Build a distributable SimpleStudio.app, .dmg, and .pkg without the tauri CLI.
#
# Usage:
#   ./scripts/build_macos_release.sh
#   CODESIGN_IDENTITY="Developer ID Application: ..." ./scripts/build_macos_release.sh
#
# The default is an ad-hoc signature. It runs locally, but Gatekeeper will still
# warn because the build is not notarized.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

APP_NAME="SimpleStudio"
BUNDLE_ID="ai.simple-studio.macos"
VERSION="$(python3 -c 'import json; print(json.load(open("tauri.conf.json"))["version"])')"
DIST="$ROOT/dist"
APP="$DIST/$APP_NAME.app"
DMG="$DIST/$APP_NAME-$VERSION.dmg"
PKG="$DIST/$APP_NAME-$VERSION.pkg"

if [[ ! -f icons/icon.icns ]]; then
  python3 scripts/make_icon.py
  iconutil -c icns icons/icon.iconset -o icons/icon.icns
fi

# Bundle llama-server so a downloaded GGUF model can run without a separate
# LM Studio install. The archive is ~41 MB and stays well inside the budget.
LLAMA_DIR="${LLAMA_DIR:-$ROOT/assets/llama}"
if [[ ! -x "$LLAMA_DIR/llama-server" ]]; then
  echo "Fetching llama-server for the app bundle..."
  DEST="$LLAMA_DIR" "$ROOT/scripts/fetch_llama.sh" >/dev/null
fi

cargo build --release

rm -rf "$DIST"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/simple-studio "$APP/Contents/MacOS/$APP_NAME"
cp icons/icon.icns "$APP/Contents/Resources/icon.icns"
mkdir -p "$APP/Contents/Resources/llama"
cp "$LLAMA_DIR/llama-server" "$APP/Contents/Resources/llama/llama-server"
cp "$LLAMA_DIR"/*.dylib "$APP/Contents/Resources/llama/"
if [[ -f "$LLAMA_DIR/LICENSE" ]]; then
  cp "$LLAMA_DIR/LICENSE" "$APP/Contents/Resources/llama/LICENSE"
fi

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>$APP_NAME</string>
  <key>CFBundleIconFile</key><string>icon.icns</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <key>CFBundleDisplayName</key><string>$APP_NAME</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppTransportSecurity</key>
  <dict>
    <key>NSAllowsLocalNetworking</key><true/>
  </dict>
  <key>NSHumanReadableCopyright</key><string>Copyright © 2026 SimpleStudio contributors</string>
</dict>
</plist>
PLIST

IDENTITY="${CODESIGN_IDENTITY:--}"
if [[ "$IDENTITY" == "-" ]]; then
  codesign --force --deep --sign - --timestamp=none "$APP"
else
  codesign --force --deep --sign "$IDENTITY" --options runtime --timestamp "$APP"
fi
codesign --verify --deep --strict --verbose=2 "$APP"

# DMG: app plus an Applications shortcut for drag-and-drop install.
STAGE="$DIST/dmg-stage"
rm -rf "$STAGE"
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create \
  -volname "$APP_NAME" \
  -srcfolder "$STAGE" \
  -ov \
  -format UDZO \
  "$DMG" >/dev/null
rm -rf "$STAGE"

# PKG: component package that installs into /Applications.
PKG_ROOT="$DIST/pkg-root"
rm -rf "$PKG_ROOT"
mkdir -p "$PKG_ROOT"
cp -R "$APP" "$PKG_ROOT/"
pkgbuild \
  --root "$PKG_ROOT" \
  --identifier "$BUNDLE_ID" \
  --version "$VERSION" \
  --install-location /Applications \
  "$PKG" >/dev/null
rm -rf "$PKG_ROOT"

MAX_BYTES=$((500 * 1024 * 1024))
for path in "$APP" "$DMG" "$PKG"; do
  if [[ -d "$path" ]]; then
    bytes="$(du -sk "$path" | awk '{print $1 * 1024}')"
  else
    bytes="$(stat -f%z "$path")"
  fi
  if (( bytes >= MAX_BYTES )); then
    echo "error: $path is $((bytes / 1024 / 1024)) MB, over the 500 MB budget" >&2
    exit 1
  fi
done

# DMG integrity + local checksums. PKG itself stays unsigned; the app inside
# is ad-hoc signed and nothing is Apple-notarized.
hdiutil verify "$DMG" >/dev/null
(
  cd "$DIST"
  shasum -a 256 "${DMG##*/}" "${PKG##*/}" "$APP_NAME.app/Contents/MacOS/$APP_NAME" > SHA256SUMS.txt
  shasum -a 256 -c SHA256SUMS.txt
)

echo
echo "Built:"
echo "  app: $APP"
echo "  dmg: $DMG"
echo "  pkg: $PKG"
echo "  checksums: $DIST/SHA256SUMS.txt"
echo "  signing: ad-hoc app; unsigned PKG; no Apple notarization"
echo
du -sh "$APP" "$DMG" "$PKG"
