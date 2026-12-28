use serde_json::Value;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

const RELEASES_API: &str =
    "https://api.github.com/repos/nikita-crt/discord-overlay-linux/releases/latest";

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub tag: String,
    pub appimage_url: Option<String>,
    pub html_url: String,
}

fn parse_semver(v: &str) -> Option<(u32, u32, u32)> {
    let cleaned = v.trim().trim_start_matches('v');
    let mut parts = cleaned.split('.').map(|s| s.parse::<u32>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn current_appimage_path() -> Option<PathBuf> {
    let raw = std::env::var("APPIMAGE").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

pub fn check_latest_update() -> Result<Option<UpdateInfo>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(6))
        .build();
    let resp = agent
        .get(RELEASES_API)
        .set("User-Agent", &format!("BunnyOverlay/{}", current_version()))
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("No se pudo consultar GitHub: {e}"))?;

    let json: Value = serde_json::from_reader(resp.into_reader())
        .map_err(|e| format!("Respuesta inválida de GitHub: {e}"))?;

    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let html_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("https://github.com/nikita-crt/discord-overlay-linux/releases/latest")
        .to_string();

    let cur = parse_semver(current_version()).unwrap_or((0, 0, 0));
    let latest = parse_semver(&tag).unwrap_or((0, 0, 0));
    if latest <= cur {
        return Ok(None);
    }

    let appimage_url = json
        .get("assets")
        .and_then(|v| v.as_array())
        .and_then(|assets| {
            assets.iter().find_map(|a| {
                let name = a.get("name").and_then(|v| v.as_str())?;
                if name.ends_with(".AppImage") {
                    a.get("browser_download_url")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                } else {
                    None
                }
            })
        });

    Ok(Some(UpdateInfo {
        tag,
        appimage_url,
        html_url,
    }))
}

pub fn download_and_replace_appimage(url: &str) -> Result<PathBuf, String> {
    let target = current_appimage_path()
        .ok_or_else(|| "Esta función solo aplica al ejecutar desde el AppImage.".to_string())?;
    let tmp_path = target.with_extension("AppImage.new");

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(60))
        .build();
    let resp = agent
        .get(url)
        .set("User-Agent", &format!("BunnyOverlay/{}", current_version()))
        .call()
        .map_err(|e| format!("Error al descargar actualización: {e}"))?;

    let mut reader = resp.into_reader();
    let mut file =
        File::create(&tmp_path).map_err(|e| format!("No se pudo escribir archivo temporal: {e}"))?;
    std::io::copy(&mut reader, &mut file)
        .map_err(|e| format!("Error al guardar descarga: {e}"))?;
    file.flush()
        .map_err(|e| format!("Error al vaciar archivo temporal: {e}"))?;
    drop(file);

    let mut perms = fs::metadata(&tmp_path)
        .map_err(|e| format!("No se pudieron leer permisos: {e}"))?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&tmp_path, perms)
        .map_err(|e| format!("No se pudo marcar ejecutable: {e}"))?;

    fs::rename(&tmp_path, &target)
        .map_err(|e| format!("No se pudo reemplazar AppImage: {e}"))?;

    Ok(target)
}
