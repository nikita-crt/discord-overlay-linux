# Submitting Bunny Overlay to Flathub

Everything is pre-configured with real SHA-256 checksums for `v0.3.0`:
- Manifest: `flatpak/flathub/io.github.nikita_crt.BunnyOverlay.yml`
- `gtk4-layer-shell v1.3.0`: `1ebb01ab14e98afd1727f68f64981c37bd23305b1f131f5667c02b94cf593192`
- `Bunny Overlay v0.3.0`: `044a6b0e837137b129bc45e4d846929423c1f76dd83669b5e2a8cbc72c2c3557`

## 1. Generate `cargo-sources.json` (offline build requirement)
```bash
python3 -m pip install aiohttp toml
curl -sLO https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/master/cargo/flatpak-cargo-generator.py
python3 flatpak-cargo-generator.py Cargo.lock -o flatpak/flathub/cargo-sources.json
```

## 2. Fork & open a Pull Request to Flathub
1. Fork https://github.com/flathub/flathub (branch `new-pr`).
2. Copy both files from `flatpak/flathub/` (`io.github.nikita_crt.BunnyOverlay.yml` and `cargo-sources.json`) to your fork's new branch.
3. Open a Pull Request against `flathub/flathub` branch **`new-pr`**.

## Permission justification notes (paste into PR description)
- `--socket=wayland`: required for `wlr-layer-shell` overlay rendering over fullscreen apps.
- `--share=network`: required for the local HTTP bridge (`127.0.0.1:17420`) connecting to Vesktop/Vencord and fetching Discord CDN avatars.
- `--filesystem=xdg-run/discord-ipc-0:ro` (+ Flatpak Discord/Vesktop socket dirs): optional legacy `--ipc` voice-only compatibility mode.
