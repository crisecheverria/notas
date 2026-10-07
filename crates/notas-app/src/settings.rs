//! User preferences, stored outside the vault so they are per machine.
//! `~/Library/Application Support/Notas/settings.json` on macOS.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    /// Vim keybindings in the note editor.
    #[serde(default)]
    pub vim: bool,
    /// Look for a newer release at launch (at most once a day). Set to false
    /// in settings.json to turn the automatic check off.
    #[serde(default = "default_true")]
    pub check_updates: bool,
    /// Unix time of the last automatic check.
    #[serde(default)]
    pub last_update_check: u64,
    /// Newer version found by the last check, shown as a hint until installed.
    #[serde(default)]
    pub available_version: Option<String>,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            vim: false,
            check_updates: true,
            last_update_check: 0,
            available_version: None,
        }
    }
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
    fn missing_fields_use_defaults() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, Settings::default());
        assert!(!settings.vim);
        assert!(settings.check_updates);
        let settings: Settings = serde_json::from_str(r#"{"vim": true, "other": 1}"#).unwrap();
        assert!(settings.vim);
    }
}
