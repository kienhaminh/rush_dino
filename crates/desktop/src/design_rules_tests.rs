//! Native Rust tests for desktop UI rules that Clippy cannot express directly
//! (`FontWeight::BOLD+` prohibition, no generic `OK`/`Submit` labels, at most one
//! `primary_button()` per view file, and the shared error, retry, dialog and confirm patterns).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const PRIMARY_BUTTON_MULTI_ALLOWLIST: &[&str] = &[
    "crates/desktop/src/views/settings/components.rs",
    "crates/desktop/src/views/spaces/mod.rs",
];

/// Files that may still ask through a native alert (`window.prompt`): save/discard prompts of
/// file windows, the desktop update restart and the copy/upload choices in Spaces follow the
/// macOS alert convention. Every other confirmation is `theme::confirm_dialog`.
const NATIVE_PROMPT_ALLOWLIST: &[&str] = &[
    "crates/desktop/src/state_updates.rs",
    "crates/desktop/src/views/file_window/mod.rs",
    "crates/desktop/src/views/file_window/video/ui.rs",
    "crates/desktop/src/views/spaces/mod.rs",
    "crates/desktop/src/views/spaces/folder_browser.rs",
];

/// Helpers only the theme defines; a copy elsewhere drifts (GĐ2 removed 11 such copies).
const THEME_ONLY_FNS: &[&str] = &["fn error_line(", "fn status_dot(", "fn loading_line("];

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new() -> Self {
        let id = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("rushdino-design-rules-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn count_calls(text: &str, ident: &str) -> usize {
    let mut count = 0;
    let mut rest = text;
    while let Some(idx) = rest.find(ident) {
        let before_ok = idx == 0
            || !rest.as_bytes()[idx - 1].is_ascii_alphanumeric()
                && rest.as_bytes()[idx - 1] != b'_';
        let after = &rest[idx + ident.len()..];
        let trimmed = after.trim_start();
        if before_ok && trimmed.starts_with('(') {
            count += 1;
        }
        rest = &rest[idx + ident.len()..];
    }
    count
}

fn has_generic_button_label(text: &str) -> bool {
    let needle = ".label(";
    let mut rest = text;
    while let Some(idx) = rest.find(needle) {
        let after = rest[idx + needle.len()..].trim_start();
        if after.starts_with("\"OK\"")
            || after.starts_with("\"Ok\"")
            || after.starts_with("\"Submit\"")
        {
            let inner = after
                .split_once('\"')
                .and_then(|(_, r)| r.split_once('\"'))
                .map(|(s, _)| s)
                .unwrap_or("");
            let tail = after
                .strip_prefix(&format!("\"{inner}\""))
                .map(str::trim_start)
                .unwrap_or("");
            if tail.starts_with(')') {
                return true;
            }
        }
        rest = &rest[idx + needle.len()..];
    }
    false
}

/// A `.label("Cancel")` whose nearest button constructor before it is not `ghost_button`: Cancel
/// is always the ghost button (DESIGN_RULES).
fn has_non_ghost_cancel(text: &str) -> bool {
    const KINDS: [&str; 5] = [
        "ghost_button(",
        "secondary_button(",
        "primary_button(",
        "destructive_button(",
        "Button::new(",
    ];
    let needle = ".label(\"Cancel\")";
    let mut from = 0;
    while let Some(idx) = text[from..].find(needle) {
        let at = from + idx;
        let before = &text[..at];
        let nearest = KINDS
            .iter()
            .filter_map(|kind| before.rfind(kind).map(|pos| (pos, *kind)))
            .max_by_key(|(pos, _)| *pos);
        if nearest.is_some_and(|(_, kind)| kind != "ghost_button(") {
            return true;
        }
        from = at + needle.len();
    }
    false
}

fn check_desktop_design_rules(desktop_root: &Path) -> Vec<String> {
    let mut errors = Vec::new();
    let mut files = Vec::new();
    collect_rs_files(&desktop_root.join("src"), &mut files);

    for path in files {
        let rel = format!(
            "crates/desktop/{}",
            path.strip_prefix(desktop_root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/")
        );
        if rel == "crates/desktop/src/design_rules_tests.rs" {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap_or_default();

        if [
            "FontWeight::BOLD",
            "FontWeight::EXTRA_BOLD",
            "FontWeight::BLACK",
        ]
        .iter()
        .any(|tok| text.contains(tok))
        {
            errors.push(format!(
                "{rel}: FontWeight::BOLD/EXTRA_BOLD/BLACK are disallowed"
            ));
        }

        if !rel.ends_with("_tests.rs") && has_generic_button_label(&text) {
            errors.push(format!(
                "{rel}: generic button labels ('OK'/'Submit') are disallowed; use verb-first labels"
            ));
        }

        if !rel.ends_with("_tests.rs") && has_non_ghost_cancel(&text) {
            errors.push(format!(
                "{rel}: Cancel must be a ghost_button(); secondary is for actions that do something"
            ));
        }

        let theme_file = rel.starts_with("crates/desktop/src/theme");
        let test_file = rel.ends_with("_tests.rs");

        if !theme_file {
            for helper in THEME_ONLY_FNS {
                if text.contains(helper) {
                    errors.push(format!(
                        "{rel}: `{helper}..)` is defined once in the theme; use crate::theme's"
                    ));
                }
            }
        }

        if !test_file
            && ["\"Retry\"", "\"Refresh\"", "\"Reload\""]
                .iter()
                .any(|label| text.contains(label))
        {
            errors.push(format!(
                "{rel}: a failed load offers \"Try again\" (theme::retry_button / TRY_AGAIN)"
            ));
        }

        if !theme_file
            && !test_file
            && text.contains(".open_dialog(")
            && !text.contains("dialog_frame(")
        {
            errors.push(format!(
                "{rel}: build dialogs with theme::dialog_frame (centred, one of three widths)"
            ));
        }

        if !test_file
            && text.contains(".prompt(")
            && !NATIVE_PROMPT_ALLOWLIST.contains(&rel.as_str())
        {
            errors.push(format!(
                "{rel}: confirm with theme::confirm_dialog, not a native prompt"
            ));
        }

        if rel.starts_with("crates/desktop/src/views/")
            && !rel.ends_with("_tests.rs")
            && !PRIMARY_BUTTON_MULTI_ALLOWLIST.contains(&rel.as_str())
            && count_calls(&text, "primary_button") > 1
        {
            errors.push(format!(
                "{rel}: at most one primary_button() call per view file"
            ));
        }
    }

    errors
}

#[test]
fn desktop_crate_satisfies_non_clippy_design_rules() {
    let desktop_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let errors = check_desktop_design_rules(desktop_root);
    assert!(
        errors.is_empty(),
        "desktop design rule violations:\n{}",
        errors.join("\n")
    );
}

#[test]
fn rejects_bold_generic_labels_and_multiple_primary_buttons() {
    let tmp = TempDirGuard::new();
    let view = tmp.0.join("src/views/sample.rs");
    fs::create_dir_all(view.parent().unwrap()).unwrap();
    fs::write(
        &view,
        "fn ui() {\n  div().font_weight(FontWeight::BOLD);\n  primary_button(\"a\").label(\"OK\");\n  primary_button(\"b\").label(\"Save\");\n  secondary_button(\"c\").label(\"Cancel\");\n}\n",
    )
    .unwrap();

    let errors = check_desktop_design_rules(&tmp.0);
    assert!(
        errors.iter().any(|e| e.contains("FontWeight::BOLD")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("generic button labels")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("primary_button()")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.contains("Cancel must be a ghost_button()")),
        "{errors:?}"
    );
}

#[test]
fn ghost_cancel_passes() {
    assert!(!has_non_ghost_cancel(
        "ghost_button(\"x\").label(\"Cancel\"); primary_button(\"y\").label(\"Save\");"
    ));
    assert!(has_non_ghost_cancel(
        "secondary_button(\"x\").label(\"Cancel\");"
    ));
}

#[test]
fn rejects_copied_helpers_retry_labels_bare_dialogs_and_prompts() {
    let tmp = TempDirGuard::new();
    let view = tmp.0.join("src/views/sample.rs");
    fs::create_dir_all(view.parent().unwrap()).unwrap();
    fs::write(
        &view,
        "fn error_line(m: &str) {}\nfn ui() {\n  secondary_button(\"r\").label(\"Retry\");\n  window.open_dialog(cx, |d, _, _| d);\n  window.prompt(PromptLevel::Warning, \"Remove?\", None, &[\"Remove\"], cx);\n}\n",
    )
    .unwrap();

    let errors = check_desktop_design_rules(&tmp.0);
    for expected in [
        "defined once in the theme",
        "Try again",
        "dialog_frame",
        "confirm_dialog",
    ] {
        assert!(
            errors.iter().any(|e| e.contains(expected)),
            "{expected}: {errors:?}"
        );
    }
}
