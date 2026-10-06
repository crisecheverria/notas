//! User preferences, stored outside the vault so they are per machine.
//! `~/Library/Application Support/Notas/settings.json` on macOS.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    /// Vim keybindings in the note editor.
    #[serde(default)]
    pub vim: bool,
}

impl Settings {
    fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("Notas").join("settings.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        if let Ok(raw) = serde_json::to_string_pretty(self) {
            std::fs::write(path, raw).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_default_to_off() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, Settings { vim: false });
        let settings: Settings = serde_json::from_str(r#"{"vim": true, "other": 1}"#).unwrap();
        assert!(settings.vim);
    }
}
