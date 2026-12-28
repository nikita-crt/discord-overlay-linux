use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum AnchorPosition {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreset {
    Discord,
    Minimal,
    Neon,
    Catppuccin,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    /// Optional Discord Application ID used for RPC handshake.
    /// For live voice events, register an app at discord.com/developers and set client_id + client_secret.
    pub client_id: String,
    #[serde(default)]
    pub client_secret: String,
    #[serde(default)]
    pub access_token: String,
    /// Local HTTP bridge port for Vesktop/Vencord (zero OAuth2 required).
    pub bridge_port: u16,
    /// Target Wayland monitor connector name (e.g. "eDP-1", "HDMI-A-1"). Empty = compositor default.
    pub monitor: String,
    pub theme: ThemePreset,
    pub anchor: AnchorPosition,
    pub orientation: Orientation,
    pub margin_x: i32,
    pub margin_y: i32,
    pub avatar_size: i32,
    pub font_size: i32,
    pub spacing: i32,
    pub border_radius: i32,
    pub opacity: f64,
    pub show_names: bool,
    pub show_status_icons: bool,
    pub show_cameras: bool,
    pub max_cameras: i32,
    pub camera_width: i32,
    pub camera_height: i32,
    pub camera_fps: i32,
    pub camera_capture_width: i32,
    pub camera_capture_height: i32,
    pub camera_quality: f64,
    pub only_show_speaking: bool,
    pub hide_when_empty: bool,
    pub click_through: bool,
    pub edit_position: bool,
    pub speaking_color: String,
    pub background_color: String,
    pub text_color: String,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            client_id: "207646673902501888".to_string(),
            client_secret: String::new(),
            access_token: String::new(),
            bridge_port: 17420,
            monitor: String::new(),
            theme: ThemePreset::Discord,
            anchor: AnchorPosition::TopLeft,
            orientation: Orientation::Vertical,
            margin_x: 18,
            margin_y: 18,
            avatar_size: 40,
            font_size: 13,
            spacing: 8,
            border_radius: 12,
            opacity: 0.96,
            show_names: true,
            show_status_icons: true,
            show_cameras: true,
            max_cameras: 3,
            camera_width: 176,
            camera_height: 100,
            camera_fps: 15,
            camera_capture_width: 320,
            camera_capture_height: 180,
            camera_quality: 0.78,
            only_show_speaking: false,
            hide_when_empty: true,
            click_through: true,
            edit_position: false,
            speaking_color: "#3ba55d".to_string(),
            background_color: "rgba(18, 19, 24, 0.72)".to_string(),
            text_color: "#f2f3f5".to_string(),
        }
    }
}

impl OverlayConfig {
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("discord-overlay-linux")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn custom_css_path() -> PathBuf {
        Self::config_dir().join("custom.css")
    }

    pub fn load_or_create() -> Self {
        let path = Self::config_path();
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(cfg) = toml::from_str::<OverlayConfig>(&content) {
                return cfg;
            }
        }
        let default = Self::default();
        let _ = default.save();
        let _ = Self::ensure_custom_css_template();
        default
    }

    pub fn save(&self) -> Result<(), String> {
        let dir = Self::config_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
        let raw = toml::to_string_pretty(self).map_err(|e| format!("Serialize error: {e}"))?;
        fs::write(Self::config_path(), raw).map_err(|e| format!("Write error: {e}"))?;
        Ok(())
    }

    pub fn ensure_custom_css_template() -> Result<(), String> {
        let path = Self::custom_css_path();
        if path.exists() {
            return Ok(());
        }
        fs::create_dir_all(Self::config_dir()).map_err(|e| e.to_string())?;
        let template = r#"/* Personalización avanzada de discord-overlay-linux
 * Este archivo se recarga automáticamente en caliente.
 *
 * Clases disponibles:
 *   .overlay-root     - Contenedor principal de la lista
 *   .participant      - Tarjeta de cada usuario
 *   .participant.speaking - Estado cuando el usuario está hablando
 *   .participant.muted    - Estado cuando el usuario está silenciado
 *   .avatar-frame     - Marco circular del avatar
 *   .avatar-fallback  - Iniciales cuando no hay imagen de avatar
 *   .display-name     - Nombre del usuario
 *   .status-icons     - Iconos de mute / deafen / cámara
 */

/* Ejemplo: activar fondo más difuso
.participant {
    backdrop-filter: blur(8px);
}
*/
"#;
        fs::write(path, template).map_err(|e| e.to_string())
    }

    pub fn apply_preset(&mut self, preset: ThemePreset) {
        self.theme = preset.clone();
        match preset {
            ThemePreset::Discord => {
                self.speaking_color = "#3ba55d".to_string();
                self.background_color = "rgba(30, 31, 34, 0.78)".to_string();
                self.text_color = "#f2f3f5".to_string();
                self.border_radius = 12;
                self.opacity = 0.96;
            }
            ThemePreset::Minimal => {
                self.speaking_color = "#57f287".to_string();
                self.background_color = "rgba(0, 0, 0, 0.35)".to_string();
                self.text_color = "#ffffff".to_string();
                self.border_radius = 999;
                self.opacity = 0.92;
            }
            ThemePreset::Neon => {
                self.speaking_color = "#00f5d4".to_string();
                self.background_color = "rgba(13, 10, 28, 0.78)".to_string();
                self.text_color = "#f8f9ff".to_string();
                self.border_radius = 14;
                self.opacity = 0.98;
            }
            ThemePreset::Catppuccin => {
                self.speaking_color = "#a6e3a1".to_string();
                self.background_color = "rgba(30, 30, 46, 0.84)".to_string();
                self.text_color = "#cdd6f4".to_string();
                self.border_radius = 14;
                self.opacity = 0.96;
            }
            ThemePreset::Custom => {}
        }
    }

    pub fn build_css(&self) -> String {
        let avatar_radius = (self.avatar_size / 2).max(4);
        let base_css = format!(
            r#"
window.overlay-window {{
    background-color: transparent;
}}

.overlay-root {{
    opacity: {opacity:.2};
}}

.overlay-root.editing-position {{
    border: 2px dashed {speaking};
    border-radius: {radius}px;
    background-color: rgba(18, 19, 24, 0.45);
    padding: 8px;
}}

.position-badge {{
    background-color: {speaking};
    color: #0b1015;
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 11px;
    font-weight: 700;
}}

.participant {{
    background-color: {bg};
    color: {fg};
    border-radius: {radius}px;
    border: 2px solid transparent;
    padding: 6px 10px;
    transition: all 140ms ease-in-out;
}}

.participant.speaking {{
    border-color: {speaking};
    box-shadow: 0 0 12px {speaking};
}}

.participant.muted {{
    opacity: 0.72;
}}

.avatar-frame {{
    min-width: {avatar}px;
    min-height: {avatar}px;
    border-radius: {avatar_radius}px;
    border: 2px solid rgba(255, 255, 255, 0.14);
    background-color: rgba(88, 101, 242, 0.85);
}}

.participant.speaking .avatar-frame {{
    border-color: {speaking};
}}

.camera-frame {{
    border-radius: {cam_radius}px;
    border: 2px solid rgba(255, 255, 255, 0.16);
    background-color: rgba(0, 0, 0, 0.65);
}}

.participant.speaking .camera-frame {{
    border-color: {speaking};
}}

.participant.has-camera {{
    padding: 6px;
    border-radius: {cam_card_radius}px;
}}

.avatar-fallback {{
    color: #ffffff;
    font-weight: 700;
    font-size: {initials_size}px;
}}

.display-name {{
    color: {fg};
    font-size: {font}px;
    font-weight: 600;
}}

.status-icons {{
    font-size: {icon_size}px;
    color: rgba(255, 255, 255, 0.85);
}}

.status-chip {{
    background-color: rgba(237, 66, 69, 0.85);
    color: #ffffff;
    border-radius: 6px;
    padding: 1px 5px;
    font-size: 11px;
    font-weight: 700;
}}

.status-chip.cam {{
    background-color: rgba(88, 101, 242, 0.90);
}}

.status-banner {{
    background-color: {bg};
    color: {fg};
    border-radius: {radius}px;
    padding: 6px 12px;
    font-size: 12px;
}}
"#,
            opacity = self.opacity.clamp(0.1, 1.0),
            bg = self.background_color,
            fg = self.text_color,
            radius = self.border_radius.max(0),
            speaking = self.speaking_color,
            avatar = self.avatar_size.max(20),
            avatar_radius = avatar_radius,
            cam_radius = (self.border_radius - 2).clamp(4, 16),
            cam_card_radius = self.border_radius.clamp(6, 18),
            initials_size = (self.avatar_size / 2 - 4).max(11),
            font = self.font_size.max(9),
            icon_size = (self.font_size - 1).max(10),
        );

        let custom = fs::read_to_string(Self::custom_css_path()).unwrap_or_default();
        format!("{base_css}\n{custom}")
    }

    pub fn last_modified_stamp() -> Option<(Option<SystemTime>, Option<SystemTime>)> {
        let cfg_t = fs::metadata(Self::config_path())
            .ok()
            .and_then(|m| m.modified().ok());
        let css_t = fs::metadata(Self::custom_css_path())
            .ok()
            .and_then(|m| m.modified().ok());
        Some((cfg_t, css_t))
    }
}
