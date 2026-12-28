use crate::config::OverlayConfig;
use crate::discord_ipc::{ConnectionStatus, OverlayState, VoiceParticipant};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Latest JPEG frame bytes per Discord user_id, plus a monotonic version counter.
pub type FrameStore = Arc<Mutex<(u64, HashMap<String, Vec<u8>>)>>;

pub type HeartbeatStore = Arc<AtomicU64>;

pub fn new_heartbeat_store() -> HeartbeatStore {
    Arc::new(AtomicU64::new(0))
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize)]
pub struct CameraSettings {
    pub fps: i32,
    pub capture_width: i32,
    pub capture_height: i32,
    pub quality: f64,
    pub show_cameras: bool,
    pub max_cameras: i32,
}

impl From<&OverlayConfig> for CameraSettings {
    fn from(cfg: &OverlayConfig) -> Self {
        Self {
            fps: cfg.camera_fps.clamp(5, 60),
            capture_width: cfg.camera_capture_width.clamp(160, 1280),
            capture_height: cfg.camera_capture_height.clamp(90, 720),
            quality: cfg.camera_quality.clamp(0.30, 0.95),
            show_cameras: cfg.show_cameras,
            max_cameras: cfg.max_cameras.clamp(0, 12),
        }
    }
}

pub type CameraSettingsStore = Arc<Mutex<CameraSettings>>;

pub fn new_frame_store() -> FrameStore {
    Arc::new(Mutex::new((0, HashMap::new())))
}

pub fn new_camera_settings_store(cfg: &OverlayConfig) -> CameraSettingsStore {
    Arc::new(Mutex::new(CameraSettings::from(cfg)))
}

#[derive(Debug, Deserialize)]
struct BridgePayload {
    #[serde(default)]
    channel_name: Option<String>,
    #[serde(default)]
    participants: Vec<BridgeParticipant>,
}

#[derive(Debug, Deserialize)]
struct BridgeParticipant {
    id: String,
    #[serde(default = "default_name")]
    display_name: String,
    #[serde(default)]
    avatar_hash: Option<String>,
    #[serde(default)]
    speaking: bool,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    deafened: bool,
    #[serde(default)]
    camera_on: bool,
}

#[derive(Debug, Deserialize)]
struct FramePayload {
    user_id: String,
    jpeg_base64: String,
}

fn default_name() -> String {
    "Usuario".to_string()
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    // Strip optional data URL prefix ("data:image/jpeg;base64,")
    let raw = match input.split_once(',') {
        Some((_, rest)) => rest,
        None => input,
    };

    let mut out = Vec::with_capacity(raw.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;

    for b in raw.bytes() {
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }

    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn write_http_response(stream: &mut TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: application/json\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n\
         {body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn read_http_request(stream: &mut TcpStream) -> Option<(String, String, String)> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 8192];
    let header_end;

    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    }

    let header_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = header_str.lines();
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let content_length: usize = lines
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") {
                v.trim().parse().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);

    // Guard against absurdly large payloads (4 MB max for JPEG frames)
    if content_length > 4 * 1024 * 1024 {
        return None;
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);

    let body_str = String::from_utf8_lossy(&body).to_string();
    Some((method, path, body_str))
}

fn handle_client(
    mut stream: TcpStream,
    tx: &Sender<OverlayState>,
    frames: &FrameStore,
    cam_settings: &CameraSettingsStore,
    last_seen: &AtomicU64,
    addr_label: &str,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let Some((method, path, body)) = read_http_request(&mut stream) else {
        return;
    };

    if method == "OPTIONS" {
        write_http_response(&mut stream, "204 No Content", "");
        return;
    }

    if method == "GET" && path == "/health" {
        let last = last_seen.load(Ordering::Relaxed);
        let now = now_unix_secs();
        let secs = if last == 0 {
            None
        } else {
            Some(now.saturating_sub(last))
        };
        let connected = secs.map(|s| s <= 10).unwrap_or(false);
        let json = match secs {
            Some(s) => format!(
                r#"{{"ok":true,"vesktop_connected":{connected},"seconds_since_last_state":{s}}}"#
            ),
            None => r#"{"ok":true,"vesktop_connected":false,"seconds_since_last_state":null}"#
                .to_string(),
        };
        write_http_response(&mut stream, "200 OK", &json);
        return;
    }

    if method == "GET" && path == "/config" {
        let json = cam_settings
            .lock()
            .ok()
            .and_then(|g| serde_json::to_string(&*g).ok())
            .unwrap_or_else(|| {
                r#"{"fps":15,"capture_width":320,"capture_height":180,"quality":0.78,"show_cameras":true,"max_cameras":3}"#
                    .to_string()
            });
        write_http_response(&mut stream, "200 OK", &json);
        return;
    }

    if method == "POST" && path == "/state" {
        match serde_json::from_str::<BridgePayload>(&body) {
            Ok(payload) => {
                last_seen.store(now_unix_secs(), Ordering::Relaxed);
                // Drop cached camera frames for users who left or turned off their camera.
                if let Ok(mut guard) = frames.lock() {
                    let active_cams: std::collections::HashSet<&str> = payload
                        .participants
                        .iter()
                        .filter(|p| p.camera_on)
                        .map(|p| p.id.as_str())
                        .collect();
                    guard.1.retain(|uid, _| active_cams.contains(uid.as_str()));
                }

                let mut participants: Vec<VoiceParticipant> = payload
                    .participants
                    .into_iter()
                    .map(|p| VoiceParticipant {
                        id: p.id,
                        display_name: p.display_name,
                        avatar_hash: p.avatar_hash,
                        speaking: p.speaking,
                        muted: p.muted,
                        deafened: p.deafened,
                        camera_on: p.camera_on,
                    })
                    .collect();

                participants.sort_by(|a, b| {
                    a.display_name
                        .to_lowercase()
                        .cmp(&b.display_name.to_lowercase())
                        .then_with(|| a.id.cmp(&b.id))
                });

                let _ = tx.send(OverlayState {
                    status: ConnectionStatus::Connected(addr_label.to_string()),
                    channel_name: payload.channel_name,
                    participants,
                });

                write_http_response(&mut stream, "200 OK", r#"{"ok":true}"#);
            }
            Err(e) => {
                let msg = format!(
                    r#"{{"ok":false,"error":"{}"}}"#,
                    e.to_string().replace('"', "'")
                );
                write_http_response(&mut stream, "400 Bad Request", &msg);
            }
        }
        return;
    }

    if method == "POST" && path == "/frame" {
        match serde_json::from_str::<FramePayload>(&body) {
            Ok(frame) => {
                if let Some(jpeg) = decode_base64(&frame.jpeg_base64) {
                    last_seen.store(now_unix_secs(), Ordering::Relaxed);
                    if let Ok(mut guard) = frames.lock() {
                        guard.0 = guard.0.wrapping_add(1);
                        guard.1.insert(frame.user_id, jpeg);
                    }
                    write_http_response(&mut stream, "200 OK", r#"{"ok":true}"#);
                } else {
                    write_http_response(
                        &mut stream,
                        "400 Bad Request",
                        r#"{"ok":false,"error":"invalid base64"}"#,
                    );
                }
            }
            Err(e) => {
                let msg = format!(
                    r#"{{"ok":false,"error":"{}"}}"#,
                    e.to_string().replace('"', "'")
                );
                write_http_response(&mut stream, "400 Bad Request", &msg);
            }
        }
        return;
    }

    write_http_response(&mut stream, "404 Not Found", r#"{"ok":false,"error":"not found"}"#);
}

pub fn spawn_bridge_server(
    port: u16,
    tx: Sender<OverlayState>,
    frames: FrameStore,
    cam_settings: CameraSettingsStore,
    last_seen: HeartbeatStore,
) {
    thread::spawn(move || {
        let addr = format!("127.0.0.1:{port}");
        let listener = match TcpListener::bind(&addr) {
            Ok(l) => {
                eprintln!(
                    "[overlay] Bridge Vesktop/Vencord escuchando en http://{addr} (/state, /frame, /config)"
                );
                l
            }
            Err(e) => {
                eprintln!("[overlay] No se pudo abrir bridge en {addr}: {e}");
                let _ = tx.send(OverlayState::empty(ConnectionStatus::Disconnected(format!(
                    "Puerto {port} ocupado: {e}"
                ))));
                return;
            }
        };

        let label = format!("bridge:{port}");
        for incoming in listener.incoming() {
            if let Ok(stream) = incoming {
                let tx = tx.clone();
                let frames = frames.clone();
                let cam_settings = cam_settings.clone();
                let last_seen = last_seen.clone();
                let label = label.clone();
                thread::spawn(move || {
                    handle_client(stream, &tx, &frames, &cam_settings, &last_seen, &label);
                });
            }
        }
    });
}
