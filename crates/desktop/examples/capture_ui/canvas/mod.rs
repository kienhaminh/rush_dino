//! Visual checks for the workspace and collaboration in the same Canvas editor.
mod cursors;
mod workspace;

use gpui::{Entity, VisualTestAppContext};
use rushdino_desktop::{state::AppState, theme::AppearancePreference};
use std::path::Path;

pub(super) fn capture(
    cx: &mut VisualTestAppContext,
    app_state: &Entity<AppState>,
    pref: AppearancePreference,
    mode: &str,
    out_dir: &Path,
    only: Option<&str>,
) -> Vec<String> {
    let mut files = Vec::new();
    let prefix = only.unwrap_or_default();
    // Keep the old capture command working while emitting Canvas filenames only.
    let workspace_prefix = prefix.replacen("file_design", "file_canvas", 1);
    if cfg!(target_os = "macos") && workspace::SCENE.starts_with(&workspace_prefix) {
        files.extend(workspace::capture(cx, app_state, pref, mode, out_dir));
    }
    if cursors::SCENE.starts_with(prefix) {
        let file = format!("{}_{mode}.png", cursors::SCENE);
        cursors::capture(cx, app_state, pref, &out_dir.join(&file));
        files.push(file);
    }
    files
}
