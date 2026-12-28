mod avatars;
mod bridge;
mod config;
mod discord_ipc;
mod ui;

use config::OverlayConfig;
use discord_ipc::{ConnectionStatus, OverlayState};
use gtk4::gio::ApplicationFlags;
use gtk4::prelude::*;
use gtk4::Application;
use std::sync::mpsc;

const APP_ID: &str = "io.github.nikita_crt.BunnyOverlay";

fn print_help() {
    println!(
        "Bunny Overlay — Overlay de voz y cámaras en Wayland para Vesktop/Discord

Uso:
  discord-overlay-linux              Inicia el overlay (bridge local en 127.0.0.1:17420)
  discord-overlay-linux --ipc        Usa Discord RPC/IPC con OAuth2 en vez del bridge
  discord-overlay-linux --demo       Modo demo (usuarios ficticios para probar estilos)
  discord-overlay-linux --settings   Abre el panel de personalización visual
  discord-overlay-linux --print-config Muestra la ruta y el config.toml actual
  discord-overlay-linux --help       Muestra esta ayuda
"
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let demo_mode = args.iter().any(|a| a == "--demo");
    let settings_mode = args.iter().any(|a| a == "--settings");
    let ipc_mode = args.iter().any(|a| a == "--ipc");

    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return;
    }

    if args.iter().any(|a| a == "--print-config") {
        let cfg = OverlayConfig::load_or_create();
        println!("Config: {}", OverlayConfig::config_path().display());
        println!("CSS:    {}", OverlayConfig::custom_css_path().display());
        if let Ok(raw) = toml::to_string_pretty(&cfg) {
            println!("\n{raw}");
        }
        return;
    }

    let app_id = if settings_mode {
        "io.github.nikita_crt.BunnyOverlay.Settings"
    } else {
        APP_ID
    };

    let flags = if settings_mode || demo_mode {
        ApplicationFlags::NON_UNIQUE
    } else {
        ApplicationFlags::FLAGS_NONE
    };

    let app = Application::builder()
        .application_id(app_id)
        .flags(flags)
        .build();

    app.connect_activate(move |app| {
        if settings_mode {
            ui::build_settings_window(app);
            return;
        }

        let cfg = OverlayConfig::load_or_create();
        let (tx, rx) = mpsc::channel();
        let frames = bridge::new_frame_store();
        let cam_settings = bridge::new_camera_settings_store(&cfg);
        let heartbeat = bridge::new_heartbeat_store();

        let initial_state = if demo_mode {
            OverlayState::demo()
        } else if ipc_mode {
            discord_ipc::spawn_ipc_listener(
                cfg.client_id.clone(),
                cfg.client_secret.clone(),
                cfg.access_token.clone(),
                tx,
            );
            OverlayState::empty(ConnectionStatus::WaitingForSocket)
        } else {
            bridge::spawn_bridge_server(
                cfg.bridge_port,
                tx,
                frames.clone(),
                cam_settings.clone(),
                heartbeat.clone(),
            );
            OverlayState::empty(ConnectionStatus::Connected(format!(
                "bridge:{}",
                cfg.bridge_port
            )))
        };

        ui::build_overlay_window(app, cfg, initial_state, rx, frames, cam_settings, heartbeat, demo_mode);
    });

    // Pass empty argv so GTK doesn't complain about our custom CLI flags.
    let empty_args: [&str; 0] = [];
    app.run_with_args(&empty_args);
}
