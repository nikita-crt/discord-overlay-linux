use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceParticipant {
    pub id: String,
    pub display_name: String,
    pub avatar_hash: Option<String>,
    pub speaking: bool,
    pub muted: bool,
    pub deafened: bool,
    pub camera_on: bool,
}

impl VoiceParticipant {
    pub fn initials(&self) -> String {
        self.display_name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(2)
            .collect::<String>()
            .to_uppercase()
    }
}

#[derive(Debug, Clone)]
pub enum ConnectionStatus {
    Connecting,
    Connected(#[allow(dead_code)] String),
    WaitingForSocket,
    Disconnected(String),
}

#[derive(Debug, Clone)]
pub struct OverlayState {
    pub status: ConnectionStatus,
    #[allow(dead_code)]
    pub channel_name: Option<String>,
    pub participants: Vec<VoiceParticipant>,
}

impl OverlayState {
    pub fn empty(status: ConnectionStatus) -> Self {
        Self {
            status,
            channel_name: None,
            participants: Vec::new(),
        }
    }

    pub fn demo() -> Self {
        Self {
            status: ConnectionStatus::Connected("Modo Demo".to_string()),
            channel_name: Some("General (Demo 8)".to_string()),
            participants: vec![
                VoiceParticipant { id: "1".into(), display_name: "Alex".into(), avatar_hash: None, speaking: true, muted: false, deafened: false, camera_on: true },
                VoiceParticipant { id: "2".into(), display_name: "Diego".into(), avatar_hash: None, speaking: false, muted: false, deafened: false, camera_on: true },
                VoiceParticipant { id: "3".into(), display_name: "Elena".into(), avatar_hash: None, speaking: false, muted: false, deafened: false, camera_on: false },
                VoiceParticipant { id: "4".into(), display_name: "Lucas".into(), avatar_hash: None, speaking: false, muted: true, deafened: false, camera_on: true },
                VoiceParticipant { id: "5".into(), display_name: "Mateo".into(), avatar_hash: None, speaking: false, muted: true, deafened: false, camera_on: false },
                VoiceParticipant { id: "6".into(), display_name: "Nana".into(), avatar_hash: None, speaking: false, muted: false, deafened: true, camera_on: true },
                VoiceParticipant { id: "7".into(), display_name: "Sofía".into(), avatar_hash: None, speaking: false, muted: false, deafened: false, camera_on: true },
                VoiceParticipant { id: "8".into(), display_name: "Valentina".into(), avatar_hash: None, speaking: false, muted: false, deafened: false, camera_on: false },
            ],
        }
    }
}

fn find_ipc_socket() -> Option<PathBuf> {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));

    let prefixes = [
        runtime_dir.clone(),
        runtime_dir.join("app/com.discordapp.Discord"),
        runtime_dir.join(".flatpak/dev.vencord.Vesktop/xdg-run"),
        runtime_dir.join(".flatpak/com.discordapp.Discord/xdg-run"),
    ];

    for dir in prefixes {
        for i in 0..10 {
            let candidate = dir.join(format!("discord-ipc-{i}"));
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

fn write_packet(stream: &mut UnixStream, opcode: u32, payload: &Value) -> std::io::Result<()> {
    let data = serde_json::to_vec(payload)?;
    let mut buf = Vec::with_capacity(8 + data.len());
    buf.extend_from_slice(&opcode.to_le_bytes());
    buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
    buf.extend_from_slice(&data);
    stream.write_all(&buf)?;
    stream.flush()
}

fn read_packet(stream: &mut UnixStream) -> std::io::Result<(u32, Value)> {
    let mut header = [0u8; 8];
    stream.read_exact(&mut header)?;
    let opcode = u32::from_le_bytes(header[0..4].try_into().unwrap());
    let length = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body)?;
    let json = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
    Ok((opcode, json))
}

fn next_nonce() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("dol-{nanos}")
}

fn parse_participant(entry: &Value) -> Option<VoiceParticipant> {
    let user = entry.get("user")?;
    let id = user.get("id")?.as_str()?.to_string();

    let display_name = entry
        .get("nick")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| user.get("global_name").and_then(|v| v.as_str()))
        .or_else(|| user.get("username").and_then(|v| v.as_str()))
        .unwrap_or("Usuario")
        .to_string();

    let avatar_hash = user
        .get("avatar")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let vs = entry.get("voice_state").unwrap_or(&Value::Null);
    let muted = vs.get("self_mute").and_then(|v| v.as_bool()).unwrap_or(false)
        || vs.get("mute").and_then(|v| v.as_bool()).unwrap_or(false);
    let deafened = vs.get("self_deaf").and_then(|v| v.as_bool()).unwrap_or(false)
        || vs.get("deaf").and_then(|v| v.as_bool()).unwrap_or(false);
    let camera_on = vs
        .get("self_video")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    Some(VoiceParticipant {
        id,
        display_name,
        avatar_hash,
        speaking: false,
        muted,
        deafened,
        camera_on,
    })
}

fn subscribe_event(stream: &mut UnixStream, evt: &str, args: Value) -> std::io::Result<()> {
    let payload = json!({
        "cmd": "SUBSCRIBE",
        "evt": evt,
        "args": args,
        "nonce": next_nonce()
    });
    write_packet(stream, OP_FRAME, &payload)
}

fn request_selected_channel(stream: &mut UnixStream) -> std::io::Result<()> {
    let payload = json!({
        "cmd": "GET_SELECTED_VOICE_CHANNEL",
        "args": {},
        "nonce": next_nonce()
    });
    write_packet(stream, OP_FRAME, &payload)
}

fn send_authorize(stream: &mut UnixStream, client_id: &str) -> std::io::Result<()> {
    let payload = json!({
        "cmd": "AUTHORIZE",
        "args": {
            "client_id": client_id,
            "scopes": ["rpc", "rpc.voice.read"]
        },
        "nonce": next_nonce()
    });
    write_packet(stream, OP_FRAME, &payload)
}

fn send_authenticate(stream: &mut UnixStream, access_token: &str) -> std::io::Result<()> {
    let payload = json!({
        "cmd": "AUTHENTICATE",
        "args": {
            "access_token": access_token
        },
        "nonce": next_nonce()
    });
    write_packet(stream, OP_FRAME, &payload)
}

fn exchange_code_for_token(client_id: &str, client_secret: &str, code: &str) -> Result<String, String> {
    let cid = client_id.trim();
    let csec = client_secret.trim();
    let result = ureq::post("https://discord.com/api/oauth2/token").send_form(&[
        ("client_id", cid),
        ("client_secret", csec),
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", "http://127.0.0.1"),
    ]);

    let resp = match result {
        Ok(r) => r,
        Err(ureq::Error::Status(status, r)) => {
            let body = r.into_string().unwrap_or_default();
            return Err(format!(
                "Error OAuth2 HTTP {status} de Discord: {body}"
            ));
        }
        Err(e) => return Err(format!("Error al pedir token OAuth2: {e}")),
    };

    let json: Value = serde_json::from_reader(resp.into_reader())
        .map_err(|e| format!("Respuesta inválida de OAuth2: {e}"))?;

    json.get("access_token")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| format!("No se recibió access_token: {json}"))
}

fn subscribe_channel_events(stream: &mut UnixStream, channel_id: &str) -> std::io::Result<()> {
    let args = json!({ "channel_id": channel_id });
    for evt in [
        "VOICE_STATE_CREATE",
        "VOICE_STATE_UPDATE",
        "VOICE_STATE_DELETE",
        "SPEAKING_START",
        "SPEAKING_STOP",
    ] {
        subscribe_event(stream, evt, args.clone())?;
    }
    Ok(())
}

pub fn spawn_ipc_listener(
    client_id: String,
    client_secret: String,
    initial_access_token: String,
    tx: Sender<OverlayState>,
) {
    thread::spawn(move || {
        let mut access_token = initial_access_token;
        loop {
        let Some(socket_path) = find_ipc_socket() else {
            let _ = tx.send(OverlayState::empty(ConnectionStatus::WaitingForSocket));
            thread::sleep(Duration::from_secs(2));
            continue;
        };

        let _ = tx.send(OverlayState::empty(ConnectionStatus::Connecting));
        let mut stream = match UnixStream::connect(&socket_path) {
            Ok(s) => s,
            Err(e) => {
                let _ = tx.send(OverlayState::empty(ConnectionStatus::Disconnected(
                    format!("No se pudo conectar a Discord IPC: {e}"),
                )));
                thread::sleep(Duration::from_secs(2));
                continue;
            }
        };

        let handshake = json!({
            "v": 1,
            "client_id": client_id,
        });
        if let Err(e) = write_packet(&mut stream, OP_HANDSHAKE, &handshake) {
            let _ = tx.send(OverlayState::empty(ConnectionStatus::Disconnected(
                format!("Error handshake: {e}"),
            )));
            thread::sleep(Duration::from_secs(2));
            continue;
        }

        let socket_label = socket_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("discord-ipc")
            .to_string();

        let mut participants: HashMap<String, VoiceParticipant> = HashMap::new();
        let mut current_channel_id: Option<String> = None;
        let mut current_channel_name: Option<String> = None;

        let emit = |tx: &Sender<OverlayState>,
                    label: &str,
                    ch_name: &Option<String>,
                    map: &HashMap<String, VoiceParticipant>| {
            let mut list: Vec<VoiceParticipant> = map.values().cloned().collect();
            list.sort_by(|a, b| {
                a.display_name
                    .to_lowercase()
                    .cmp(&b.display_name.to_lowercase())
                    .then_with(|| a.id.cmp(&b.id))
            });
            let _ = tx.send(OverlayState {
                status: ConnectionStatus::Connected(label.to_string()),
                channel_name: ch_name.clone(),
                participants: list,
            });
        };

        loop {
            let (opcode, msg) = match read_packet(&mut stream) {
                Ok(p) => p,
                Err(_) => {
                    let _ = tx.send(OverlayState::empty(ConnectionStatus::Disconnected(
                        "Conexión cerrada con Discord/Vesktop".to_string(),
                    )));
                    break;
                }
            };

            match opcode {
                OP_PING => {
                    let _ = write_packet(&mut stream, OP_PONG, &msg);
                    continue;
                }
                OP_CLOSE => {
                    let _ = tx.send(OverlayState::empty(ConnectionStatus::Disconnected(
                        "Discord cerró la sesión IPC".to_string(),
                    )));
                    break;
                }
                _ => {}
            }

            let evt = msg.get("evt").and_then(|v| v.as_str()).unwrap_or("");
            let cmd = msg.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
            let data = msg.get("data").unwrap_or(&Value::Null);

            match evt {
                "READY" => {
                    eprintln!("[overlay] Conectado a {socket_label}");
                    if !access_token.trim().is_empty() {
                        let _ = send_authenticate(&mut stream, access_token.trim());
                    } else if !client_secret.trim().is_empty() {
                        eprintln!("[overlay] Solicitando autorización RPC en Discord/Vesktop...");
                        let _ = send_authorize(&mut stream, client_id.trim());
                    } else {
                        eprintln!(
                            "[overlay] Aviso: falta client_secret para autenticar eventos de voz (error 4006)."
                        );
                        eprintln!(
                            "[overlay] Configura client_id + client_secret en {}",
                            crate::config::OverlayConfig::config_path().display()
                        );
                        let _ = subscribe_event(&mut stream, "VOICE_CHANNEL_SELECT", json!({}));
                        let _ = request_selected_channel(&mut stream);
                    }
                    emit(&tx, &socket_label, &current_channel_name, &participants);
                }
                "ERROR" => {
                    let code = data.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
                    let message = data
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Error desconocido");
                    eprintln!("[overlay] IPC ERROR ({cmd}) [{code}]: {message}");

                    if cmd == "AUTHENTICATE" && !client_secret.is_empty() {
                        access_token.clear();
                        let _ = send_authorize(&mut stream, &client_id);
                    } else if code == 4006 {
                        let _ = tx.send(OverlayState::empty(ConnectionStatus::Disconnected(
                            "Falta autorización RPC (client_id + client_secret en config.toml)"
                                .to_string(),
                        )));
                    }
                }
                "VOICE_CHANNEL_SELECT" => {
                    participants.clear();
                    if let Some(ch_id) = data.get("channel_id").and_then(|v| v.as_str()) {
                        current_channel_id = Some(ch_id.to_string());
                        let _ = subscribe_channel_events(&mut stream, ch_id);
                        let _ = request_selected_channel(&mut stream);
                    } else {
                        current_channel_id = None;
                        current_channel_name = None;
                        emit(&tx, &socket_label, &current_channel_name, &participants);
                    }
                }
                "VOICE_STATE_CREATE" | "VOICE_STATE_UPDATE" => {
                    if let Some(mut p) = parse_participant(data) {
                        if let Some(prev) = participants.get(&p.id) {
                            p.speaking = prev.speaking;
                        }
                        participants.insert(p.id.clone(), p);
                        emit(&tx, &socket_label, &current_channel_name, &participants);
                    }
                }
                "VOICE_STATE_DELETE" => {
                    if let Some(id) = data
                        .get("user")
                        .and_then(|u| u.get("id"))
                        .and_then(|v| v.as_str())
                    {
                        participants.remove(id);
                        emit(&tx, &socket_label, &current_channel_name, &participants);
                    }
                }
                "SPEAKING_START" => {
                    if let Some(id) = data.get("user_id").and_then(|v| v.as_str()) {
                        if let Some(p) = participants.get_mut(id) {
                            p.speaking = true;
                            emit(&tx, &socket_label, &current_channel_name, &participants);
                        }
                    }
                }
                "SPEAKING_STOP" => {
                    if let Some(id) = data.get("user_id").and_then(|v| v.as_str()) {
                        if let Some(p) = participants.get_mut(id) {
                            p.speaking = false;
                            emit(&tx, &socket_label, &current_channel_name, &participants);
                        }
                    }
                }
                _ => {
                    if cmd == "AUTHORIZE" && evt != "ERROR" {
                        if let Some(code) = data.get("code").and_then(|v| v.as_str()) {
                            match exchange_code_for_token(&client_id, &client_secret, code) {
                                Ok(tok) => {
                                    eprintln!("[overlay] Token OAuth2 obtenido y guardado.");
                                    access_token = tok.clone();
                                    let mut cfg = crate::config::OverlayConfig::load_or_create();
                                    cfg.access_token = tok.clone();
                                    let _ = cfg.save();
                                    let _ = send_authenticate(&mut stream, &tok);
                                }
                                Err(err) => eprintln!("[overlay] {err}"),
                            }
                        }
                    } else if cmd == "AUTHENTICATE" && evt != "ERROR" {
                        eprintln!("[overlay] Autenticado correctamente con Discord/Vesktop.");
                        let _ = subscribe_event(&mut stream, "VOICE_CHANNEL_SELECT", json!({}));
                        let _ = request_selected_channel(&mut stream);
                    } else if cmd == "GET_SELECTED_VOICE_CHANNEL" && evt != "ERROR" {
                        participants.clear();
                        if !data.is_null() {
                            if let Some(ch_id) = data.get("id").and_then(|v| v.as_str()) {
                                let changed = current_channel_id.as_deref() != Some(ch_id);
                                current_channel_id = Some(ch_id.to_string());
                                current_channel_name = data
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string());
                                if changed {
                                    let _ = subscribe_channel_events(&mut stream, ch_id);
                                }
                            }
                            if let Some(states) =
                                data.get("voice_states").and_then(|v| v.as_array())
                            {
                                for entry in states {
                                    if let Some(p) = parse_participant(entry) {
                                        participants.insert(p.id.clone(), p);
                                    }
                                }
                            }
                        } else {
                            current_channel_id = None;
                            current_channel_name = None;
                        }
                        emit(&tx, &socket_label, &current_channel_name, &participants);
                    }
                }
            }
        }

        thread::sleep(Duration::from_secs(2));
        }
    });
}
