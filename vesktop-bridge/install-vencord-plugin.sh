#!/usr/bin/env bash
set -euo pipefail

# Installs BunnyOverlayBridge as a permanent Vencord userplugin for Vesktop.
# Usage:
#   ./vesktop-bridge/install-vencord-plugin.sh [VENCORD_DIR]
# Default VENCORD_DIR: $HOME/Vencord (override e.g. /mnt/BIG_GAMES/projects/Vencord)

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VENCORD_DIR="${1:-$HOME/Vencord}"
PLUGIN_DIR="$VENCORD_DIR/src/userplugins/bunnyOverlayBridge"
VESKTOP_SETTINGS="$HOME/.config/vesktop/settings.json"

for tool in git node pnpm python3; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "Missing required tool: $tool"
        echo "On Arch Linux: sudo pacman -S git nodejs pnpm"
        exit 1
    fi
done

if [ ! -d "$VENCORD_DIR/.git" ]; then
    echo "Cloning Vencord into $VENCORD_DIR..."
    git clone https://github.com/Vendicated/Vencord.git "$VENCORD_DIR"
fi

echo "Installing BunnyOverlayBridge plugin into $PLUGIN_DIR..."
mkdir -p "$PLUGIN_DIR"
cp "$SCRIPT_DIR/index.ts" "$PLUGIN_DIR/index.ts"

echo "Building Vencord with custom userplugin..."
cd "$VENCORD_DIR"
pnpm install --frozen-lockfile
pnpm build

DIST_DIR="$VENCORD_DIR/dist"
if [ -f "$VESKTOP_SETTINGS" ]; then
    python3 - "$VESKTOP_SETTINGS" "$DIST_DIR" <<'EOF'
import json, sys, pathlib
settings_path = pathlib.Path(sys.argv[1])
dist_dir = sys.argv[2]
data = json.loads(settings_path.read_text())
data["vencordDir"] = dist_dir
settings_path.write_text(json.dumps(data, indent=4) + "\n")
print(f"Updated {settings_path} -> vencordDir = {dist_dir}")
EOF
else
    echo "Vesktop settings.json not found at $VESKTOP_SETTINGS."
    echo "Set your custom Vencord dist path in Vesktop Settings -> Developer Options:"
    echo "  $DIST_DIR"
fi

echo ""
echo "Done! Restart Vesktop, then enable 'BunnyOverlayBridge' in:"
echo "  User Settings -> Vencord -> Plugins -> BunnyOverlayBridge"
