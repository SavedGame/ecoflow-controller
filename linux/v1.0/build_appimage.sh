#!/usr/bin/env bash
set -euo pipefail

# Сборка EcoFlow Controller v1.0 (Linux x86_64 AppImage)
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

APP_NAME="ecoflow_controller_v1"
OUT_APPIMAGE="EcoFlow_Controller_v1.0_x86_64.AppImage"
APPDIR="$SCRIPT_DIR/AppDir"

echo "==> [1/4] Running unit tests..."
cargo test

echo "==> [2/4] Building release binary..."
cargo build --release

BIN_PATH="$SCRIPT_DIR/target/release/$APP_NAME"
if [[ ! -f "$BIN_PATH" ]]; then
    echo "ERROR: Release binary not found at $BIN_PATH" >&2
    exit 1
fi

echo "==> [3/4] Assembling AppDir..."
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" \
         "$APPDIR/usr/share/applications" \
         "$APPDIR/usr/share/icons/hicolor/128x128/apps"

cp "$BIN_PATH" "$APPDIR/usr/bin/$APP_NAME"
chmod +x "$APPDIR/usr/bin/$APP_NAME"

# Генерация чёткой 128x128 PNG-иконки (#121212 + белая «E») без внешних утилит (только python3 stdlib)
python3 - "$APPDIR/ecoflow-controller.png" <<'PY'
import struct, sys, zlib

W, H = 128, 128
bg = bytes([0x12, 0x12, 0x12, 0xFF])
fg = bytes([0xFF, 0xFF, 0xFF, 0xFF])
rows = []
for y in range(H):
    row = bytearray([0]) # filter type 0
    for x in range(W):
        in_e = (
            (32 <= x < 52 and 20 <= y < 108) or
            (32 <= x < 96 and 20 <= y < 40) or
            (32 <= x < 84 and 56 <= y < 72) or
            (32 <= x < 96 and 88 <= y < 108)
        )
        row.extend(fg if in_e else bg)
    rows.append(bytes(row))

raw = b"".join(rows)
def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

ihdr = struct.pack(">IIBBBBB", W, H, 8, 6, 0, 0, 0)
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")
with open(sys.argv[1], "wb") as f:
    f.write(png)
PY
cp "$APPDIR/ecoflow-controller.png" "$APPDIR/usr/share/icons/hicolor/128x128/apps/ecoflow-controller.png"

cat > "$APPDIR/ecoflow-controller.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=EcoFlow Controller
Comment=Lightweight EcoFlow Passive BLE Monitor
Exec=ecoflow_controller_v1
Icon=ecoflow-controller
Terminal=false
Categories=Utility;System;
DESKTOP
cp "$APPDIR/ecoflow-controller.desktop" "$APPDIR/usr/share/applications/ecoflow-controller.desktop"

cat > "$APPDIR/AppRun" <<'APPRUN'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/ecoflow_controller_v1" "$@"
APPRUN
chmod +x "$APPDIR/AppRun"

echo "==> [4/4] Packaging $OUT_APPIMAGE..."
if command -v appimagetool >/dev/null 2>&1; then
    ARCH=x86_64 appimagetool "$APPDIR" "$SCRIPT_DIR/$OUT_APPIMAGE"
    chmod +x "$SCRIPT_DIR/$OUT_APPIMAGE"
    echo "==> Done! Output: $SCRIPT_DIR/$OUT_APPIMAGE ($(du -h "$SCRIPT_DIR/$OUT_APPIMAGE" | cut -f1))"
else
    echo "WARNING: 'appimagetool' not found in PATH."
    echo "AppDir is ready at: $APPDIR"
    echo "Install appimagetool (https://github.com/AppImage/appimagetool/releases) and run:"
    echo "  ARCH=x86_64 appimagetool \"$APPDIR\" \"$SCRIPT_DIR/$OUT_APPIMAGE\""
fi
