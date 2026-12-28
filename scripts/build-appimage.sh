#!/usr/bin/env bash
set -euo pipefail

# Builds BunnyOverlay-<version>-x86_64.AppImage bundling libgtk4-layer-shell.so.0.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="$(grep '^version = ' "$ROOT/Cargo.toml" | head -n1 | cut -d'"' -f2)"
APPDIR="$ROOT/AppDir"
OUT="$ROOT/BunnyOverlay-${VERSION}-x86_64.AppImage"

cd "$ROOT"
echo "Building release binary v${VERSION}..."
cargo build --release

LAYER_SHELL_SO="$(ldd target/release/discord-overlay-linux | awk '/libgtk4-layer-shell\.so/ {print $3; exit}')"
if [ -z "$LAYER_SHELL_SO" ] || [ ! -f "$LAYER_SHELL_SO" ]; then
    echo "Could not locate libgtk4-layer-shell.so via ldd"
    exit 1
fi

rm -rf "$APPDIR" "$OUT"
mkdir -p \
    "$APPDIR/usr/bin" \
    "$APPDIR/usr/lib" \
    "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps"

cp target/release/discord-overlay-linux "$APPDIR/usr/bin/discord-overlay-linux"
cp "$LAYER_SHELL_SO" "$APPDIR/usr/lib/libgtk4-layer-shell.so.0"

SVG="$ROOT/archive/flatpak/io.github.nikita_crt.BunnyOverlay.svg"
if command -v magick >/dev/null 2>&1; then
    magick -background none "$SVG" -resize 256x256 "$APPDIR/io.github.nikita_crt.BunnyOverlay.png"
elif command -v rsvg-convert >/dev/null 2>&1; then
    rsvg-convert -w 256 -h 256 "$SVG" -o "$APPDIR/io.github.nikita_crt.BunnyOverlay.png"
fi
cp "$SVG" "$APPDIR/usr/share/icons/hicolor/scalable/apps/io.github.nikita_crt.BunnyOverlay.svg"

cat > "$APPDIR/io.github.nikita_crt.BunnyOverlay.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Bunny Overlay
Comment=Wayland voice and live camera overlay for Vesktop/Vencord
Exec=discord-overlay-linux
Icon=io.github.nikita_crt.BunnyOverlay
Terminal=false
Categories=Utility;
StartupNotify=false
EOF
cp "$APPDIR/io.github.nikita_crt.BunnyOverlay.desktop" \
   "$APPDIR/usr/share/applications/io.github.nikita_crt.BunnyOverlay.desktop"

cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
export LD_LIBRARY_PATH="${HERE}/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
exec "${HERE}/usr/bin/discord-overlay-linux" "$@"
EOF
chmod +x "$APPDIR/AppRun"

ARCH=x86_64 appimagetool --no-appstream "$APPDIR" "$OUT"
rm -rf "$APPDIR"

echo "Built: $OUT"
ls -lh "$OUT"
