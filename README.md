# Bunny Overlay (`discord-overlay-linux`)

![Bunny Overlay running on Wayland (niri) with live camera](docs/screenshot.png)

Lightweight **Wayland** voice and live camera overlay for **Vesktop / Vencord** (with experimental voice-only `--ipc` support for official Discord), written in **Rust + GTK4 + `gtk4-layer-shell`**.

> **Compatibility note:** Live cameras and zero-OAuth2 setup require **Vesktop** (or Discord with **Vencord**). Official stock Discord only has an optional `--ipc` voice-only mode that requires your own OAuth2 `client_id` + `client_secret` and does **not** expose camera video feeds.

Built for compositors supporting `wlr-layer-shell` (`niri`, Sway, Hyprland, KDE Wayland) with true **click-through** support and live **hot-reload theming**.

## Features
- **Always-on-top Wayland `Overlay` layer** with click-through (`wlr-layer-shell`).
- **Voice overlay** — avatars, display names, speaking glow highlight, `MUTE` / `DEAF` / `CAM` chips.
- **Live cameras (Phase 2)** — real webcam tiles streamed locally from Vesktop via JPEG frames.
- **Dynamic FPS / resolution / quality** — adjust from `--settings` and Vesktop syncs automatically via `GET /config` (5–60 FPS, up to 1280×720 capture).
- **Zero OAuth2 needed with Vesktop** — local HTTP bridge on `http://127.0.0.1:17420` (`/state`, `/frame`, `/config`, `/health`).
- **Visual customization** — GUI panel (`--settings`), built-in themes (`discord`, `minimal`, `neon`, `catppuccin`, `custom`), `config.toml`, and `custom.css` with live reload.
- **Demo mode (`--demo`)** to test and style the overlay without joining a call.
- **Legacy Discord IPC mode (`--ipc`)** available if you configure `client_id` + `client_secret`.

## Download & Run (AppImage — recommended)
No sandbox setup or `gtk4-layer-shell` install needed:

1. Download **`BunnyOverlay-0.3.7-x86_64.AppImage`** from [Releases](https://github.com/nikita-crt/discord-overlay-linux/releases/latest).
2. Double-click it (or open **Bunny Overlay** from your app launcher after integrating with Gear Lever / AppImageLauncher) — **no terminal needed!**
   - It opens the control panel **and** starts the overlay automatically in the background.
3. Click **Conectar con Vesktop** (or install the permanent Vencord plugin below).
4. Future updates install in 1 click using the built-in **Buscar actualizaciones** button!

### Build the AppImage yourself
```bash
./scripts/build-appimage.sh
```

## Build from source (Arch Linux)
```bash
sudo pacman -S rust gtk4-layer-shell
git clone https://github.com/nikita-crt/discord-overlay-linux.git
cd discord-overlay-linux
cargo build --release
```

*(On Debian/Ubuntu: `sudo apt install libgtk-4-dev libgtk4-layer-shell-dev pkg-config`.)*

## Usage
```bash
./target/release/discord-overlay-linux              # Start overlay (local bridge on 127.0.0.1:17420)
./target/release/discord-overlay-linux --settings   # Live visual & camera customization panel
./target/release/discord-overlay-linux --demo       # Demo mode with animated speakers
./target/release/discord-overlay-linux --ipc        # Optional Discord IPC mode (requires OAuth2)
./target/release/discord-overlay-linux --print-config
```

### Connecting Vesktop (zero OAuth2)
1. Copy `vesktop-bridge/console-snippet.js` to your clipboard:
   ```bash
   wl-copy < vesktop-bridge/console-snippet.js
   ```
2. In Vesktop, press `Ctrl+Shift+I` → **Console**, paste, and press Enter.
3. Join a voice call (and optionally turn on cameras).

For a permanent Vencord UserPlugin (no DevTools paste needed), run:
```bash
./vesktop-bridge/install-vencord-plugin.sh /mnt/BIG_GAMES/projects/Vencord
```
*(Requires `git`, `nodejs`, and `pnpm`. After restarting Vesktop, enable **BunnyOverlayBridge** in `User Settings → Vencord → Plugins`.)*

### Prevent cameras from freezing when Vesktop is in the background (Wayland)
On Wayland compositors (`niri`, Sway, Hyprland), Electron/Chromium pauses hidden `<video>` elements and throttles timers. Add these flags to `~/.config/vesktop-flags.conf` (and restart Vesktop):
```
--disable-renderer-backgrounding
--disable-background-timer-throttling
--disable-backgrounding-occluded-windows
```

### Autostart on `niri` (optional)
Add to `~/.config/niri/config.kdl`:
```kdl
spawn-at-startup "discord-overlay"
```

## Flatpak (archived for now)
Flathub requires ~2 months of public repository history before accepting new submissions. All Flatpak packaging files (manifest, `cargo-sources.json`, metainfo, icon, and submission guide) are safely archived under [`archive/flatpak/`](archive/flatpak/) so we can revisit Flathub once the repo matures.

## Customization
- Config file: `~/.config/discord-overlay-linux/config.toml`
- Advanced CSS: `~/.config/discord-overlay-linux/custom.css` (auto-reloads on save)

## License
[MIT](LICENSE)
