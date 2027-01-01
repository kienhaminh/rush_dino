//! What the operator chose for the menu bar on this computer, kept beside the saved servers.

use std::path::{Path, PathBuf};

use gpui::Global;
use serde::{Deserialize, Serialize};

const FILE: &str = "menu-bar.json";

/// Both are on until switched off in Settings › App. As a global it is set only where the app
/// has a menu bar icon (macOS), so Settings shows the switches only there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MenuBarPrefs {
    /// RushDino's icon in the menu bar. With it, closing the window keeps the app running.
    pub icon: bool,
    /// The keys that open the icon's panel from any app.
    pub shortcut: bool,
}

impl Global for MenuBarPrefs {}

impl Default for MenuBarPrefs {
    fn default() -> Self {
        Self {
            icon: true,
            shortcut: true,
        }
    }
}

pub(super) fn path() -> PathBuf {
    crate::theme::avatar::operator_avatar_dir().join(FILE)
}

/// A missing or damaged file is both on.
pub(super) fn load(path: &Path) -> MenuBarPrefs {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub(super) fn save(path: &Path, prefs: MenuBarPrefs) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let part = path.with_extension("json.part");
    std::fs::write(&part, serde_json::to_vec_pretty(&prefs)?)?;
    std::fs::rename(part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: a first start or a damaged file leaves the icon off, or a choice is lost.
    #[test]
    fn menu_bar_prefs_round_trips_and_recovers_from_missing_or_corrupt_json() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("folder").join(FILE);
        let both = MenuBarPrefs::default();
        assert!(both.icon && both.shortcut);
        assert_eq!(load(&file), both);
        let off = MenuBarPrefs {
            icon: false,
            shortcut: true,
        };
        save(&file, off).unwrap();
        assert_eq!(load(&file), off);
        std::fs::write(&file, "{\"icon\": false").unwrap();
        assert_eq!(load(&file), both);
        std::fs::write(&file, "{\"icon\": false}").unwrap();
        assert_eq!(load(&file), off);
    }
}
