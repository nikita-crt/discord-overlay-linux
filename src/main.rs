mod avatars;
mod bridge;
mod config;
mod discord_ipc;
mod ui;
mod updater;

use config::OverlayConfig;
use discord_ipc::{ConnectionStatus, OverlayState};
use gtk4::gio::ApplicationFlags;
use gtk4::prelude::*;
use gtk4::Application;
use std::sync::mpsc;

const APP_ID: &str = "io.github.nikita_crt.BunnyOverlay";

fn print_help() {
    println!(
        "Bunny Overlay — Overlay de voz y cámaras en Wayland para Vesktop/Vencord

Uso:
  discord-overlay-linux              Abre el panel de control e inicia el overlay automáticamente
  discord-overlay-linux --overlay    Ejecuta solo el overlay en segundo plano (sin ventana de panel)
  discord-overlay-linux --settings   Abre solo el panel de personalización visual
  discord-overlay-linux --ipc        Usa Discord RPC/IPC con OAuth2 en vez del bridge
  discord-overlay-linux --demo       Modo demo (usuarios ficticios para probar estilos)
  discord-overlay-linux --print-config Muestra la ruta y el config.toml actual
  discord-overlay-linux --help       Muestra esta ayuda
"
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let demo_mode = args.iter().any(|a| a == "--demo");
    let settings_only = args.iter().any(|a| a == "--settings");
    let overlay_flag = args.iter().any(|a| a == "--overlay");
    let ipc_mode = args.iter().any(|a| a == "--ipc");
    let panel_mode = settings_only || (!overlay_flag && !demo_mode && !ipc_mode);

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

    let app_id = if panel_mode {
        "io.github.nikita_crt.BunnyOverlay.Settings"
    } else {
        APP_ID
    };

    let flags = if panel_mode || demo_mode {
        ApplicationFlags::NON_UNIQUE
    } else {
        ApplicationFlags::FLAGS_NONE
    };

    let app = Application::builder()
        .application_id(app_id)
        .flags(flags)
        .build();

    app.connect_activate(move |app| {
        if panel_mode {
            ui::build_settings_window(app, !settings_only);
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
