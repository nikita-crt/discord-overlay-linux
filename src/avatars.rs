use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

fn cache_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("discord-overlay-linux")
        .join("avatars")
}

pub fn cached_avatar_path(user_id: &str, hash: &str) -> PathBuf {
    cache_dir().join(format!("{user_id}_{hash}.png"))
}

pub fn fetch_avatar_if_needed(user_id: &str, hash: &str) -> Option<PathBuf> {
    let path = cached_avatar_path(user_id, hash);
    if path.exists() {
        return Some(path);
    }

    let dir = cache_dir();
    fs::create_dir_all(&dir).ok()?;

    let url = format!("https://cdn.discordapp.com/avatars/{user_id}/{hash}.png?size=128");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(5))
        .build();

    let resp = agent.get(&url).call().ok()?;
    let mut bytes = Vec::new();
    resp.into_reader().read_to_end(&mut bytes).ok()?;
    if bytes.is_empty() {
        return None;
    }

    fs::write(&path, bytes).ok()?;
    Some(path)
}
