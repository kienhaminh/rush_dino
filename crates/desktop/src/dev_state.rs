use std::fs;
use std::path::{Path, PathBuf};

use gpui::{Bounds, Pixels, point, px, size};
use serde::{Deserialize, Serialize};

use crate::state::{NavSection, SettingsSectionKind};
use crate::theme::AppearancePreference;

/// Set by `scripts/dev-server-desktop.sh` so the desktop app restores active navigation,
/// bot selection, theme, and window geometry across `cargo-watch` restarts.
pub const DEV_STATE_ENV: &str = "RUSHDINO_DESKTOP_DEV_STATE";

const MIN_WINDOW_WIDTH: f32 = 640.0;
const MIN_WINDOW_HEIGHT: f32 = 480.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedWindowBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DevSessionState {
    #[serde(default)]
    pub active_section: NavSection,
    #[serde(default)]
    pub active_settings_section: SettingsSectionKind,
    #[serde(default)]
    pub appearance: AppearancePreference,
    #[serde(default)]
    pub developer_mode: bool,
    #[serde(default)]
    pub active_bot_id: Option<String>,
    #[serde(default)]
    pub active_conversation_id: Option<String>,
    #[serde(default)]
    pub window_bounds: Option<SavedWindowBounds>,
}

pub fn dev_state_path() -> Option<PathBuf> {
    std::env::var_os(DEV_STATE_ENV)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

pub fn load_from(path: &Path) -> Option<DevSessionState> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<DevSessionState>(&raw).ok()
}

pub fn load() -> Option<DevSessionState> {
    let path = dev_state_path()?;
    load_from(&path)
}

pub fn save_to(path: &Path, state: &DevSessionState) {
    let Some(parent) = path.parent() else {
        return;
    };
    if !parent.as_os_str().is_empty() && fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(json) = serde_json::to_string_pretty(state) else {
        return;
    };
    let tmp = path.with_extension("tmp");
    if fs::write(&tmp, json).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

pub fn update(f: impl FnOnce(&mut DevSessionState)) {
    let Some(path) = dev_state_path() else {
        return;
    };
    let mut current = load_from(&path).unwrap_or_default();
    f(&mut current);
    save_to(&path, &current);
}

pub fn to_gpui_bounds(saved: SavedWindowBounds) -> Option<Bounds<Pixels>> {
    if ![saved.x, saved.y, saved.width, saved.height]
        .into_iter()
        .all(f32::is_finite)
    {
        return None;
    }
    let w = saved.width.max(MIN_WINDOW_WIDTH);
    let h = saved.height.max(MIN_WINDOW_HEIGHT);
    Some(Bounds {
        origin: point(px(saved.x), px(saved.y)),
        size: size(px(w), px(h)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_preserves_fields_and_window_bounds() {
        let dir = std::env::temp_dir().join(format!(
            "rushdino-desktop-dev-state-test-{}",
            std::process::id()
        ));
        let path = dir.join("dev-state.json");

        let mut initial = DevSessionState {
            active_section: NavSection::Settings,
            active_settings_section: SettingsSectionKind::Providers,
            appearance: AppearancePreference::Dark,
            developer_mode: true,
            active_bot_id: Some("builder".to_owned()),
            active_conversation_id: Some("conv-42".to_owned()),
            window_bounds: Some(SavedWindowBounds {
                x: 120.0,
                y: 80.0,
                width: 1280.0,
                height: 860.0,
            }),
        };
        save_to(&path, &initial);

        let mut loaded = load_from(&path).expect("loaded");
        assert_eq!(loaded, initial);

        loaded.active_section = NavSection::Spaces;
        save_to(&path, &loaded);
        initial.active_section = NavSection::Spaces;

        let reloaded = load_from(&path).expect("reloaded");
        assert_eq!(reloaded, initial);
        assert!(reloaded.window_bounds.is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn developer_mode_is_off_in_a_state_file_that_predates_it() {
        let saved: DevSessionState =
            serde_json::from_str(r#"{"appearance":"dark"}"#).expect("old state parses");
        assert!(!saved.developer_mode);
    }

    #[test]
    fn to_gpui_bounds_rejects_non_finite_and_clamps_minimum_size() {
        assert!(
            to_gpui_bounds(SavedWindowBounds {
                x: f32::NAN,
                y: 10.0,
                width: 1000.0,
                height: 800.0,
            })
            .is_none()
        );

        let clamped = to_gpui_bounds(SavedWindowBounds {
            x: 40.0,
            y: 50.0,
            width: 120.0,
            height: 200.0,
        })
        .expect("clamped");
        assert_eq!(f32::from(clamped.size.width), MIN_WINDOW_WIDTH);
        assert_eq!(f32::from(clamped.size.height), MIN_WINDOW_HEIGHT);
    }
}
