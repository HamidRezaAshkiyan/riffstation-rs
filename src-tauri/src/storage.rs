use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::Utc;

use crate::models::{RecentSessionEntry, RiffSessionFile};

pub fn load_session_file(path: &Path) -> Result<RiffSessionFile> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read session file {}", path.display()))?;
    let session: RiffSessionFile = serde_json::from_str(&raw)
        .with_context(|| format!("Invalid Riffstation-rs session JSON in {}", path.display()))?;
    Ok(session)
}

pub fn save_session_file(path: &Path, session: &RiffSessionFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let pretty = serde_json::to_string_pretty(session)?;
    fs::write(path, pretty)
        .with_context(|| format!("Failed to write session file {}", path.display()))?;
    Ok(())
}

pub fn recent_sessions_path(data_dir: &Path) -> PathBuf {
    data_dir.join("recent_sessions.json")
}

pub fn load_recent_sessions(data_dir: &Path) -> Vec<RecentSessionEntry> {
    let p = recent_sessions_path(data_dir);
    let Ok(raw) = fs::read_to_string(p) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn record_recent_session(data_dir: &Path, mut entry: RecentSessionEntry) {
    let _ = fs::create_dir_all(data_dir);
    entry.updated_at = Utc::now().to_rfc3339();
    let mut list = load_recent_sessions(data_dir);
    list.retain(|existing| {
        !(existing.session_path.is_some() && existing.session_path == entry.session_path
            || existing.audio_path.is_some()
                && existing.audio_path == entry.audio_path
                && entry.session_path.is_none())
    });
    list.insert(0, entry);
    list.truncate(15);
    if let Ok(json) = serde_json::to_string_pretty(&list) {
        let _ = fs::write(recent_sessions_path(data_dir), json);
    }
}
