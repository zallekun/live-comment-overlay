//! Persisted settings (`settings.json`), compatible with the original Electron app's file format and directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rand::Rng;
use serde_json::Value;

use crate::model::{Settings, is_mobile_token, is_overlay_token};

/// Data directory: `%APPDATA%\live-comment-overlay` on Windows, `~/.config/live-comment-overlay` on Linux.
/// Matches Electron's `app.getPath('userData')` so an existing `settings.json` (tokens, sources) is picked up.
pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("LCO_DATA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata).join("live-comment-overlay");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join("Library/Application Support/live-comment-overlay");
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("live-comment-overlay");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/live-comment-overlay");
    }
    PathBuf::from(".live-comment-overlay")
}

pub fn new_token() -> String {
    let mut rng = rand::rng();
    (0..16).map(|_| format!("{:02x}", rng.random::<u8>())).collect()
}

/// Short token without look-alike characters (0/o, 1/l/i) so it is easy to type on a phone.
pub fn new_short_token() -> String {
    const ABC: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut rng = rand::rng();
    (0..10).map(|_| ABC[rng.random_range(0..ABC.len())] as char).collect()
}

pub struct SettingsStore {
    dir: PathBuf,
    inner: Mutex<Settings>,
}

impl SettingsStore {
    pub fn open() -> Self {
        let dir = data_dir();
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("settings.json");
        let loaded = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|v| Settings::from_json(&v))
            .unwrap_or_default();
        let store = Self {
            dir,
            inner: Mutex::new(loaded),
        };
        store.ensure_tokens();
        store
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn get(&self) -> Settings {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Mutate a copy of the settings, sanitise, persist, and return the new value.
    pub fn update(&self, f: impl FnOnce(&mut Settings)) -> Settings {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let prev = guard.clone();
        let mut next = prev.clone();
        f(&mut next);
        let next = next.sanitized(&prev);
        if let Err(e) = self.write(&next) {
            eprintln!("[settings] gagal menyimpan: {e}");
        }
        *guard = next.clone();
        next
    }

    fn write(&self, s: &Settings) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let path = self.dir.join("settings.json");
        let tmp = self.dir.join("settings.json.tmp");
        let text = serde_json::to_string_pretty(s).unwrap_or_else(|_| "{}".into());
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &path).or_else(|_| fs::write(&path, serde_json::to_string_pretty(s).unwrap_or_default()))
    }

    fn ensure_tokens(&self) {
        let s = self.get();
        let need_overlay = !s.overlay_token.as_deref().map(is_overlay_token).unwrap_or(false);
        let need_mobile = !s.mobile_token.as_deref().map(is_mobile_token).unwrap_or(false);
        if need_overlay || need_mobile {
            self.update(|s| {
                if need_overlay {
                    s.overlay_token = Some(new_token());
                }
                if need_mobile {
                    s.mobile_token = Some(new_short_token());
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_have_expected_shape() {
        let t = new_token();
        assert!(is_overlay_token(&t), "{t}");
        let m = new_short_token();
        assert!(is_mobile_token(&m), "{m}");
    }
}
