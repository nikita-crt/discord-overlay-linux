use crate::avatars;
use crate::bridge::{self, CameraSettings, CameraSettingsStore, FrameStore, HeartbeatStore};
use crate::config::{AnchorPosition, Orientation, OverlayConfig, ThemePreset};
use crate::discord_ipc::{ConnectionStatus, OverlayState, VoiceParticipant};
use crate::updater::{self, UpdateInfo};
use gtk4::cairo::Region;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, CheckButton, ColorDialog,
    ColorDialogButton, CssProvider, DropDown, Entry, Expander, GestureDrag, Grid, Label,
    Orientation as GtkOrientation, Picture, Scale, ScrolledWindow, SpinButton, StringList,
    ToggleButton,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::Duration;

fn apply_css(provider: &CssProvider, cfg: &OverlayConfig) {
    provider.load_from_string(&cfg.build_css());
}

fn list_monitors() -> Vec<(String, String)> {
    let mut result = vec![(String::new(), "Auto (principal)".to_string())];
    let Some(display) = gdk::Display::default() else {
        return result;
    };
    let monitors = display.monitors();
    for i in 0..monitors.n_items() {
        let Some(obj) = monitors.item(i) else { continue };
        let Ok(mon) = obj.downcast::<gdk::Monitor>() else { continue };
        let connector = mon
            .connector()
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("monitor-{i}"));
        let geo = mon.geometry();
        let model = mon.model().map(|s| s.to_string()).unwrap_or_default();
        let label = if model.is_empty() {
            format!("{connector} ({}×{})", geo.width(), geo.height())
        } else {
            format!("{connector} — {model} ({}×{})", geo.width(), geo.height())
        };
        result.push((connector, label));
    }
    result
}

fn apply_monitor(window: &ApplicationWindow, target: &str) {
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        window.set_monitor(None);
        return;
    }
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let monitors = display.monitors();
    for i in 0..monitors.n_items() {
        let Some(obj) = monitors.item(i) else { continue };
        let Ok(mon) = obj.downcast::<gdk::Monitor>() else { continue };
        let conn = mon.connector().map(|s| s.to_string()).unwrap_or_default();
        let model = mon.model().map(|s| s.to_string()).unwrap_or_default();
        if conn.eq_ignore_ascii_case(trimmed) || (!model.is_empty() && model.eq_ignore_ascii_case(trimmed)) {
            window.set_monitor(Some(&mon));
            return;
        }
    }
    window.set_monitor(None);
}

fn apply_layer_anchor(window: &ApplicationWindow, cfg: &OverlayConfig) {
    let edges = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];
    for edge in edges {
        window.set_anchor(edge, false);
        window.set_margin(edge, 0);
    }

    match cfg.anchor {
        AnchorPosition::TopLeft => {
            window.set_anchor(Edge::Top, true);
            window.set_anchor(Edge::Left, true);
            window.set_margin(Edge::Top, cfg.margin_y);
            window.set_margin(Edge::Left, cfg.margin_x);
        }
        AnchorPosition::Top => {
            window.set_anchor(Edge::Top, true);
            window.set_margin(Edge::Top, cfg.margin_y);
        }
        AnchorPosition::TopRight => {
            window.set_anchor(Edge::Top, true);
            window.set_anchor(Edge::Right, true);
            window.set_margin(Edge::Top, cfg.margin_y);
            window.set_margin(Edge::Right, cfg.margin_x);
        }
        AnchorPosition::Left => {
            window.set_anchor(Edge::Left, true);
            window.set_margin(Edge::Left, cfg.margin_x);
        }
        AnchorPosition::Center => {}
        AnchorPosition::Right => {
            window.set_anchor(Edge::Right, true);
            window.set_margin(Edge::Right, cfg.margin_x);
        }
        AnchorPosition::BottomLeft => {
            window.set_anchor(Edge::Bottom, true);
            window.set_anchor(Edge::Left, true);
            window.set_margin(Edge::Bottom, cfg.margin_y);
            window.set_margin(Edge::Left, cfg.margin_x);
        }
        AnchorPosition::Bottom => {
            window.set_anchor(Edge::Bottom, true);
            window.set_margin(Edge::Bottom, cfg.margin_y);
        }
        AnchorPosition::BottomRight => {
            window.set_anchor(Edge::Bottom, true);
            window.set_anchor(Edge::Right, true);
            window.set_margin(Edge::Bottom, cfg.margin_y);
            window.set_margin(Edge::Right, cfg.margin_x);
        }
    }
}

fn apply_click_through(window: &ApplicationWindow, enabled: bool) {
    if let Some(surface) = window.surface() {
        if enabled {
            let empty = Region::create();
            surface.set_input_region(Some(&empty));
        } else {
            surface.set_input_region(None);
        }
    }
    window.set_can_target(!enabled);
}

fn clear_box(container: &GtkBox) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn select_allowed_cameras(
    participants: &[VoiceParticipant],
    cfg: &OverlayConfig,
    frames: &FrameStore,
    last_spoke: &HashMap<String, u64>,
) -> std::collections::HashSet<String> {
    let mut allowed = std::collections::HashSet::new();
    let max_cams = cfg.max_cameras.max(0) as usize;
    if !cfg.show_cameras || max_cams == 0 {
        return allowed;
    }

    let frame_guard = match frames.lock() {
        Ok(g) => g,
        Err(_) => return allowed,
    };

    let mut candidates: Vec<&VoiceParticipant> = participants
        .iter()
        .filter(|p| p.camera_on && frame_guard.1.contains_key(&p.id))
        .collect();

    // Prioritize currently speaking, then most recently spoken, then name
    candidates.sort_by(|a, b| {
        b.speaking
            .cmp(&a.speaking)
            .then_with(|| {
                last_spoke
                    .get(&b.id)
                    .copied()
                    .unwrap_or(0)
                    .cmp(&last_spoke.get(&a.id).copied().unwrap_or(0))
            })
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
    });

    for p in candidates.into_iter().take(max_cams) {
        allowed.insert(p.id.clone());
    }
    allowed
}

fn build_participant_widget(
    p: &VoiceParticipant,
    cfg: &OverlayConfig,
    frames: &FrameStore,
    allowed_cameras: &std::collections::HashSet<String>,
    cam_pictures: &mut HashMap<String, Picture>,
) -> GtkBox {
    let maybe_frame = if cfg.show_cameras && p.camera_on && allowed_cameras.contains(&p.id) {
        frames
            .lock()
            .ok()
            .and_then(|g| g.1.get(&p.id).cloned())
    } else {
        None
    };

    if let Some(jpeg_bytes) = maybe_frame {
        let bytes = glib::Bytes::from(&jpeg_bytes);
        if let Ok(texture) = gdk::Texture::from_bytes(&bytes) {
            let card = GtkBox::new(GtkOrientation::Vertical, 4);
            card.add_css_class("participant");
            card.add_css_class("has-camera");
            if p.speaking {
                card.add_css_class("speaking");
            }
            if p.muted || p.deafened {
                card.add_css_class("muted");
            }
            card.set_halign(Align::Start);
            card.set_valign(Align::Center);

            let cam_frame = GtkBox::new(GtkOrientation::Vertical, 0);
            cam_frame.add_css_class("camera-frame");
            cam_frame.set_overflow(gtk4::Overflow::Hidden);
            let cw = cfg.camera_width.max(80);
            let ch = cfg.camera_height.max(50);
            cam_frame.set_size_request(cw, ch);

            let pic = Picture::for_paintable(&texture);
            pic.set_size_request(cw, ch);
            pic.set_can_shrink(true);
            pic.set_content_fit(gtk4::ContentFit::Cover);
            cam_pictures.insert(p.id.clone(), pic.clone());
            cam_frame.append(&pic);
            card.append(&cam_frame);

            let footer = GtkBox::new(GtkOrientation::Horizontal, 6);
            footer.set_halign(Align::Fill);
            footer.set_valign(Align::Center);

            if cfg.show_names {
                let name = Label::new(Some(&p.display_name));
                name.add_css_class("display-name");
                name.set_halign(Align::Start);
                name.set_hexpand(true);
                footer.append(&name);
            }

            if cfg.show_status_icons {
                let icons = GtkBox::new(GtkOrientation::Horizontal, 4);
                icons.add_css_class("status-icons");
                if p.deafened {
                    let deaf = Label::new(Some("DEAF"));
                    deaf.add_css_class("status-chip");
                    icons.append(&deaf);
                } else if p.muted {
                    let mute = Label::new(Some("MUTE"));
                    mute.add_css_class("status-chip");
                    icons.append(&mute);
                }
                if icons.first_child().is_some() {
                    footer.append(&icons);
                }
            }

            if footer.first_child().is_some() {
                card.append(&footer);
            }
            return card;
        }
    }

    let card = GtkBox::new(GtkOrientation::Horizontal, 8);
    card.add_css_class("participant");
    if p.speaking {
        card.add_css_class("speaking");
    }
    if p.muted || p.deafened {
        card.add_css_class("muted");
    }
    card.set_halign(Align::Start);
    card.set_valign(Align::Center);

    let sz = cfg.avatar_size.clamp(18, 64);
    let avatar_frame = GtkBox::new(GtkOrientation::Vertical, 0);
    avatar_frame.add_css_class("avatar-frame");
    avatar_frame.set_halign(Align::Center);
    avatar_frame.set_valign(Align::Center);
    avatar_frame.set_hexpand(false);
    avatar_frame.set_vexpand(false);
    avatar_frame.set_size_request(sz, sz);
    avatar_frame.set_overflow(gtk4::Overflow::Hidden);

    let mut avatar_loaded = false;
    if let Some(ref hash) = p.avatar_hash {
        let local_path = avatars::cached_avatar_path(&p.id, hash);
        if local_path.exists() {
            if let Ok(pixbuf) = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&local_path, sz, sz, false) {
                let texture = gdk::Texture::for_pixbuf(&pixbuf);
                let img = gtk4::Image::from_paintable(Some(&texture));
                img.set_pixel_size(sz);
                img.set_size_request(sz, sz);
                img.set_halign(Align::Center);
                img.set_valign(Align::Center);
                avatar_frame.append(&img);
                avatar_loaded = true;
            }
        } else {
            let uid = p.id.clone();
            let h = hash.clone();
            thread::spawn(move || {
                let _ = avatars::fetch_avatar_if_needed(&uid, &h);
            });
        }
    }

    if !avatar_loaded {
        let initials = Label::new(Some(&p.initials()));
        initials.add_css_class("avatar-fallback");
        initials.set_halign(Align::Center);
        initials.set_valign(Align::Center);
        initials.set_vexpand(true);
        initials.set_hexpand(true);
        avatar_frame.append(&initials);
    }

    card.append(&avatar_frame);

    if cfg.show_names {
        let name = Label::new(Some(&p.display_name));
        name.add_css_class("display-name");
        name.set_halign(Align::Start);
        name.set_valign(Align::Center);
        card.append(&name);
    }

    if cfg.show_status_icons {
        let icons = GtkBox::new(GtkOrientation::Horizontal, 4);
        icons.add_css_class("status-icons");
        icons.set_valign(Align::Center);

        if p.camera_on {
            let cam = Label::new(Some("CAM"));
            cam.add_css_class("status-chip");
            cam.add_css_class("cam");
            icons.append(&cam);
        }
        if p.deafened {
            let deaf = Label::new(Some("DEAF"));
            deaf.add_css_class("status-chip");
            icons.append(&deaf);
        } else if p.muted {
            let mute = Label::new(Some("MUTE"));
            mute.add_css_class("status-chip");
            icons.append(&mute);
        }

        if icons.first_child().is_some() {
            card.append(&icons);
        }
    }

    card
}

fn render_state(
    container: &GtkBox,
    window: &ApplicationWindow,
    state: &OverlayState,
    cfg: &OverlayConfig,
    frames: &FrameStore,
    last_spoke: &HashMap<String, u64>,
    cam_pictures: &mut HashMap<String, Picture>,
) {
    cam_pictures.clear();
    clear_box(container);

    let gtk_orient = match cfg.orientation {
        Orientation::Vertical => GtkOrientation::Vertical,
        Orientation::Horizontal => GtkOrientation::Horizontal,
    };
    container.set_orientation(gtk_orient);
    container.set_spacing(cfg.spacing.max(0));

    if cfg.edit_position {
        container.add_css_class("editing-position");
        let badge = Label::new(Some("POSICIÓN"));
        badge.add_css_class("position-badge");
        badge.set_halign(Align::Start);
        container.append(&badge);
    } else {
        container.remove_css_class("editing-position");
    }

    let visible: Vec<&VoiceParticipant> = state
        .participants
        .iter()
        .filter(|p| !cfg.only_show_speaking || p.speaking)
        .collect();

    if visible.is_empty() {
        if cfg.hide_when_empty && !cfg.edit_position {
            window.set_visible(false);
            return;
        }
        window.set_visible(true);
        let msg = if cfg.edit_position {
            "Vista previa de posición"
        } else {
            match &state.status {
                ConnectionStatus::WaitingForSocket => "Esperando Discord o Vesktop...",
                ConnectionStatus::Connecting => "Conectando a Discord IPC...",
                ConnectionStatus::Disconnected(e) => e.as_str(),
                ConnectionStatus::Connected(_) => "Sin llamada de voz activa",
            }
        };
        let banner = Label::new(Some(msg));
        banner.add_css_class("status-banner");
        container.append(&banner);
        return;
    }

    window.set_visible(true);
    let allowed_cams = select_allowed_cameras(&state.participants, cfg, frames, last_spoke);
    for p in visible {
        container.append(&build_participant_widget(p, cfg, frames, &allowed_cams, cam_pictures));
    }
}

fn update_camera_textures_in_place(
    state: &OverlayState,
    cfg: &OverlayConfig,
    frames: &FrameStore,
    last_spoke: &HashMap<String, u64>,
    cam_pictures: &HashMap<String, Picture>,
) -> bool {
    if !cfg.show_cameras || cfg.max_cameras <= 0 {
        return true;
    }
    let allowed_cams = select_allowed_cameras(&state.participants, cfg, frames, last_spoke);
    let guard = match frames.lock() {
        Ok(g) => g,
        Err(_) => return false,
    };

    // If any allowed visible camera user doesn't yet have a Picture widget, trigger a rebuild.
    for p in &state.participants {
        if !p.camera_on || !allowed_cams.contains(&p.id) || (cfg.only_show_speaking && !p.speaking) {
            continue;
        }
        if let Some(jpeg_bytes) = guard.1.get(&p.id) {
            if let Some(pic) = cam_pictures.get(&p.id) {
                let bytes = glib::Bytes::from(jpeg_bytes);
                if let Ok(texture) = gdk::Texture::from_bytes(&bytes) {
                    pic.set_paintable(Some(&texture));
                }
            } else {
                return false;
            }
        }
    }
    true
}

pub fn build_overlay_window(
    app: &Application,
    initial_cfg: OverlayConfig,
    initial_state: OverlayState,
    rx: Receiver<OverlayState>,
    frames: FrameStore,
    cam_settings: CameraSettingsStore,
    heartbeat: HeartbeatStore,
    demo_mode: bool,
) {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Bunny Overlay")
        .decorated(false)
        .resizable(false)
        .build();
    window.add_css_class("overlay-window");

    window.init_layer_shell();
    window.set_namespace(Some("discord-overlay-linux"));
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_exclusive_zone(-1);
    apply_monitor(&window, &initial_cfg.monitor);
    apply_layer_anchor(&window, &initial_cfg);

    let css_provider = CssProvider::new();
    apply_css(&css_provider, &initial_cfg);
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &css_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER,
        );
    }

    let root = GtkBox::new(GtkOrientation::Vertical, initial_cfg.spacing);
    root.add_css_class("overlay-root");
    window.set_child(Some(&root));

    let cfg_rc = Rc::new(RefCell::new(initial_cfg.clone()));
    let state_rc = Rc::new(RefCell::new(initial_state.clone()));
    let stamp_rc = Rc::new(RefCell::new(OverlayConfig::last_modified_stamp()));
    let frame_ver_rc = Rc::new(RefCell::new(0u64));
    let cam_pics_rc: Rc<RefCell<HashMap<String, Picture>>> = Rc::new(RefCell::new(HashMap::new()));
    let last_spoke_rc: Rc<RefCell<HashMap<String, u64>>> = Rc::new(RefCell::new(HashMap::new()));
    let spoke_seq_rc = Rc::new(RefCell::new(0u64));

    // Allow dragging the overlay directly with the mouse while "Vista de posición" is active.
    let drag = GestureDrag::new();
    drag.set_button(1);
    let drag_start_margins = Rc::new(RefCell::new((initial_cfg.margin_x, initial_cfg.margin_y)));

    {
        let cfg_c = cfg_rc.clone();
        let start_c = drag_start_margins.clone();
        drag.connect_drag_begin(move |_, _, _| {
            let c = cfg_c.borrow();
            *start_c.borrow_mut() = (c.margin_x, c.margin_y);
        });
    }

    {
        let cfg_c = cfg_rc.clone();
        let start_c = drag_start_margins.clone();
        let win_c = window.clone();
        drag.connect_drag_update(move |_, dx, dy| {
            let mut c = cfg_c.borrow_mut();
            if !c.edit_position {
                return;
            }
            let (sx, sy) = *start_c.borrow();
            let next_x = match c.anchor {
                AnchorPosition::TopRight | AnchorPosition::Right | AnchorPosition::BottomRight => {
                    (sx as f64 - dx).round() as i32
                }
                AnchorPosition::TopLeft | AnchorPosition::Left | AnchorPosition::BottomLeft => {
                    (sx as f64 + dx).round() as i32
                }
                AnchorPosition::Top | AnchorPosition::Center | AnchorPosition::Bottom => sx,
            };
            let next_y = match c.anchor {
                AnchorPosition::BottomLeft | AnchorPosition::Bottom | AnchorPosition::BottomRight => {
                    (sy as f64 - dy).round() as i32
                }
                AnchorPosition::TopLeft | AnchorPosition::Top | AnchorPosition::TopRight => {
                    (sy as f64 + dy).round() as i32
                }
                AnchorPosition::Left | AnchorPosition::Center | AnchorPosition::Right => sy,
            };
            c.margin_x = next_x.clamp(0, 1800);
            c.margin_y = next_y.clamp(0, 1000);
            apply_layer_anchor(&win_c, &c);
        });
    }

    {
        let cfg_c = cfg_rc.clone();
        drag.connect_drag_end(move |_, _, _| {
            let c = cfg_c.borrow();
            if c.edit_position {
                let _ = c.save();
            }
        });
    }

    window.add_controller(drag);

    render_state(
        &root,
        &window,
        &initial_state,
        &initial_cfg,
        &frames,
        &last_spoke_rc.borrow(),
        &mut cam_pics_rc.borrow_mut(),
    );

    window.connect_realize({
        let cfg_rc = cfg_rc.clone();
        move |win| {
            let c = cfg_rc.borrow();
            apply_click_through(win, c.click_through && !c.edit_position);
        }
    });

    window.present();
    apply_click_through(&window, initial_cfg.click_through && !initial_cfg.edit_position);

    // Poll IPC/bridge updates, live camera frames, and hot-reload config.toml / custom.css
    let root_c = root.clone();
    let win_c = window.clone();
    let css_c = css_provider.clone();
    let cfg_c = cfg_rc.clone();
    let state_c = state_rc.clone();
    let stamp_c = stamp_rc.clone();
    let frames_c = frames.clone();
    let frame_ver_c = frame_ver_rc.clone();
    let cam_settings_c = cam_settings.clone();
    let cam_pics_c = cam_pics_rc.clone();
    let heartbeat_c = heartbeat.clone();
    let last_spoke_c = last_spoke_rc.clone();
    let spoke_seq_c = spoke_seq_rc.clone();

    glib::timeout_add_local(Duration::from_millis(16), move || {
        let mut needs_rebuild = false;
        let mut frames_updated = false;

        while let Ok(new_state) = rx.try_recv() {
            {
                let mut ls = last_spoke_c.borrow_mut();
                let mut seq = spoke_seq_c.borrow_mut();
                for p in &new_state.participants {
                    if p.speaking {
                        *seq = seq.wrapping_add(1);
                        ls.insert(p.id.clone(), *seq);
                    }
                }
            }
            *state_c.borrow_mut() = new_state;
            needs_rebuild = true;
        }

        // Auto-clear stale participants/cameras if Vesktop disconnects (> 20s without heartbeat)
        if !demo_mode {
            let last = heartbeat_c.load(std::sync::atomic::Ordering::Relaxed);
            if last > 0 && bridge::now_unix_secs().saturating_sub(last) > 20 {
                let mut st = state_c.borrow_mut();
                if !st.participants.is_empty() {
                    st.participants.clear();
                    st.status = ConnectionStatus::Disconnected("Vesktop desconectado".to_string());
                    if let Ok(mut fg) = frames_c.lock() {
                        fg.1.clear();
                        fg.0 = fg.0.wrapping_add(1);
                    }
                    needs_rebuild = true;
                }
            }
        }

        if let Ok(guard) = frames_c.lock() {
            if guard.0 != *frame_ver_c.borrow() {
                *frame_ver_c.borrow_mut() = guard.0;
                frames_updated = true;
            }
        }

        let current_stamp = OverlayConfig::last_modified_stamp();
        if current_stamp != *stamp_c.borrow() {
            *stamp_c.borrow_mut() = current_stamp;
            let new_cfg = OverlayConfig::load_or_create();
            apply_css(&css_c, &new_cfg);
            apply_monitor(&win_c, &new_cfg.monitor);
            apply_layer_anchor(&win_c, &new_cfg);
            apply_click_through(&win_c, new_cfg.click_through && !new_cfg.edit_position);
            if let Ok(mut cs) = cam_settings_c.lock() {
                *cs = CameraSettings::from(&new_cfg);
            }
            *cfg_c.borrow_mut() = new_cfg;
            needs_rebuild = true;
        }

        if !needs_rebuild && frames_updated {
            if !update_camera_textures_in_place(
                &state_c.borrow(),
                &cfg_c.borrow(),
                &frames_c,
                &last_spoke_c.borrow(),
                &cam_pics_c.borrow(),
            ) {
                needs_rebuild = true;
            }
        }

        if needs_rebuild {
            render_state(
                &root_c,
                &win_c,
                &state_c.borrow(),
                &cfg_c.borrow(),
                &frames_c,
                &last_spoke_c.borrow(),
                &mut cam_pics_c.borrow_mut(),
            );
        }

        glib::ControlFlow::Continue
    });

    // In demo mode, animate who is speaking so the user can preview their custom visuals live.
    if demo_mode {
        let root_d = root;
        let win_d = window;
        let cfg_d = cfg_rc;
        let state_d = state_rc;
        let frames_d = frames;
        let cam_pics_d = cam_pics_rc;
        let last_spoke_d = last_spoke_rc;
        let idx = Rc::new(RefCell::new(0usize));

        glib::timeout_add_local(Duration::from_millis(1800), move || {
            let mut st = state_d.borrow_mut();
            if !st.participants.is_empty() {
                let cur = *idx.borrow() % st.participants.len();
                for (i, p) in st.participants.iter_mut().enumerate() {
                    p.speaking = i == cur;
                }
                *idx.borrow_mut() = cur + 1;
                render_state(
                    &root_d,
                    &win_d,
                    &st,
                    &cfg_d.borrow(),
                    &frames_d,
                    &last_spoke_d.borrow(),
                    &mut cam_pics_d.borrow_mut(),
                );
            }
            glib::ControlFlow::Continue
        });
    }
}

const VESKTOP_BRIDGE_SNIPPET: &str = include_str!("../vesktop-bridge/console-snippet.js");

fn autostart_desktop_path() -> std::path::PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("autostart")
        .join("io.github.nikita_crt.BunnyOverlay.desktop")
}

fn is_autostart_enabled() -> bool {
    autostart_desktop_path().exists()
}

fn current_launch_exe() -> String {
    // Prefer $APPIMAGE so autostart and child launches survive AppImage FUSE unmounts
    if let Ok(appimage) = std::env::var("APPIMAGE") {
        if !appimage.trim().is_empty() {
            return appimage;
        }
    }
    std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "discord-overlay".to_string())
}

fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
    let path = autostart_desktop_path();
    if !enabled {
        if path.exists() {
            std::fs::remove_file(&path).map_err(|e| format!("No se pudo quitar autostart: {e}"))?;
        }
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("No se pudo crear autostart dir: {e}"))?;
    }
    let exe = current_launch_exe();
    let desktop = format!(
        "[Desktop Entry]\nType=Application\nName=Bunny Overlay\nComment=Wayland voice and live camera overlay\nExec=\"{exe}\" --overlay\nIcon=io.github.nikita_crt.BunnyOverlay\nTerminal=false\nCategories=Utility;\n"
    );
    std::fs::write(&path, desktop).map_err(|e| format!("No se pudo escribir autostart: {e}"))
}

fn parse_rgba(css: &str, fallback: &str) -> gdk::RGBA {
    css.parse::<gdk::RGBA>()
        .or_else(|_| fallback.parse::<gdk::RGBA>())
        .unwrap_or_else(|_| gdk::RGBA::new(0.23, 0.65, 0.36, 1.0))
}

fn format_rgba(c: &gdk::RGBA, with_alpha: bool) -> String {
    let r = (c.red().clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (c.green().clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (c.blue().clamp(0.0, 1.0) * 255.0).round() as u8;
    if with_alpha {
        format!("rgba({r}, {g}, {b}, {:.2})", c.alpha().clamp(0.0, 1.0))
    } else {
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

fn make_color_row(initial_css: &str, fallback: &str, with_alpha: bool) -> (GtkBox, Entry, ColorDialogButton) {
    let row = GtkBox::new(GtkOrientation::Horizontal, 6);
    let entry = Entry::builder().text(initial_css).build();
    entry.set_hexpand(true);

    let dialog = ColorDialog::builder().with_alpha(with_alpha).build();
    let picker = ColorDialogButton::new(Some(dialog));
    picker.set_rgba(&parse_rgba(initial_css, fallback));

    let entry_c = entry.clone();
    picker.connect_rgba_notify(move |btn| {
        entry_c.set_text(&format_rgba(&btn.rgba(), with_alpha));
    });

    row.append(&entry);
    row.append(&picker);
    (row, entry, picker)
}

fn check_bridge_status(port: u16) -> (bool, &'static str) {
    let url = format!("http://127.0.0.1:{port}/health");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(350))
        .build();
    match agent.get(&url).call() {
        Ok(resp) => {
            if let Ok(json) = serde_json::from_reader::<_, serde_json::Value>(resp.into_reader()) {
                if json
                    .get("vesktop_connected")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                {
                    (true, "🟢 Vesktop conectado en vivo")
                } else {
                    (true, "🟡 Overlay activo — esperando Vesktop")
                }
            } else {
                (true, "🟡 Overlay activo — esperando Vesktop")
            }
        }
        Err(_) => (false, "⚪ Overlay no iniciado"),
    }
}

pub fn build_settings_window(app: &Application, auto_start_overlay: bool) {
    let initial = OverlayConfig::load_or_create();
    let _ = OverlayConfig::ensure_custom_css_template();

    let window = ApplicationWindow::builder()
        .application(app)
        .title("Bunny Overlay — Personalizar")
        .default_width(440)
        .default_height(620)
        .build();

    let scroller = ScrolledWindow::new();
    let container = GtkBox::new(GtkOrientation::Vertical, 12);
    container.set_margin_top(16);
    container.set_margin_bottom(16);
    container.set_margin_start(18);
    container.set_margin_end(18);
    scroller.set_child(Some(&container));
    window.set_child(Some(&scroller));

    let heading = Label::new(Some("Personalización visual del overlay"));
    heading.add_css_class("title-3");
    heading.set_halign(Align::Start);
    container.append(&heading);

    let sub = Label::new(Some(
        "Los cambios se guardan en config.toml y el overlay los recarga en vivo.",
    ));
    sub.set_wrap(true);
    sub.set_halign(Align::Start);
    container.append(&sub);

    // Connect with Vesktop card (live status + 1-click copy + 3-step guide)
    let connect_box = GtkBox::new(GtkOrientation::Vertical, 6);
    connect_box.set_margin_top(4);
    connect_box.set_margin_bottom(8);
    container.append(&connect_box);

    let live_status_lbl = Label::new(Some("Comprobando estado del overlay..."));
    live_status_lbl.set_halign(Align::Start);
    connect_box.append(&live_status_lbl);

    let action_row = GtkBox::new(GtkOrientation::Horizontal, 8);
    connect_box.append(&action_row);

    let toggle_overlay_btn = Button::with_label("Iniciar Overlay");
    toggle_overlay_btn.set_hexpand(true);
    action_row.append(&toggle_overlay_btn);

    let connect_btn = Button::with_label("Conectar con Vesktop");
    connect_btn.add_css_class("suggested-action");
    connect_btn.set_hexpand(true);
    action_row.append(&connect_btn);

    let steps_lbl = Label::new(Some(
        "1. Abre Vesktop y presiona Ctrl+Shift+I\n2. Ve a la pestaña Console\n3. Pega con Ctrl+V y presiona Enter",
    ));
    steps_lbl.set_wrap(true);
    steps_lbl.set_halign(Align::Start);
    connect_box.append(&steps_lbl);

    // Self-updater row (works directly on AppImage)
    let update_row = GtkBox::new(GtkOrientation::Horizontal, 8);
    update_row.set_margin_top(4);
    let update_btn = Button::with_label(&format!(
        "Buscar actualizaciones (v{})",
        updater::current_version()
    ));
    update_btn.set_hexpand(true);
    update_row.append(&update_btn);
    connect_box.append(&update_row);

    let update_lbl = Label::new(Some(""));
    update_lbl.set_wrap(true);
    update_lbl.set_halign(Align::Start);
    connect_box.append(&update_lbl);

    enum UpdateEvent {
        Checked(Result<Option<UpdateInfo>, String>),
        Installed(Result<String, String>),
    }
    let (upd_tx, upd_rx) = std::sync::mpsc::channel::<UpdateEvent>();
    let pending_update: Rc<RefCell<Option<UpdateInfo>>> = Rc::new(RefCell::new(None));
    let ready_to_restart = Rc::new(RefCell::new(false));

    {
        let tx_c = upd_tx.clone();
        let pending_c = pending_update.clone();
        let restart_c = ready_to_restart.clone();
        let btn_c = update_btn.clone();
        let lbl_c = update_lbl.clone();
        let app_c = app.clone();

        update_btn.connect_clicked(move |_| {
            if *restart_c.borrow() {
                if let Some(appimage) = updater::current_appimage_path() {
                    let _ = std::process::Command::new("pkill")
                        .args(["-f", "--", "--overlay"])
                        .status();
                    let _ = std::process::Command::new(appimage).spawn();
                    app_c.quit();
                }
                return;
            }

            if let Some(info) = pending_c.borrow().clone() {
                if let Some(url) = info.appimage_url.clone() {
                    if updater::current_appimage_path().is_some() {
                        btn_c.set_sensitive(false);
                        btn_c.set_label("Descargando...");
                        lbl_c.set_text(&format!("Descargando {}...", info.tag));
                        let tx = tx_c.clone();
                        let tag = info.tag.clone();
                        thread::spawn(move || {
                            let res = updater::download_and_replace_appimage(&url)
                                .map(|_| tag);
                            let _ = tx.send(UpdateEvent::Installed(res));
                        });
                        return;
                    }
                }
                lbl_c.set_text(&format!(
                    "Actualización {} disponible en: {}",
                    info.tag, info.html_url
                ));
                return;
            }

            btn_c.set_sensitive(false);
            btn_c.set_label("Buscando...");
            lbl_c.set_text("");
            let tx = tx_c.clone();
            thread::spawn(move || {
                let _ = tx.send(UpdateEvent::Checked(updater::check_latest_update()));
            });
        });
    }

    {
        let btn_c = update_btn.clone();
        let lbl_c = update_lbl.clone();
        let pending_c = pending_update.clone();
        let restart_c = ready_to_restart.clone();
        glib::timeout_add_local(Duration::from_millis(200), move || {
            while let Ok(ev) = upd_rx.try_recv() {
                match ev {
                    UpdateEvent::Checked(Ok(Some(info))) => {
                        let can_auto = info.appimage_url.is_some()
                            && updater::current_appimage_path().is_some();
                        if can_auto {
                            btn_c.set_label(&format!("Actualizar ahora a {}", info.tag));
                            btn_c.add_css_class("suggested-action");
                            lbl_c.set_text(&format!(
                                "Nueva versión {} lista para instalar.",
                                info.tag
                            ));
                        } else {
                            btn_c.set_label(&format!("Ver {} en GitHub", info.tag));
                            lbl_c.set_text(&format!(
                                "Nueva versión disponible: {}",
                                info.html_url
                            ));
                        }
                        *pending_c.borrow_mut() = Some(info);
                        btn_c.set_sensitive(true);
                    }
                    UpdateEvent::Checked(Ok(None)) => {
                        btn_c.set_label(&format!(
                            "Buscar actualizaciones (v{})",
                            updater::current_version()
                        ));
                        lbl_c.set_text("Ya tienes la última versión.");
                        btn_c.set_sensitive(true);
                    }
                    UpdateEvent::Checked(Err(e)) => {
                        btn_c.set_label(&format!(
                            "Buscar actualizaciones (v{})",
                            updater::current_version()
                        ));
                        lbl_c.set_text(&e);
                        btn_c.set_sensitive(true);
                    }
                    UpdateEvent::Installed(Ok(tag)) => {
                        *restart_c.borrow_mut() = true;
                        btn_c.set_label("Reiniciar para aplicar");
                        btn_c.add_css_class("suggested-action");
                        btn_c.set_sensitive(true);
                        lbl_c.set_text(&format!("¡Actualizado a {tag}! Pulsa reiniciar."));
                    }
                    UpdateEvent::Installed(Err(e)) => {
                        btn_c.set_label("Reintentar actualización");
                        btn_c.set_sensitive(true);
                        lbl_c.set_text(&e);
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }

    let child_proc: Rc<RefCell<Option<std::process::Child>>> = Rc::new(RefCell::new(None));
    let overlay_running = Rc::new(RefCell::new(false));

    // When opened normally (without --settings), auto-start the overlay in the background
    // so new users never need to touch a terminal or click twice.
    if auto_start_overlay {
        let (already_online, _) = check_bridge_status(initial.bridge_port);
        if !already_online {
            if let Ok(exe) = std::env::current_exe() {
                if let Ok(child) = std::process::Command::new(exe).arg("--overlay").spawn() {
                    *child_proc.borrow_mut() = Some(child);
                    *overlay_running.borrow_mut() = true;
                    toggle_overlay_btn.set_label("Detener Overlay");
                    toggle_overlay_btn.add_css_class("destructive-action");
                    live_status_lbl.set_text("🟡 Iniciando overlay...");
                }
            }
        }
    }

    {
        let child_c = child_proc.clone();
        let running_c = overlay_running.clone();
        let btn_c = toggle_overlay_btn.clone();
        let status_c = live_status_lbl.clone();
        toggle_overlay_btn.connect_clicked(move |_| {
            let is_running = *running_c.borrow();
            if is_running {
                if let Some(mut child) = child_c.borrow_mut().take() {
                    let _ = child.kill();
                    let _ = child.wait();
                } else {
                    let _ = std::process::Command::new("pkill")
                        .args(["-f", "--", "--overlay"])
                        .status();
                }
                *running_c.borrow_mut() = false;
                btn_c.set_label("Iniciar Overlay");
                btn_c.remove_css_class("destructive-action");
                status_c.set_text("⚪ Overlay detenido");
            } else if let Ok(exe) = std::env::current_exe() {
                match std::process::Command::new(exe).arg("--overlay").spawn() {
                    Ok(child) => {
                        *child_c.borrow_mut() = Some(child);
                        *running_c.borrow_mut() = true;
                        btn_c.set_label("Detener Overlay");
                        btn_c.add_css_class("destructive-action");
                        status_c.set_text("🟡 Iniciando overlay...");
                    }
                    Err(e) => {
                        status_c.set_text(&format!("Error al iniciar overlay: {e}"));
                    }
                }
            }
        });
    }

    let connect_btn_c = connect_btn.clone();
    connect_btn.connect_clicked(move |_| {
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(VESKTOP_BRIDGE_SNIPPET);
            connect_btn_c.set_label("¡Copiado!");
            let btn_reset = connect_btn_c.clone();
            glib::timeout_add_local_once(Duration::from_secs(3), move || {
                btn_reset.set_label("Conectar con Vesktop");
            });
        }
    });

    // Poll /health in a background thread so the UI never blocks
    let (status_tx, status_rx) = std::sync::mpsc::channel::<(bool, &'static str)>();
    let bridge_port = initial.bridge_port;
    let poll_status = move || {
        let tx = status_tx.clone();
        thread::spawn(move || {
            let _ = tx.send(check_bridge_status(bridge_port));
        });
    };
    poll_status();
    glib::timeout_add_local(Duration::from_secs(2), move || {
        poll_status();
        glib::ControlFlow::Continue
    });

    let live_status_c = live_status_lbl.clone();
    let toggle_btn_c = toggle_overlay_btn.clone();
    let connect_btn_vis_c = connect_btn.clone();
    let steps_vis_c = steps_lbl.clone();
    let running_poll_c = overlay_running.clone();
    glib::timeout_add_local(Duration::from_millis(250), move || {
        while let Ok((is_online, text)) = status_rx.try_recv() {
            let vesktop_live = text.starts_with('🟢');
            live_status_c.set_text(text);
            connect_btn_vis_c.set_visible(!vesktop_live);
            steps_vis_c.set_visible(!vesktop_live);
            *running_poll_c.borrow_mut() = is_online;
            if is_online {
                toggle_btn_c.set_label("Detener Overlay");
                toggle_btn_c.add_css_class("destructive-action");
            } else {
                toggle_btn_c.set_label("Iniciar Overlay");
                toggle_btn_c.remove_css_class("destructive-action");
            }
        }
        glib::ControlFlow::Continue
    });

    // Monitor selector (live updates config.toml)
    let monitors = list_monitors();
    let monitor_labels: Vec<&str> = monitors.iter().map(|(_, lbl)| lbl.as_str()).collect();
    let monitor_list = StringList::new(&monitor_labels);
    let monitor_dd = DropDown::new(Some(monitor_list), None::<gtk4::Expression>);
    let initial_mon_idx = monitors
        .iter()
        .position(|(conn, _)| conn.eq_ignore_ascii_case(&initial.monitor))
        .unwrap_or(0) as u32;
    monitor_dd.set_selected(initial_mon_idx);

    let mon_row = GtkBox::new(GtkOrientation::Horizontal, 10);
    let mon_lbl = Label::new(Some("Monitor"));
    mon_lbl.set_halign(Align::Start);
    mon_row.append(&mon_lbl);
    monitor_dd.set_hexpand(true);
    mon_row.append(&monitor_dd);
    container.append(&mon_row);

    let monitors_rc = Rc::new(monitors);
    {
        let mons_c = monitors_rc.clone();
        monitor_dd.connect_selected_notify(move |dd| {
            let idx = dd.selected() as usize;
            if let Some((conn, _)) = mons_c.get(idx) {
                let mut cfg = OverlayConfig::load_or_create();
                cfg.monitor = conn.clone();
                let _ = cfg.save();
            }
        });
    }

    // Visual 3x3 position selector (live updates config.toml)
    let pos_heading = Label::new(Some("Posición en pantalla (clic para mover al instante)"));
    pos_heading.add_css_class("heading");
    pos_heading.set_halign(Align::Start);
    container.append(&pos_heading);

    let pos_grid = Grid::new();
    pos_grid.set_row_spacing(6);
    pos_grid.set_column_spacing(6);
    pos_grid.set_column_homogeneous(true);
    container.append(&pos_grid);

    let anchor_state = Rc::new(RefCell::new(initial.anchor.clone()));
    let anchor_defs: [(i32, i32, &str, AnchorPosition); 9] = [
        (0, 0, "↖", AnchorPosition::TopLeft),
        (1, 0, "↑", AnchorPosition::Top),
        (2, 0, "↗", AnchorPosition::TopRight),
        (0, 1, "←", AnchorPosition::Left),
        (1, 1, "•", AnchorPosition::Center),
        (2, 1, "→", AnchorPosition::Right),
        (0, 2, "↙", AnchorPosition::BottomLeft),
        (1, 2, "↓", AnchorPosition::Bottom),
        (2, 2, "↘", AnchorPosition::BottomRight),
    ];

    let edit_pos_toggle = ToggleButton::with_label("Vista de posición (mostrar marco y arrastrar)");
    edit_pos_toggle.set_active(initial.edit_position);
    container.append(&edit_pos_toggle);

    let margin_x_scale = Scale::with_range(GtkOrientation::Horizontal, 0.0, 400.0, 2.0);
    margin_x_scale.set_draw_value(true);
    margin_x_scale.set_value(initial.margin_x as f64);

    let margin_y_scale = Scale::with_range(GtkOrientation::Horizontal, 0.0, 400.0, 2.0);
    margin_y_scale.set_draw_value(true);
    margin_y_scale.set_value(initial.margin_y as f64);

    let grid_buttons: Rc<RefCell<Vec<(AnchorPosition, Button)>>> = Rc::new(RefCell::new(Vec::new()));
    let sync_grid_highlight = {
        let btns = grid_buttons.clone();
        move |selected: &AnchorPosition| {
            for (pos, btn) in btns.borrow().iter() {
                if pos == selected {
                    btn.add_css_class("suggested-action");
                } else {
                    btn.remove_css_class("suggested-action");
                }
            }
        }
    };

    for (col, row, symbol, pos) in anchor_defs {
        let btn = Button::with_label(symbol);
        if pos == initial.anchor {
            btn.add_css_class("suggested-action");
        }
        let anchor_c = anchor_state.clone();
        let sync_c = sync_grid_highlight.clone();
        let pos_c = pos.clone();
        btn.connect_clicked(move |_| {
            *anchor_c.borrow_mut() = pos_c.clone();
            sync_c(&pos_c);
            let mut cfg = OverlayConfig::load_or_create();
            cfg.anchor = pos_c.clone();
            let _ = cfg.save();
        });
        pos_grid.attach(&btn, col, row, 1, 1);
        grid_buttons.borrow_mut().push((pos, btn));
    }

    let grid = Grid::new();
    grid.set_row_spacing(10);
    grid.set_column_spacing(12);
    container.append(&grid);

    let add_row = |row: i32, text: &str, widget: &gtk4::Widget| {
        let lbl = Label::new(Some(text));
        lbl.set_halign(Align::Start);
        grid.attach(&lbl, 0, row, 1, 1);
        widget.set_hexpand(true);
        grid.attach(widget, 1, row, 1, 1);
    };

    // Theme preset
    let themes = StringList::new(&["discord", "minimal", "neon", "catppuccin", "custom"]);
    let theme_dd = DropDown::new(Some(themes), None::<gtk4::Expression>);
    theme_dd.set_selected(match initial.theme {
        ThemePreset::Discord => 0,
        ThemePreset::Minimal => 1,
        ThemePreset::Neon => 2,
        ThemePreset::Catppuccin => 3,
        ThemePreset::Custom => 4,
    });
    add_row(0, "Tema", theme_dd.upcast_ref());

    // Orientation
    let orients = StringList::new(&["vertical", "horizontal"]);
    let orient_dd = DropDown::new(Some(orients), None::<gtk4::Expression>);
    orient_dd.set_selected(match initial.orientation {
        Orientation::Vertical => 0,
        Orientation::Horizontal => 1,
    });
    add_row(1, "Orientación", orient_dd.upcast_ref());

    let avatar_spin = SpinButton::with_range(20.0, 96.0, 2.0);
    avatar_spin.set_value(initial.avatar_size as f64);
    add_row(2, "Tamaño avatar (px)", avatar_spin.upcast_ref());

    let font_spin = SpinButton::with_range(9.0, 28.0, 1.0);
    font_spin.set_value(initial.font_size as f64);
    add_row(3, "Tamaño texto (px)", font_spin.upcast_ref());

    let spacing_spin = SpinButton::with_range(0.0, 32.0, 1.0);
    spacing_spin.set_value(initial.spacing as f64);
    add_row(4, "Espaciado (px)", spacing_spin.upcast_ref());

    let radius_spin = SpinButton::with_range(0.0, 999.0, 1.0);
    radius_spin.set_value(initial.border_radius as f64);
    add_row(5, "Borde redondeado", radius_spin.upcast_ref());

    let opacity_spin = SpinButton::with_range(0.1, 1.0, 0.02);
    opacity_spin.set_value(initial.opacity);
    add_row(6, "Opacidad", opacity_spin.upcast_ref());

    add_row(7, "Margen X (px)", margin_x_scale.upcast_ref());
    add_row(8, "Margen Y (px)", margin_y_scale.upcast_ref());

    margin_x_scale.connect_value_changed(|s| {
        let mut cfg = OverlayConfig::load_or_create();
        cfg.margin_x = s.value() as i32;
        let _ = cfg.save();
    });
    margin_y_scale.connect_value_changed(|s| {
        let mut cfg = OverlayConfig::load_or_create();
        cfg.margin_y = s.value() as i32;
        let _ = cfg.save();
    });
    edit_pos_toggle.connect_toggled(|tb| {
        let mut cfg = OverlayConfig::load_or_create();
        cfg.edit_position = tb.is_active();
        let _ = cfg.save();
    });

    let (speaking_row, speaking_entry, speaking_picker) =
        make_color_row(&initial.speaking_color, "#3ba55d", false);
    add_row(10, "Color al hablar", speaking_row.upcast_ref());

    let (bg_row, bg_entry, bg_picker) =
        make_color_row(&initial.background_color, "rgba(18, 19, 24, 0.72)", true);
    add_row(11, "Color fondo", bg_row.upcast_ref());

    let (text_row, text_entry, text_picker) =
        make_color_row(&initial.text_color, "#f2f3f5", false);
    add_row(12, "Color texto", text_row.upcast_ref());

    let cam_w_spin = SpinButton::with_range(80.0, 480.0, 8.0);
    cam_w_spin.set_value(initial.camera_width as f64);
    add_row(13, "Ancho cámara (px)", cam_w_spin.upcast_ref());

    let cam_h_spin = SpinButton::with_range(50.0, 320.0, 5.0);
    cam_h_spin.set_value(initial.camera_height as f64);
    add_row(14, "Alto cámara (px)", cam_h_spin.upcast_ref());

    let cam_fps_spin = SpinButton::with_range(5.0, 60.0, 1.0);
    cam_fps_spin.set_value(initial.camera_fps as f64);
    add_row(15, "FPS cámaras (5–60)", cam_fps_spin.upcast_ref());

    let cam_cap_w_spin = SpinButton::with_range(160.0, 1280.0, 16.0);
    cam_cap_w_spin.set_value(initial.camera_capture_width as f64);
    add_row(16, "Resolución captura (ancho)", cam_cap_w_spin.upcast_ref());

    let cam_cap_h_spin = SpinButton::with_range(90.0, 720.0, 9.0);
    cam_cap_h_spin.set_value(initial.camera_capture_height as f64);
    add_row(17, "Resolución captura (alto)", cam_cap_h_spin.upcast_ref());

    let cam_quality_spin = SpinButton::with_range(0.30, 0.95, 0.05);
    cam_quality_spin.set_value(initial.camera_quality);
    add_row(18, "Calidad JPEG (0.30–0.95)", cam_quality_spin.upcast_ref());

    let max_cams_spin = SpinButton::with_range(0.0, 12.0, 1.0);
    max_cams_spin.set_value(initial.max_cameras as f64);
    add_row(19, "Máx. cámaras en vivo (0–12)", max_cams_spin.upcast_ref());

    let show_names_cb = CheckButton::with_label("Mostrar nombres");
    show_names_cb.set_active(initial.show_names);
    container.append(&show_names_cb);

    let show_icons_cb = CheckButton::with_label("Mostrar iconos de estado (MUTE / DEAF / CAM)");
    show_icons_cb.set_active(initial.show_status_icons);
    container.append(&show_icons_cb);

    let show_cams_cb = CheckButton::with_label("Mostrar cámaras en vivo (Fase 2)");
    show_cams_cb.set_active(initial.show_cameras);
    container.append(&show_cams_cb);

    let only_speaking_cb = CheckButton::with_label("Solo mostrar a quien está hablando");
    only_speaking_cb.set_active(initial.only_show_speaking);
    container.append(&only_speaking_cb);

    let hide_empty_cb = CheckButton::with_label("Ocultar cuando no hay llamada");
    hide_empty_cb.set_active(initial.hide_when_empty);
    container.append(&hide_empty_cb);

    let click_through_cb = CheckButton::with_label("Click-through (los clics atraviesan el overlay)");
    click_through_cb.set_active(initial.click_through);
    container.append(&click_through_cb);

    let autostart_cb = CheckButton::with_label("Iniciar con el sistema (Autostart)");
    autostart_cb.set_active(is_autostart_enabled());
    container.append(&autostart_cb);

    let status_lbl = Label::new(Some(""));
    status_lbl.set_halign(Align::Start);
    container.append(&status_lbl);

    let status_autostart_c = status_lbl.clone();
    autostart_cb.connect_toggled(move |cb| match set_autostart_enabled(cb.is_active()) {
        Ok(()) => {
            if cb.is_active() {
                status_autostart_c.set_text("Autostart activado (~/.config/autostart/).");
            } else {
                status_autostart_c.set_text("Autostart desactivado.");
            }
        }
        Err(e) => status_autostart_c.set_text(&e),
    });

    // Legacy Discord IPC options hidden behind an expander so Vesktop users see a clean UI
    let adv_expander = Expander::new(Some("Avanzado (Discord IPC legado)"));
    let adv_box = GtkBox::new(GtkOrientation::Vertical, 6);
    adv_box.set_margin_top(6);
    let cid_lbl = Label::new(Some("Discord Client ID (solo si usas --ipc):"));
    cid_lbl.set_halign(Align::Start);
    let client_id_entry = Entry::builder().text(&initial.client_id).build();
    adv_box.append(&cid_lbl);
    adv_box.append(&client_id_entry);
    adv_expander.set_child(Some(&adv_box));
    container.append(&adv_expander);

    let save_btn = Button::with_label("Guardar y aplicar");
    save_btn.add_css_class("suggested-action");
    container.append(&save_btn);

    let css_note = Label::new(Some(&format!(
        "CSS avanzado: {}",
        OverlayConfig::custom_css_path().display()
    )));
    css_note.set_wrap(true);
    css_note.set_halign(Align::Start);
    container.append(&css_note);

    // Selecting a preset updates the color/radius fields immediately
    let speaking_c = speaking_entry.clone();
    let speaking_p = speaking_picker.clone();
    let bg_c = bg_entry.clone();
    let bg_p = bg_picker.clone();
    let text_c = text_entry.clone();
    let text_p = text_picker.clone();
    let radius_c = radius_spin.clone();
    let opacity_c = opacity_spin.clone();
    theme_dd.connect_selected_notify(move |dd| {
        let preset = match dd.selected() {
            0 => ThemePreset::Discord,
            1 => ThemePreset::Minimal,
            2 => ThemePreset::Neon,
            3 => ThemePreset::Catppuccin,
            _ => ThemePreset::Custom,
        };
        if preset != ThemePreset::Custom {
            let mut tmp = OverlayConfig::default();
            tmp.apply_preset(preset);
            speaking_c.set_text(&tmp.speaking_color);
            speaking_p.set_rgba(&parse_rgba(&tmp.speaking_color, "#3ba55d"));
            bg_c.set_text(&tmp.background_color);
            bg_p.set_rgba(&parse_rgba(&tmp.background_color, "rgba(18, 19, 24, 0.72)"));
            text_c.set_text(&tmp.text_color);
            text_p.set_rgba(&parse_rgba(&tmp.text_color, "#f2f3f5"));
            radius_c.set_value(tmp.border_radius as f64);
            opacity_c.set_value(tmp.opacity);
        }
    });

    let anchor_save = anchor_state.clone();
    let edit_pos_save = edit_pos_toggle.clone();
    let mons_save = monitors_rc.clone();
    let mon_dd_save = monitor_dd.clone();
    save_btn.connect_clicked(move |_| {
        let mut cfg = OverlayConfig::default();
        if let Some((conn, _)) = mons_save.get(mon_dd_save.selected() as usize) {
            cfg.monitor = conn.clone();
        }
        cfg.theme = match theme_dd.selected() {
            0 => ThemePreset::Discord,
            1 => ThemePreset::Minimal,
            2 => ThemePreset::Neon,
            3 => ThemePreset::Catppuccin,
            _ => ThemePreset::Custom,
        };
        cfg.anchor = anchor_save.borrow().clone();
        cfg.orientation = match orient_dd.selected() {
            0 => Orientation::Vertical,
            _ => Orientation::Horizontal,
        };
        cfg.avatar_size = avatar_spin.value() as i32;
        cfg.font_size = font_spin.value() as i32;
        cfg.spacing = spacing_spin.value() as i32;
        cfg.border_radius = radius_spin.value() as i32;
        cfg.opacity = opacity_spin.value();
        cfg.margin_x = margin_x_scale.value() as i32;
        cfg.margin_y = margin_y_scale.value() as i32;
        cfg.edit_position = edit_pos_save.is_active();
        cfg.speaking_color = speaking_entry.text().to_string();
        cfg.background_color = bg_entry.text().to_string();
        cfg.text_color = text_entry.text().to_string();
        cfg.client_id = client_id_entry.text().to_string();
        cfg.camera_width = cam_w_spin.value() as i32;
        cfg.camera_height = cam_h_spin.value() as i32;
        cfg.max_cameras = max_cams_spin.value() as i32;
        cfg.camera_fps = cam_fps_spin.value() as i32;
        cfg.camera_capture_width = cam_cap_w_spin.value() as i32;
        cfg.camera_capture_height = cam_cap_h_spin.value() as i32;
        cfg.camera_quality = cam_quality_spin.value();
        cfg.show_names = show_names_cb.is_active();
        cfg.show_status_icons = show_icons_cb.is_active();
        cfg.show_cameras = show_cams_cb.is_active();
        cfg.only_show_speaking = only_speaking_cb.is_active();
        cfg.hide_when_empty = hide_empty_cb.is_active();
        cfg.click_through = click_through_cb.is_active();

        match cfg.save() {
            Ok(()) => status_lbl.set_text("Guardado. El overlay se actualizará automáticamente."),
            Err(e) => status_lbl.set_text(&format!("Error al guardar: {e}")),
        }
    });

    window.present();
}
