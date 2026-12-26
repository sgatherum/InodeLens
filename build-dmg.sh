#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
APP_BUNDLE="$SCRIPT_DIR/InodeLens.app"
DMG_OUT="$SCRIPT_DIR/InodeLens.dmg"
STAGE_DIR="/tmp/InodeLens-dmg-stage"
TMP_DMG="/tmp/InodeLens-tmp.dmg"

if [ ! -d "$APP_BUNDLE" ]; then
    echo "InodeLens.app not found; building first..."
    "$SCRIPT_DIR/build-app.sh"
fi

echo "Staging DMG contents..."
rm -rf "$STAGE_DIR" "$TMP_DMG"
mkdir -p "$STAGE_DIR"

cp -R "$APP_BUNDLE" "$STAGE_DIR/InodeLens.app"
ln -s /Applications "$STAGE_DIR/Applications"

xattr -cr "$STAGE_DIR/InodeLens.app" 2>/dev/null || true
codesign --force --deep --sign - "$STAGE_DIR/InodeLens.app" >/dev/null 2>&1 || true

echo "Creating compressed DMG..."
hdiutil create \
    -volname "InodeLens" \
    -srcfolder "$STAGE_DIR" \
    -ov \
    -format UDZO \
    "$TMP_DMG"

rm -f "$DMG_OUT"
cp "$TMP_DMG" "$DMG_OUT"
rm -rf "$STAGE_DIR" "$TMP_DMG"

echo "Done! DMG created at:"
echo "  $DMG_OUT"
ls -lh "$DMG_OUT"
