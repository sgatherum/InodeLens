#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
APP_BUNDLE="$SCRIPT_DIR/InodeLens.app"
CLI_DIR="$SCRIPT_DIR/bin"
CLI_OUT="$CLI_DIR/inodelens"
TARGET_DIR="/tmp/InodeLens-target"
ICON_WORK="/tmp/InodeLens-icon"

echo "Building InodeLens (Release)..."
SRC_STAGE="/tmp/InodeLens-src-stage"
rm -rf "$SRC_STAGE"
mkdir -p "$SRC_STAGE"
cp -R "$SCRIPT_DIR/Cargo.toml" "$SCRIPT_DIR/src" "$SCRIPT_DIR/proofs" "$SRC_STAGE/"
if [ -f "$SCRIPT_DIR/Cargo.lock" ]; then cp -f "$SCRIPT_DIR/Cargo.lock" "$SRC_STAGE/Cargo.lock"; fi
(cd "$SRC_STAGE" && CARGO_TARGET_DIR="$TARGET_DIR" cargo build --release)
rm -rf "$SRC_STAGE"

RELEASE_BIN="$TARGET_DIR/release/inodelens"

echo "Generating macOS AppIcon.icns..."
rm -rf "$ICON_WORK"
mkdir -p "$ICON_WORK/AppIcon.iconset"

python3 - "$ICON_WORK/base_1024.png" <<'PY'
import math, struct, sys, zlib

out_path = sys.argv[1]
W = H = 512
cx = cy = (W - 1) * 0.5
max_r = W * 0.43
mid_r = W * 0.295
in_r = W * 0.155

rows = []
for y in range(H):
    dy = y - cy
    ny = (abs(dy) / (H * 0.465)) ** 4.3
    row = bytearray([0]) # PNG filter type 0
    for x in range(W):
        dx = x - cx
        nx = (abs(dx) / (W * 0.465)) ** 4.3
        if nx + ny > 1.0:
            row.extend((0, 0, 0, 0))
            continue
        dist = math.hypot(dx, dy)
        col = (23, 27, 35, 255)
        if in_r <= dist <= max_r:
            ang = (math.degrees(math.atan2(dx, -dy)) + 360.0) % 360.0
            is_gap = (ang % 90.0) < 2.2 or abs(dist - mid_r) < 4.0
            if not is_gap:
                if dist < mid_r:
                    if ang < 150.0:
                        col = (228, 155, 58, 255)
                    elif ang < 265.0:
                        col = (67, 158, 146, 255)
                    else:
                        col = (212, 101, 86, 255)
                else:
                    if ang < 110.0:
                        col = (242, 178, 84, 255)
                    elif ang < 210.0:
                        col = (79, 134, 198, 255)
                    elif ang < 305.0:
                        col = (136, 171, 92, 255)
                    else:
                        col = (198, 120, 148, 255)
        elif dist < in_r - 4.0:
            col = (36, 42, 54, 255)
        row.extend(col)
    rows.append(bytes(row))

raw = b"".join(rows)
def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xffffffff)

png = (
    b"\x89PNG\r\n\x1a\n"
    + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 6, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(raw, 6))
    + chunk(b"IEND", b"")
)
with open(out_path, "wb") as f:
    f.write(png)
PY

for sz in 16 32 128 256 512; do
    sips -z "$sz" "$sz" "$ICON_WORK/base_1024.png" --out "$ICON_WORK/AppIcon.iconset/icon_${sz}x${sz}.png" >/dev/null
    sz2=$((sz * 2))
    sips -z "$sz2" "$sz2" "$ICON_WORK/base_1024.png" --out "$ICON_WORK/AppIcon.iconset/icon_${sz}x${sz}@2x.png" >/dev/null
done
iconutil -c icns "$ICON_WORK/AppIcon.iconset" -o "$ICON_WORK/AppIcon.icns"

echo "Packaging $APP_BUNDLE..."
APP_STAGE="/tmp/InodeLens-app-stage/InodeLens.app"
rm -rf "/tmp/InodeLens-app-stage" "$APP_BUNDLE"
mkdir -p "$APP_STAGE/Contents/MacOS" "$APP_STAGE/Contents/Resources" "$CLI_DIR"

cp -f "$RELEASE_BIN" "$APP_STAGE/Contents/MacOS/InodeLens"
cp -f "$RELEASE_BIN" "$CLI_OUT"
cp -f "$ICON_WORK/AppIcon.icns" "$APP_STAGE/Contents/Resources/AppIcon.icns"
mkdir -p "$APP_STAGE/Contents/Resources/proofs"
cp -R "$SCRIPT_DIR/proofs/lean-toolchain" "$SCRIPT_DIR/proofs/lakefile.lean" "$SCRIPT_DIR/proofs/InodeLensProofs.lean" "$SCRIPT_DIR/proofs/Main.lean" "$SCRIPT_DIR/proofs/Oracle.lean" "$SCRIPT_DIR/proofs/README.md" "$SCRIPT_DIR/proofs/InodeLensProofs" "$APP_STAGE/Contents/Resources/proofs/"
chmod +x "$APP_STAGE/Contents/MacOS/InodeLens" "$CLI_OUT"
rm -rf "$ICON_WORK"

cat > "$APP_STAGE/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleExecutable</key>
    <string>InodeLens</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>com.local.InodeLens</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>InodeLens</string>
    <key>CFBundleDisplayName</key>
    <string>InodeLens</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>1.0.0</string>
    <key>CFBundleVersion</key>
    <string>1</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSDesktopFolderUsageDescription</key>
    <string>InodeLens scans your folders so you can visualize and manage disk usage.</string>
    <key>NSDocumentsFolderUsageDescription</key>
    <string>InodeLens scans your folders so you can visualize and manage disk usage.</string>
    <key>NSDownloadsFolderUsageDescription</key>
    <string>InodeLens scans your folders so you can visualize and manage disk usage.</string>
    <key>NSRemovableVolumesUsageDescription</key>
    <string>InodeLens scans and relocates storage across external and mounted volumes.</string>
</dict>
</plist>
PLIST

xattr -cr "$APP_STAGE" 2>/dev/null || true
codesign --force --deep --sign - "$APP_STAGE"
ditto --noextattr --norsrc "$APP_STAGE" "$APP_BUNDLE"
rm -rf "/tmp/InodeLens-app-stage"

echo "Done!"
echo "  App: $APP_BUNDLE"
echo "  CLI: $CLI_OUT"
