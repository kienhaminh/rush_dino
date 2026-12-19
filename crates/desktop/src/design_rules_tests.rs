//! Native Rust tests for desktop UI rules that Clippy cannot express directly
//! (`FontWeight::BOLD+` prohibition, no generic `OK`/`Submit` labels, at most one
//! `primary_button()` per view file, the shared error, retry, dialog and confirm patterns, and
//! the type, corner, icon and button scales).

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

/// The methods chained onto each `{start}(..)` call: `Icon::new(x).size(px(14.0)).text_color(c)`
/// gives `["size(px(14.0))", "text_color(c)"]`. Whitespace is dropped; stops at the end of the
/// chain (a `,`, `;` or closing paren at the chain's depth).
fn chained_calls(text: &str, start: &str) -> Vec<Vec<String>> {
    let bytes = text.as_bytes();
    let mut chains = Vec::new();
    let mut from = 0;
    while let Some(idx) = text[from..].find(start) {
        let at = from + idx;
        from = at + start.len();
        let before_ok = at == 0 || {
            let b = bytes[at - 1];
            !b.is_ascii_alphanumeric() && b != b'_' && b != b':'
        };
        if !before_ok {
            continue;
        }
        // Skip the constructor's own arguments.
        let mut i = at + start.len();
        let mut depth = 1;
        while i < bytes.len() && depth > 0 {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        let mut calls = Vec::new();
        loop {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() || bytes[j] != b'.' {
                break;
            }
            let name_start = j + 1;
            let mut k = name_start;
            while k < bytes.len() && (bytes[k].is_ascii_alphanumeric() || bytes[k] == b'_') {
                k += 1;
            }
            if k >= bytes.len() || bytes[k] != b'(' {
                break;
            }
            let mut e = k + 1;
            let mut d = 1;
            while e < bytes.len() && d > 0 {
                match bytes[e] {
                    b'(' => d += 1,
                    b')' => d -= 1,
                    _ => {}
                }
                e += 1;
            }
            calls.push(
                text[name_start..e]
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect(),
            );
            i = e;
        }
        chains.push(calls);
    }
    chains
}

/// An icon sized by hand (`.size(px(..))`, `.small()`, `.with_size(..)`) instead of `ICON_*`.
fn has_hand_sized_icon(text: &str) -> bool {
    chained_calls(text, "Icon::new(")
        .iter()
        .flatten()
        .any(|call| {
            call.starts_with("size(px(")
                || call.starts_with("size(gpui::px(")
                || call.starts_with("with_size(")
                || ["small()", "xsmall()", "large()"].contains(&call.as_str())
        })
}

/// A theme button resized in a view: each helper already has its size.
fn has_resized_button(text: &str) -> bool {
    [
        "primary_button(",
        "secondary_button(",
        "ghost_button(",
        "destructive_button(",
        "removal_button(",
        "icon_button(",
        "icon_button_xs(",
        "action_icon(",
    ]
    .iter()
    .flat_map(|start| chained_calls(text, start))
    .flatten()
    .any(|call| ["small()", "xsmall()", "large()"].contains(&call.as_str()))
}

/// A `.label("Cancel")` whose nearest button constructor before it is not a ghost: Cancel is
/// always the ghost button (DESIGN_RULES).
fn has_non_ghost_cancel(text: &str) -> bool {
    const KINDS: [&str; 7] = [
        "ghost_button(",
        "secondary_button(",
        "primary_button(",
        "destructive_button(",
        "removal_button(",
        "Button::new(",
        "ThemeButton::",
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

/// Buttons a dialog footer never holds: a footer confirms a removal with the solid
/// `destructive_button`, and the frameless inline icon belongs in text, not beside buttons.
const NOT_IN_FOOTER: [&str; 2] = ["removal_button(", "icon_button_xs("];

/// A `dialog_footer()` that holds a [`NOT_IN_FOOTER`] button (DESIGN_RULES "Controls").
fn has_row_button_in_footer(text: &str) -> bool {
    // Paths don't change which helper is called: `theme::dialog_footer()` is the same footer.
    let text = text.replace("crate::theme::", "").replace("theme::", "");
    chained_calls(&text, "dialog_footer(")
        .iter()
        .flatten()
        .any(|call| NOT_IN_FOOTER.iter().any(|button| call.contains(button)))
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
                "{rel}: Cancel must be a ghost (ghost_button); secondary is for actions that do something"
            ));
        }

        if !rel.ends_with("_tests.rs") && has_row_button_in_footer(&text) {
            errors.push(format!(
                "{rel}: a dialog footer confirms a removal with destructive_button, never removal_button or icon_button_xs"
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

        if !theme_file && !test_file {
            if text.contains(".line_height(") || text.contains(".text_size(") {
                errors.push(format!(
                    "{rel}: set text with TypeScale::type_size / prose_size; line heights come from the theme"
                ));
            }
            if text.contains(".rounded(px(") || text.contains(".rounded(gpui::px(") {
                errors.push(format!(
                    "{rel}: corners are RADIUS_SM / MD / LG / PILL (RADIUS_MARK for data marks)"
                ));
            }
            if has_hand_sized_icon(&text) {
                errors.push(format!(
                    "{rel}: icons are ICON_SM / ICON_MD / ICON_LG (ICON_TILE in place of a logo)"
                ));
            }
            if has_resized_button(&text) {
                errors.push(format!(
                    "{rel}: theme buttons keep their size; use icon_button_xs for a dense row"
                ));
            }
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
        errors.iter().any(|e| e.contains("Cancel must be a ghost")),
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
fn a_dialog_footer_confirms_a_removal_with_the_solid_destructive() {
    assert!(!has_row_button_in_footer(
        "dialog_footer().child(ghost_button(\"c\").label(\"Cancel\")).child(destructive_button(\"d\").label(\"Delete\"))"
    ));
    assert!(has_row_button_in_footer(
        "dialog_footer().child(ghost_button(\"c\").label(\"Cancel\")).child(removal_button(\"d\").label(\"Delete\"))"
    ));
    assert!(has_row_button_in_footer(
        "theme::dialog_footer().child(theme::icon_button_xs(\"c\"))"
    ));
}

#[test]
fn rejects_hand_picked_lines_corners_icon_sizes_and_button_sizes() {
    let tmp = TempDirGuard::new();
    let root = tmp.0.as_path();
    let views = root.join("src").join("views");
    fs::create_dir_all(&views).unwrap();
    fs::write(
        views.join("bad.rs"),
        "fn ui() {\n  div().text_size(TYPE_MICRO).rounded(px(6.0));\n  Icon::new(IconName::Plus)\n      .size(px(15.0))\n      .text_color(c);\n  ghost_button(\"g\").label(\"Go\").small();\n}\n",
    )
    .unwrap();
    let errors = check_desktop_design_rules(root);
    for needle in ["TypeScale", "corners are", "icons are", "keep their size"] {
        assert!(
            errors.iter().any(|e| e.contains(needle)),
            "missing {needle}: {errors:?}"
        );
    }
}

#[test]
fn tokens_pass_the_scale_rules() {
    let text = "fn ui() {\n  div().type_size(TYPE_MICRO).rounded(RADIUS_SM);\n  Icon::new(IconName::Plus).size(ICON_MD).text_color(c);\n  Icon::new(IconName::Plus).size(crate::theme::ICON_SM);\n  icon_button_xs(\"t\").icon(IconName::Search);\n  Spinner::new().small();\n}\n";
    assert!(!has_hand_sized_icon(text));
    assert!(!has_resized_button(text));
    assert!(has_hand_sized_icon("Icon::new(x).small()"));
    assert!(has_resized_button(
        "icon_button(id).icon(i).xsmall().tooltip(t)"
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

/// The app gives gpui no HTTP client, so `img()` and Markdown never fetch a web address: a
/// fetched image would tell its host that a message was opened, and hand it anything a bot put
/// in the address. Web images show as a card or a link that opens the browser instead
/// (`render_web_image_card` in chat bubbles, `web_images_as_links` in Markdown).
#[test]
fn desktop_never_gives_gpui_an_http_client() {
    let desktop_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    collect_rs_files(&desktop_root.join("src"), &mut files);
    let needles = [
        concat!("set_", "http_client("),
        concat!("with_", "http_client("),
    ];
    let offenders: Vec<String> = files
        .iter()
        .filter(|path| {
            let text = fs::read_to_string(path).unwrap_or_default();
            needles.iter().any(|needle| text.contains(needle))
        })
        .map(|path| {
            path.strip_prefix(desktop_root)
                .unwrap_or(path)
                .display()
                .to_string()
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "an HTTP client for gpui would make web images in chat load by themselves: {offenders:?}"
    );
}

/// Theme functions that wire the theme up rather than build a view, so DESIGN.md's map leaves
/// them out.
const THEME_PLUMBING: &[&str] = &[
    "apply_appearance",
    "dialog_entrance",
    "hex",
    "init_theme",
    "interaction_policy",
    "is_dark_appearance",
    "line_height",
    "motion_tokens",
    "prose_line_height",
    "segment_key_target",
    "sync_reduce_motion",
    "sync_system_appearance",
    "transition_f32",
];

/// The names a design doc cites in backticks: helpers written `name()` and tokens written
/// `NAME` or `PREFIX_*`.
fn cited_names(doc: &str) -> (Vec<String>, Vec<String>) {
    let mut helpers = Vec::new();
    let mut tokens = Vec::new();
    for (i, span) in doc.split('`').enumerate() {
        if i % 2 == 0 {
            continue;
        }
        if let Some(name) = span.strip_suffix("()") {
            if !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            {
                helpers.push(name.to_owned());
            }
        } else if span.len() > 2
            && span
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '*')
            && span.contains('_')
        {
            tokens.push(span.to_owned());
        }
    }
    (helpers, tokens)
}

fn desktop_sources(desktop_root: &Path) -> String {
    let mut files = Vec::new();
    collect_rs_files(&desktop_root.join("src"), &mut files);
    files
        .iter()
        .map(|path| fs::read_to_string(path).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn design_docs_cite_only_helpers_and_tokens_that_exist() {
    let desktop_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo_root = desktop_root.join("../..");
    let sources = desktop_sources(desktop_root);
    let mut missing = Vec::new();
    for doc in ["DESIGN.md", "DESIGN_RULES.md"] {
        let text = fs::read_to_string(repo_root.join(doc)).expect("design doc");
        let (helpers, tokens) = cited_names(&text);
        for name in helpers {
            if !sources.contains(&format!("fn {name}("))
                && !sources.contains(&format!("fn {name}<"))
            {
                missing.push(format!("{doc}: `{name}()`"));
            }
        }
        for token in tokens {
            let found = match token.strip_suffix('*') {
                Some(prefix) => sources.contains(&format!("const {prefix}")),
                None => sources.contains(&format!("const {token}:")),
            };
            if !found {
                missing.push(format!("{doc}: `{token}`"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "design docs cite names the code no longer has: {missing:?}"
    );
}

#[test]
fn design_docs_map_every_theme_helper() {
    let desktop_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let map = fs::read_to_string(desktop_root.join("../../DESIGN.md")).expect("DESIGN.md");
    let mut unmapped = Vec::new();
    for file in ["mod.rs", "states.rs", "dialogs.rs", "motion.rs"] {
        let text =
            fs::read_to_string(desktop_root.join("src/theme").join(file)).unwrap_or_default();
        for line in text.lines() {
            let Some(rest) = line.strip_prefix("pub fn ") else {
                continue;
            };
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !THEME_PLUMBING.contains(&name.as_str()) && !map.contains(&format!("`{name}()`")) {
                unmapped.push(format!("theme/{file}: {name}"));
            }
        }
    }
    assert!(
        unmapped.is_empty(),
        "add these to DESIGN.md's map (or THEME_PLUMBING if no view calls them): {unmapped:?}"
    );
}

#[test]
fn cited_names_reads_helpers_and_tokens_from_backticks() {
    let (helpers, tokens) = cited_names(
        "Use `primary_button()` at `CONTROL_HEIGHT`, `ICON_*` icons, `on_ok` and `Input`.",
    );
    assert_eq!(helpers, ["primary_button"]);
    assert_eq!(tokens, ["CONTROL_HEIGHT", "ICON_*"]);
}

/// Values a design doc spells out instead of naming the token that holds them: hex colours,
/// pixel and millisecond amounts, contrast ratios and size/line-height pairs.
fn spelled_values(doc: &str) -> Vec<String> {
    let is_number = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.');
    let words: Vec<&str> = doc
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| "()[],;`'\"".contains(c)))
        .map(|w| w.trim_end_matches('.'))
        .collect();
    let mut found = Vec::new();
    for (i, word) in words.iter().enumerate() {
        let hex = word.strip_prefix('#').is_some_and(|rest| {
            (3..=8).contains(&rest.len()) && rest.chars().all(|c| c.is_ascii_hexdigit())
        });
        let unit = ["px", "ms"].iter().any(|unit| {
            word.strip_suffix(unit).is_some_and(is_number)
                || (is_number(word) && words.get(i + 1).is_some_and(|next| next == unit))
        });
        let ratio = word.strip_suffix(":1").is_some_and(is_number);
        let pair = word
            .split_once('/')
            .is_some_and(|(a, b)| is_number(a) && is_number(b));
        if hex || unit || ratio || pair {
            found.push((*word).to_owned());
        }
    }
    found
}

#[test]
fn design_docs_name_tokens_rather_than_values() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut spelled = Vec::new();
    for doc in ["DESIGN.md", "DESIGN_RULES.md"] {
        let text = fs::read_to_string(repo_root.join(doc)).expect("design doc");
        spelled.extend(
            spelled_values(&text)
                .into_iter()
                .map(|v| format!("{doc}: {v}")),
        );
    }
    assert!(
        spelled.is_empty(),
        "name the token instead; its value lives in the theme's doc comment: {spelled:?}"
    );
}

#[test]
fn spelled_values_finds_colours_sizes_times_and_ratios() {
    let found = spelled_values(
        "A 28px button, 28 px high, `#4F46E5` fill, 200 ms fade, 4.5:1 labels, 13/18 text, \
         one `CONTROL_HEIGHT`, 3 kinds and step 2.",
    );
    assert_eq!(found, ["28px", "28", "#4F46E5", "200", "4.5:1", "13/18"]);
}
