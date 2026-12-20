//! Global Shiori preferences kept between launches in
//! `$XDG_CONFIG_HOME/aizome/shiori.json`.
//!
//! Missing or unreadable files fall back to defaults (`Original` page
//! appearance, protan assistance `Off`). Individual documents may carry future
//! per-document overrides without changing this schema.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::appearance::{PageAppearance, ProtanAssist};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    #[serde(skip)]
    file: Option<PathBuf>,
    pub appearance: PageAppearance,
    /// Last non-off protan intensity, remembered so toggling protan assist on
    /// and off restores the user's chosen strength.
    pub last_protan: ProtanAssist,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs { file: None, appearance: PageAppearance::default(), last_protan: ProtanAssist::Moderate }
    }
}

impl Prefs {
    /// Load preferences from `file`, falling back to defaults if absent or
    /// unreadable.
    pub fn load(file: PathBuf) -> Prefs {
        let mut prefs: Prefs =
            std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if !prefs.last_protan.is_active() {
            prefs.last_protan = ProtanAssist::Moderate;
        }
        prefs.file = Some(file);
        prefs
    }

    /// Default path: `$XDG_CONFIG_HOME/aizome/shiori.json`.
    pub fn default_file() -> PathBuf {
        aizome_config::config_dir().join("aizome/shiori.json")
    }

    /// Preferences kept in memory only (for tests).
    pub fn in_memory() -> Prefs {
        Prefs::default()
    }

    /// Atomically write preferences to disk beside, then over, the target file.
    pub fn save(&self) {
        let Some(file) = &self.file else { return };
        let Ok(json) = serde_json::to_vec(self) else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = file.with_extension("json.tmp");
        if std::fs::write(&tmp, json).and_then(|()| std::fs::rename(&tmp, file)).is_err() {
            log::warn!("couldn't keep preferences in {}", file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::PageMode;

    #[test]
    fn preferences_round_trip_and_handle_corrupt_files() {
        let dir = std::env::temp_dir().join(format!("shiori-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("shiori.json");

        // Missing file -> defaults.
        let mut p = Prefs::load(file.clone());
        assert_eq!(p.appearance, PageAppearance::ORIGINAL);

        // Save dark + strong protan and reload.
        p.appearance = PageAppearance { mode: PageMode::Dark, protan: ProtanAssist::Strong };
        p.last_protan = ProtanAssist::Strong;
        p.save();
        let reloaded = Prefs::load(file.clone());
        assert_eq!(reloaded.appearance, p.appearance);
        assert_eq!(reloaded.last_protan, ProtanAssist::Strong);

        // Corrupt file falls back cleanly to defaults.
        std::fs::write(&file, b"{not valid json").unwrap();
        let recovered = Prefs::load(file);
        assert_eq!(recovered.appearance, PageAppearance::ORIGINAL);
        assert_eq!(recovered.last_protan, ProtanAssist::Moderate);

        let _ = std::fs::remove_dir_all(dir);
    }
}
