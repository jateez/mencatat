//! Persistent settings in `%APPDATA%\mencatat\config.json`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The terminal font (Windows Terminal `profiles.defaults.font.face`),
/// then sensible Windows monospace fallbacks.
pub const PREFERRED_FONTS: &[&str] = &[
    "Lilex Nerd Font Mono",
    "Lilex Nerd Font",
    "Lilex",
    "Cascadia Mono",
    "Consolas",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub theme: String,
    pub font_family: String,
    /// Zed `buffer_font_size`
    pub font_size: f32,
    pub zoom: u32,
    pub wrap: bool,
    pub number: bool,
    pub relative_number: bool,
    /// Underline misspelled words (Windows spell checker), like `:set spell`.
    pub spell: bool,
    /// "lf" (Zed `line_ending: enforce_lf`) or "crlf"
    pub default_line_ending: String,
    pub recent_files: Vec<String>,
    pub window_width: f32,
    pub window_height: f32,
    /// Tabs open when Mencatat last closed, reopened on the next launch.
    pub session: Vec<SessionTab>,
    /// Index into `session` of the tab that was active.
    pub session_active: usize,
}

/// One remembered tab: a saved file and where the cursor was.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionTab {
    pub path: String,
    pub row: usize,
    pub col: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: "Geist Dark".into(),
            font_family: PREFERRED_FONTS[0].into(),
            font_size: 15.0,
            zoom: 100,
            wrap: false,
            number: true,
            relative_number: true,
            spell: false,
            default_line_ending: "lf".into(),
            recent_files: Vec::new(),
            window_width: 900.0,
            window_height: 600.0,
            session: Vec::new(),
            session_active: 0,
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("mencatat").join("config.json"))
}

impl Config {
    pub fn path() -> Option<PathBuf> {
        config_path()
    }

    pub fn load() -> Self {
        config_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = config_path() else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() && std::fs::rename(&tmp, &path).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }

    pub fn push_recent(&mut self, path: &str) {
        self.recent_files.retain(|p| !p.eq_ignore_ascii_case(path));
        self.recent_files.insert(0, path.to_string());
        self.recent_files.truncate(25);
    }
}
