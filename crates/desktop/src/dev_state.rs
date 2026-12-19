use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui::{Bounds, Pixels, point, px, size};
use serde::{Deserialize, Serialize};

use crate::state::{NavSection, SettingsSectionKind};
use crate::theme::AppearancePreference;

/// Set by `scripts/run.sh` so the desktop app restores active navigation,
/// bot selection, theme, and window geometry across `cargo-watch` restarts.
pub const DEV_STATE_ENV: &str = "RUSHDINO_DESKTOP_DEV_STATE";

const MIN_WINDOW_WIDTH: f32 = 640.0;
const MIN_WINDOW_HEIGHT: f32 = 480.0;
const SAVE_DEBOUNCE: Duration = Duration::from_millis(300);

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

struct Buffer {
    path: Option<PathBuf>,
    loaded: bool,
    cached: Option<DevSessionState>,
    dirty: bool,
    last_edit: Instant,
    worker_started: bool,
}

pub(crate) struct DebouncedDevState {
    inner: Arc<DebouncedInner>,
}

struct DebouncedInner {
    state: Mutex<Buffer>,
    cvar: Condvar,
    debounce: Duration,
}

impl DebouncedDevState {
    pub(crate) fn new(path: Option<PathBuf>, debounce: Duration) -> Self {
        Self {
            inner: Arc::new(DebouncedInner {
                state: Mutex::new(Buffer {
                    path,
                    loaded: false,
                    cached: None,
                    dirty: false,
                    last_edit: Instant::now(),
                    worker_started: false,
                }),
                cvar: Condvar::new(),
                debounce,
            }),
        }
    }

    pub(crate) fn load(&self) -> Option<DevSessionState> {
        let mut buf = self.inner.state.lock().ok()?;
        let path = buf.path.as_ref()?;
        if !buf.loaded {
            buf.cached = load_from(path);
            buf.loaded = true;
        }
        buf.cached.clone()
    }

    pub(crate) fn update(&self, f: impl FnOnce(&mut DevSessionState)) {
        let Ok(mut buf) = self.inner.state.lock() else {
            return;
        };
        let Some(path) = buf.path.clone() else {
            return;
        };
        if !buf.loaded {
            buf.cached = load_from(&path);
            buf.loaded = true;
        }
        let current = buf.cached.get_or_insert_with(DevSessionState::default);
        let before = current.clone();
        f(current);
        if *current == before {
            return;
        }
        buf.dirty = true;
        buf.last_edit = Instant::now();
        if !buf.worker_started {
            buf.worker_started = true;
            let inner = Arc::clone(&self.inner);
            let _ = std::thread::Builder::new()
                .name("rushdino-dev-state".to_owned())
                .spawn(move || Self::worker_loop(inner));
        }
        self.inner.cvar.notify_one();
    }

    pub(crate) fn flush(&self) {
        let pending = {
            let Ok(mut buf) = self.inner.state.lock() else {
                return;
            };
            if !buf.dirty {
                return;
            }
            buf.dirty = false;
            match (buf.path.clone(), buf.cached.clone()) {
                (Some(path), Some(state)) => Some((path, state)),
                _ => None,
            }
        };
        if let Some((path, state)) = pending {
            save_to(&path, &state);
        }
    }

    fn worker_loop(inner: Arc<DebouncedInner>) {
        let Ok(mut buf) = inner.state.lock() else {
            return;
        };
        loop {
            while !buf.dirty {
                let Ok(next) = inner.cvar.wait(buf) else {
                    return;
                };
                buf = next;
            }
            let elapsed = buf.last_edit.elapsed();
            if elapsed < inner.debounce {
                let wait_for = inner.debounce - elapsed;
                let Ok((next, _)) = inner.cvar.wait_timeout(buf, wait_for) else {
                    return;
                };
                buf = next;
                continue;
            }
            buf.dirty = false;
            let snapshot = match (buf.path.clone(), buf.cached.clone()) {
                (Some(path), Some(state)) => Some((path, state)),
                _ => None,
            };
            drop(buf);
            if let Some((path, state)) = snapshot {
                save_to(&path, &state);
            }
            let Ok(next) = inner.state.lock() else {
                return;
            };
            buf = next;
        }
    }
}

fn global_store() -> &'static DebouncedDevState {
    static STORE: OnceLock<DebouncedDevState> = OnceLock::new();
    STORE.get_or_init(|| DebouncedDevState::new(dev_state_path(), SAVE_DEBOUNCE))
}

pub fn load() -> Option<DevSessionState> {
    global_store().load()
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
    global_store().update(f);
}

pub fn flush() {
    global_store().flush();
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
    fn settings_pages_saved_under_old_names_open_where_they_moved() {
        for (saved, page) in [
            ("providers", SettingsSectionKind::Providers),
            ("models", SettingsSectionKind::Providers),
            ("metrics", SettingsSectionKind::Usage),
            ("general", SettingsSectionKind::Server),
            ("security", SettingsSectionKind::Server),
            ("devices", SettingsSectionKind::Server),
            ("connectors", SettingsSectionKind::Connectors),
            ("mcp_servers", SettingsSectionKind::McpServers),
            ("sandbox", SettingsSectionKind::Sandbox),
            ("evals", SettingsSectionKind::Evals),
            ("app", SettingsSectionKind::App),
        ] {
            let parsed: SettingsSectionKind =
                serde_json::from_str(&format!("\"{saved}\"")).expect(saved);
            assert_eq!(parsed, page, "{saved}");
        }
    }

    #[test]
    fn round_trip_preserves_fields_and_window_bounds() {
        let dir = std::env::temp_dir().join(format!(
            "rushdino-desktop-dev-state-test-{}",
            std::process::id()
        ));
        let path = dir.join("dev-state.json");

        let mut initial = DevSessionState {
            active_section: NavSection::Settings,
            active_settings_section: SettingsSectionKind::Server,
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

    #[test]
    fn debounced_store_caches_reads_and_coalesces_writes_on_flush() {
        let dir = std::env::temp_dir().join(format!(
            "rushdino-desktop-debounced-test-{}",
            std::process::id()
        ));
        let path = dir.join("dev-state.json");
        let _ = fs::remove_dir_all(&dir);

        let initial = DevSessionState {
            active_section: NavSection::Chat,
            appearance: AppearancePreference::Dark,
            ..Default::default()
        };
        save_to(&path, &initial);

        let store = DebouncedDevState::new(Some(path.clone()), Duration::from_secs(60));
        assert_eq!(store.load(), Some(initial));

        // Second load hits in-memory cache even if disk file is deleted.
        let _ = fs::remove_file(&path);
        assert!(store.load().is_some());

        // Rapid updates coalesce in memory and flush writes the latest state cleanly.
        store.update(|s| s.active_section = NavSection::Brain);
        store.update(|s| s.active_section = NavSection::Settings);
        assert_eq!(
            store.load().map(|s| s.active_section),
            Some(NavSection::Settings)
        );
        assert!(!path.exists(), "write should remain debounced before flush");

        store.flush();
        assert_eq!(
            load_from(&path).map(|s| s.active_section),
            Some(NavSection::Settings)
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
