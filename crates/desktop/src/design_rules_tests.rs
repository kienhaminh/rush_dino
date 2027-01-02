//! Native Rust tests for desktop UI rules that Clippy cannot express directly
//! (`FontWeight::BOLD+` prohibition, no generic `OK`/`Submit` labels, the shared error, retry,
//! dialog and confirm patterns, and the type, corner, icon and button scales).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Files that may still ask through a native alert (`window.prompt`): save/discard prompts of
/// file pages, the desktop update restart and the copy/upload choices in Spaces follow the
/// macOS alert convention. Every other confirmation is `theme::confirm_dialog`.
const NATIVE_PROMPT_ALLOWLIST: &[&str] = &[
    "crates/desktop/src/state/updates.rs",
    "crates/desktop/src/views/file_page/leave.rs",
    "crates/desktop/src/views/file_page/video/ui.rs",
    "crates/desktop/src/views/spaces/mod.rs",
    "crates/desktop/src/views/spaces/folder_browser.rs",
];

/// Files that may still parse legacy or server-supplied `" · "` labels via `.split_once(`.
const LEGACY_DOT_PARSE_ALLOWLIST: &[&str] = &["crates/desktop/src/views/chat/roster.rs"];

/// Helpers only the theme defines; a copy elsewhere drifts (GĐ2 removed 11 such copies).
const THEME_ONLY_FNS: &[&str] = &["fn error_line(", "fn status_dot(", "fn loading_line("];

/// Calls the theme wraps, with what to use instead. The first two let a mouse press take focus on
/// their own, so the next key draws a focus outline nobody asked for. A menu of the library's is
/// never the system's.
const THEME_ONLY_CALLS: &[(&str, &str)] = &[
    ("Switch::new(", "theme::toggle"),
    ("Checkbox::new(", "theme::checkbox"),
    ("Slider::new(", "theme::slider"),
    ("TabBar::new(", "theme::segmented_control"),
    (".tab_index(", "theme::KeyboardStop"),
    (".label(\"Cancel\")", "crate::theme::cancel_button"),
    ("gpui_component::menu", "theme::menu"),
    ("PopupMenu", "theme::menu::Menu"),
    ("gpui_component::popover", "theme::popover::Popover"),
];

fn desktop_src_files() -> &'static [(String, String)] {
    static CACHE: OnceLock<Vec<(String, String)>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let desktop_root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        collect_rs_files(&desktop_root.join("src"), &mut files);
        files
            .into_iter()
            .map(|path| {
                let rel = format!(
                    "crates/desktop/{}",
                    path.strip_prefix(desktop_root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/")
                );
                let text = fs::read_to_string(&path).unwrap_or_default();
                (rel, text)
            })
            .collect()
    })
}

fn design_rules_doc() -> &'static str {
    static DOC: OnceLock<String> = OnceLock::new();
    DOC.get_or_init(|| {
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../DESIGN_RULES.md"))
            .expect("DESIGN_RULES.md")
    })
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

/// Words that stay small inside a control's name (`Save and Sign In`, `Move to Trash`).
const SMALL_WORDS: [&str; 22] = [
    "a", "an", "and", "as", "at", "but", "by", "for", "from", "if", "in", "into", "nor", "of",
    "on", "or", "over", "per", "the", "to", "vs", "with",
];

/// Names of controls that are not written as macOS writes them, with a capital on the first word
/// and on every one that is not a [`SMALL_WORDS`]. The label of a checkbox and a question are
/// sentences, so those stay as they are.
fn plain_case_labels(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for needle in [
        ".label(\"",
        "MenuItem::new(\"",
        "dialog_title(\"",
        "heading(\"",
    ] {
        let mut from = 0;
        while let Some(idx) = text[from..].find(needle) {
            let at = from + idx;
            from = at + needle.len();
            let Some(end) = text[from..].find('"') else {
                break;
            };
            let label = &text[from..from + end];
            let statement = text[..at].rfind([';', '}']).map_or(0, |start| start + 1);
            let sentence = text[statement..at].contains("checkbox(") || label.ends_with(['?', '.']);
            let plain = label.split_whitespace().enumerate().any(|(ix, word)| {
                let letters = word.trim_matches(|c: char| !c.is_alphanumeric());
                (ix == 0 || !SMALL_WORDS.contains(&letters))
                    && !word.contains('{')
                    && letters.starts_with(|c: char| c.is_lowercase())
            });
            if plain && !sentence {
                found.push(label);
            }
        }
    }
    found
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

/// A hand-built container: a `div`/`h_flex`/`v_flex` chain with a container corner and a fill
/// or edge. A fixed-size tile (`.size(..)`, an icon badge) is not a container.
fn is_container(calls: &[String]) -> bool {
    let corner = calls
        .iter()
        .any(|c| c.starts_with("rounded(") && (c.contains("RADIUS_LG") || c.contains("RADIUS_MD")));
    let face = calls
        .iter()
        .any(|c| c.starts_with("bg(") || c.starts_with("border_1("));
    let tile = calls.iter().any(|c| c.starts_with("size("));
    corner && face && !tile
}

const CONTAINER_HELPERS: [&str; 4] = [
    "detail_list(",
    "floating_surface(",
    "sheet_surface(",
    "dialog_surface(",
];

fn holds_container(text: &str) -> bool {
    CONTAINER_HELPERS.iter().any(|helper| text.contains(helper))
        || ["div(", "h_flex(", "v_flex("].iter().any(|start| {
            chained_calls(text, start)
                .iter()
                .any(|calls| is_container(calls))
        })
}

/// A container whose own children include another container: a card in a card.
fn has_nested_container(text: &str) -> bool {
    ["div(", "h_flex(", "v_flex("].iter().any(|start| {
        chained_calls(text, start).iter().any(|calls| {
            is_container(calls)
                && calls.iter().any(|c| {
                    (c.starts_with("child(") || c.starts_with("children(")) && holds_container(c)
                })
        })
    })
}

/// Emoji and pictographs in the app's own chrome; icons come from the icon set.
fn has_emoji(text: &str) -> bool {
    text.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(str::chars)
        .any(|c| matches!(c as u32, 0x1F300..=0x1FAFF | 0x2600..=0x27BF))
}

const FILLER_WORDS: [&str; 10] = [
    "seamless",
    "seamlessly",
    "effortless",
    "effortlessly",
    "powerful",
    "supercharge",
    "unlock",
    "leverage",
    "empower",
    "magical",
];

/// Marketing filler inside a string literal.
fn has_filler_copy(text: &str) -> bool {
    text.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| line.split('"').skip(1).step_by(2))
        .flat_map(|literal| literal.split(|c: char| !c.is_ascii_alphabetic()))
        .any(|word| FILLER_WORDS.contains(&word.to_ascii_lowercase().as_str()))
}

/// What builds an animation's timing in place: a duration, easing or spring of its own.
const ANIMATION_TIMING: [&str; 7] = [
    "Animation::new(",
    "Transition::new(",
    "Spring::new(",
    "SpringConfig::new(",
    "Easing::",
    ".with_easing(",
    "fn ease_",
];

/// The one file that holds every animation timing; everything else takes names from it.
const ANIMATION_FILE: &str = "crates/desktop/src/theme/animation.rs";

/// Animation timing written in code rather than taken from [`ANIMATION_FILE`]. A token counts
/// only as a whole name (`SpringAnimation::new(` wraps a theme spring and is not one).
fn has_animation_timing(text: &str) -> bool {
    text.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .any(|line| {
            ANIMATION_TIMING.iter().any(|token| {
                line.match_indices(token).any(|(at, _)| {
                    !token.starts_with(|c: char| c.is_ascii_alphabetic())
                        || !line[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                })
            })
        })
}

/// Double-quoted string literals on a source line, respecting backslash escapes.
fn line_string_literals(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let start = i + 1;
            i = start;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    out.push(&line[start..i]);
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    out
}

/// Inline separator punctuation (`·`, ` • `, ` | `) joining UI fields inside a production string
/// literal. Stops at `#[cfg(test)]` so test fixtures (such as Markdown tables) are ignored.
fn has_inline_separator(text: &str, allow_split_once_dot: bool) -> bool {
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("#[cfg(test)]") {
            break;
        }
        if trimmed.starts_with("//") {
            continue;
        }
        let split_once_allowed = allow_split_once_dot && line.contains(".split_once(");
        for lit in line_string_literals(line) {
            let lower = lit.to_ascii_lowercase();
            let has_dot =
                lit.contains('·') || lower.contains("\\u{00b7}") || lower.contains("\\u{b7}");
            if has_dot && !split_once_allowed {
                return true;
            }
            if lit.contains(" • ") || lit.contains(" | ") {
                return true;
            }
        }
    }
    false
}

fn check_desktop_sources<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<String> {
    let mut errors = Vec::new();

    for (rel, text) in files {
        if rel == "crates/desktop/src/design_rules_tests.rs" {
            continue;
        }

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

        if !rel.ends_with("_tests.rs") && has_generic_button_label(text) {
            errors.push(format!(
                "{rel}: generic button labels ('OK'/'Submit') are disallowed; use verb-first labels"
            ));
        }

        let shown = text.split("#[cfg(test)]").next().unwrap_or_default();
        if !rel.ends_with("_tests.rs") {
            for label in plain_case_labels(shown) {
                errors.push(format!(
                    "{rel}: write \"{label}\" as macOS writes a control's name, with a capital on each main word"
                ));
            }
        }

        if !rel.ends_with("_tests.rs") && has_row_button_in_footer(text) {
            errors.push(format!(
                "{rel}: a dialog footer confirms a removal with destructive_button, never removal_button or icon_button_xs"
            ));
        }

        let theme_file = rel.starts_with("crates/desktop/src/theme");
        let test_file = rel.ends_with("_tests.rs");

        if !theme_file {
            for (call, instead) in THEME_ONLY_CALLS {
                if text.contains(call) {
                    errors.push(format!(
                        "{rel}: `{call}` is for the theme alone; use {instead}"
                    ));
                }
            }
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
                "{rel}: a failed load offers \"Try Again\" (theme::retry_button / TRY_AGAIN)"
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
            if has_hand_sized_icon(text) {
                errors.push(format!(
                    "{rel}: icons are ICON_SM / ICON_MD / ICON_LG (ICON_TILE in place of a logo)"
                ));
            }
            if has_resized_button(text) {
                errors.push(format!(
                    "{rel}: theme buttons keep their size; use icon_button_xs for a dense row"
                ));
            }
        }

        if !test_file && text.contains(".prompt(") && !NATIVE_PROMPT_ALLOWLIST.contains(&rel) {
            errors.push(format!(
                "{rel}: confirm with theme::confirm_dialog, not a native prompt"
            ));
        }

        if rel != ANIMATION_FILE
            && !test_file
            && !rel.ends_with("/tests.rs")
            && has_animation_timing(text)
        {
            errors.push(format!(
                "{rel}: animation timing (duration, easing, spring) lives in theme/animation.rs; take a name from there"
            ));
        }

        let chrome = (rel.starts_with("crates/desktop/src/views/")
            || rel.starts_with("crates/desktop/src/shell/"))
            && !test_file;
        if chrome && has_nested_container(text) {
            errors.push(format!(
                "{rel}: a container holds another container; separate inside it with spacing, a heading or one hairline"
            ));
        }
        if chrome && has_emoji(text) {
            errors.push(format!(
                "{rel}: emoji in the app's own UI; use an icon from the icon set (emoji belong to user content)"
            ));
        }
        if chrome && has_filler_copy(text) {
            errors.push(format!(
                "{rel}: marketing filler in UI copy; say what it does with a specific verb"
            ));
        }
        if !test_file
            && !rel.ends_with("/tests.rs")
            && has_inline_separator(text, LEGACY_DOT_PARSE_ALLOWLIST.contains(&rel))
        {
            errors.push(format!(
                "{rel}: inline separator punctuation ('·', ' • ', ' | ') is disallowed; follow DESIGN_RULES.md (left/right layout, kv_row(), meta_row(), or natural punctuation)"
            ));
        }
    }

    errors
}

#[test]
fn desktop_crate_satisfies_non_clippy_design_rules() {
    let errors = check_desktop_sources(
        desktop_src_files()
            .iter()
            .map(|(rel, text)| (rel.as_str(), text.as_str())),
    );
    assert!(
        errors.is_empty(),
        "desktop design rule violations:\n{}",
        errors.join("\n")
    );
}

/// The app gives gpui no HTTP client, so `img()` and Markdown never fetch a web address: a
/// fetched image would tell its host that a message was opened, and hand it anything a bot put
/// in the address. Web images show as a card or a link that opens the browser instead
/// (`render_web_image_card` in chat bubbles, `web_images_as_links` in Markdown).
#[test]
fn desktop_never_gives_gpui_an_http_client() {
    let needles = [
        concat!("set_", "http_client("),
        concat!("with_", "http_client("),
    ];
    let offenders: Vec<&str> = desktop_src_files()
        .iter()
        .filter(|(_, text)| needles.iter().any(|needle| text.contains(needle)))
        .map(|(rel, _)| rel.as_str())
        .collect();
    assert!(
        offenders.is_empty(),
        "an HTTP client for gpui would make web images in chat load by themselves: {offenders:?}"
    );
}

fn uses_legacy_component_icon_name(text: &str) -> bool {
    if text.contains("gpui_component::IconName") {
        return true;
    }
    let mut rest = text;
    while let Some(idx) = rest.find("gpui_component::{") {
        let after = &rest[idx + "gpui_component::{".len()..];
        if let Some(end) = after.find(';') {
            let block = &after[..end];
            if block
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|tok| tok == "IconName")
            {
                return true;
            }
        }
        rest = after;
    }
    false
}

fn extract_icon_variants(text: &str, prefix: &str, out: &mut std::collections::BTreeSet<String>) {
    let mut rest = text;
    while let Some(idx) = rest.find(prefix) {
        let after = &rest[idx + prefix.len()..];
        let len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if len > 0 && after.as_bytes()[0].is_ascii_uppercase() {
            out.insert(after[..len].to_owned());
        }
        rest = &after[len..];
    }
}

fn declared_rush_icons(assets_src: &str) -> std::collections::BTreeSet<String> {
    let after = assets_src
        .split_once("icon_assets!(")
        .and_then(|(_, rest)| rest.split_once('['))
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(list, _)| list)
        .expect("theme/assets.rs should declare icon_assets!(RushIcons, [...])");
    after
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| !tok.is_empty() && tok.as_bytes()[0].is_ascii_uppercase())
        .map(str::to_owned)
        .collect()
}

/// Desktop standardizes on `gpui_kit_assets::IconName` (`KitIcon`) and embeds only the exact
/// icons it uses via `icon_assets!(RushIcons, [...])` in `theme/assets.rs`.
#[test]
fn desktop_uses_only_declared_lucide_icons() {
    use std::collections::BTreeSet;

    let files = desktop_src_files();
    let legacy: Vec<&str> = files
        .iter()
        .filter(|(rel, text)| {
            rel != "crates/desktop/src/design_rules_tests.rs"
                && uses_legacy_component_icon_name(text)
        })
        .map(|(rel, _)| rel.as_str())
        .collect();
    assert!(
        legacy.is_empty(),
        "use gpui_kit_assets::IconName (KitIcon) instead of legacy gpui_component::IconName: {legacy:?}"
    );

    let assets_src = files
        .iter()
        .find(|(rel, _)| rel == "crates/desktop/src/theme/assets.rs")
        .map(|(_, text)| text.as_str())
        .expect("theme/assets.rs present");
    let declared = declared_rush_icons(assets_src);

    let mut used = BTreeSet::new();
    for (rel, text) in files {
        if rel == "crates/desktop/src/theme/assets.rs"
            || rel == "crates/desktop/src/design_rules_tests.rs"
        {
            continue;
        }
        extract_icon_variants(text, "KitIcon::", &mut used);
        extract_icon_variants(text, "IconName::", &mut used);
    }

    let missing: Vec<&String> = used.difference(&declared).collect();
    let unused: Vec<&String> = declared.difference(&used).collect();
    assert!(
        missing.is_empty() && unused.is_empty(),
        "RushIcons in theme/assets.rs drifted from desktop usage — missing: {missing:?}, unused: {unused:?}"
    );
}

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

#[test]
fn design_docs_cite_only_helpers_and_tokens_that_exist() {
    let files = desktop_src_files();
    let any_contains = |needle: &str| files.iter().any(|(_, text)| text.contains(needle));
    let (helpers, tokens) = cited_names(design_rules_doc());
    let mut missing: Vec<String> = helpers
        .into_iter()
        .filter(|name| {
            !any_contains(&format!("fn {name}(")) && !any_contains(&format!("fn {name}<"))
        })
        .map(|name| format!("`{name}()`"))
        .collect();
    missing.extend(
        tokens
            .into_iter()
            .filter(|token| !match token.strip_suffix('*') {
                Some(prefix) => any_contains(&format!("const {prefix}")),
                None => any_contains(&format!("const {token}:")),
            }),
    );
    assert!(
        missing.is_empty(),
        "DESIGN_RULES.md cites names the code no longer has: {missing:?}"
    );
}

#[test]
fn design_docs_point_at_files_that_exist() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let broken: Vec<&str> = design_rules_doc()
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|span| span.starts_with("crates/") && !span.contains(' '))
        .filter(|span| !repo_root.join(span).exists())
        .collect();
    assert!(
        broken.is_empty(),
        "DESIGN_RULES.md points at missing paths: {broken:?}"
    );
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
    let spelled = spelled_values(design_rules_doc());
    assert!(
        spelled.is_empty(),
        "DESIGN_RULES.md: name the token instead; its value lives in the theme's doc comment: \
         {spelled:?}"
    );
}

#[test]
fn design_rule_linter_rejects_violations_and_accepts_scale_tokens() {
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "crates/desktop/src/views/labels.rs",
            "fn ui() {\n  div().font_weight(FontWeight::BOLD);\n  primary_button(\"a\").label(\"OK\");\n  primary_button(\"b\").label(\"Save changes\");\n  secondary_button(\"c\").label(\"Cancel\");\n}\n",
            &[
                "FontWeight::BOLD",
                "generic button labels",
                "use crate::theme::cancel_button",
                "Save changes",
            ],
        ),
        (
            "crates/desktop/src/views/scales.rs",
            "fn ui() {\n  div().text_size(TYPE_MICRO).rounded(px(6.0));\n  Icon::new(IconName::Plus)\n      .size(px(15.0))\n      .text_color(c);\n  ghost_button(\"g\").label(\"Go\").small();\n}\n",
            &["TypeScale", "corners are", "icons are", "keep their size"],
        ),
        (
            "crates/desktop/src/views/patterns.rs",
            "fn error_line(m: &str) {}\nfn ui() {\n  secondary_button(\"r\").label(\"Retry\");\n  window.open_dialog(cx, |d, _, _| d);\n  window.prompt(PromptLevel::Warning, \"Remove?\", None, &[\"Remove\"], cx);\n}\n",
            &[
                "defined once in the theme",
                "Try Again",
                "dialog_frame",
                "confirm_dialog",
            ],
        ),
    ];
    for (rel, src, expected) in cases {
        let errors = check_desktop_sources([(*rel, *src)]);
        for needle in *expected {
            assert!(
                errors.iter().any(|e| e.contains(needle)),
                "{rel} missing {needle}: {errors:?}"
            );
        }
    }

    assert_eq!(
        plain_case_labels(
            "b(\"a\").label(\"Save changes\"); MenuItem::new(\"copy\"); dialog_title(\"New bot\")"
        ),
        ["Save changes", "copy", "New bot"]
    );
    for fine in [
        "b(\"a\").label(\"Save and Sign In\")",
        "MenuItem::new(\"Sign In with OpenRouter\")",
        "b(\"a\").label(\"Đặt Lại\")",
        "dialog_title(\"Apply tuned prompt?\")",
        "checkbox(\"a\").checked(on).label(\"Stay quiet if nothing new\")",
    ] {
        assert_eq!(plain_case_labels(fine), Vec::<&str>::new(), "{fine}");
    }

    assert!(!has_row_button_in_footer(
        "dialog_footer().child(cancel_button(\"c\")).child(destructive_button(\"d\").label(\"Delete\"))"
    ));
    assert!(has_row_button_in_footer(
        "dialog_footer().child(cancel_button(\"c\")).child(removal_button(\"d\").label(\"Delete\"))"
    ));
    assert!(has_row_button_in_footer(
        "theme::dialog_footer().child(theme::icon_button_xs(\"c\"))"
    ));

    let valid_tokens = "fn ui() {\n  div().type_size(TYPE_MICRO).rounded(RADIUS_SM);\n  Icon::new(IconName::Plus).size(ICON_MD).text_color(c);\n  Icon::new(IconName::Plus).size(crate::theme::ICON_SM);\n  icon_button_xs(\"t\").icon(IconName::Search);\n  Spinner::new().small();\n}\n";
    assert!(!has_hand_sized_icon(valid_tokens));
    assert!(!has_resized_button(valid_tokens));
    assert!(has_hand_sized_icon("Icon::new(x).small()"));
    assert!(has_resized_button(
        "icon_button(id).icon(i).xsmall().tooltip(t)"
    ));
}

#[test]
fn design_rule_helpers_detect_nested_containers_copy_timing_separators_and_doc_values() {
    assert_eq!(
        spelled_values(
            "A 28px button, 28 px high, `#4F46E5` fill, 200 ms fade, 4.5:1 labels, 13/18 text, \
             one `CONTROL_HEIGHT`, 3 kinds and step 2."
        ),
        ["28px", "28", "#4F46E5", "200", "4.5:1", "13/18"]
    );

    let card = "div().p_3().rounded(RADIUS_LG).bg(rush.item)";
    assert!(has_nested_container(&format!(
        "{card}.child(div().rounded(RADIUS_MD).border_1().child(\"x\"))"
    )));
    assert!(has_nested_container(&format!(
        "{card}.child(theme::detail_list(rows, &rush))"
    )));
    assert!(!has_nested_container(&format!(
        "{card}.child(div().size(px(40.0)).rounded(RADIUS_MD).bg(tile)).child(v_flex().gap_2().border_t_1())"
    )));
    assert!(!has_nested_container(&format!(
        "v_flex().gap_4().child({card}).child({card})"
    )));

    assert!(has_emoji("label(\"\u{1F680} Launch\")"));
    assert!(!has_emoji("// \u{1F680} in a comment\nlabel(\"Launch\")"));
    assert!(has_filler_copy("note(\"Seamlessly sync your files\")"));
    assert!(!has_filler_copy(
        "note(\"Sync your files\"); let powerful = 1;"
    ));

    for bad in [
        ".with_animation(\"wave\", Animation::new(Duration::from_millis(900)).repeat(), f)",
        ".transition(Transition::new(d).easing(Easing::EaseOut))",
        "fn ease_in(t: f32) -> f32 { t * t }",
    ] {
        assert!(has_animation_timing(bad), "{bad}");
    }
    for ok in [
        "SpringAnimation::new(theme_spring)",
        "// Animation::new( in a comment\n.with_animation(id, theme::popover_entrance(), f)",
        "crate::theme::ease_out_quart(t)",
    ] {
        assert!(!has_animation_timing(ok), "{ok}");
    }

    for (src, allow_split, expected) in [
        ("div().child(\"P3 · Watching\")", false, true),
        ("div().child(\"·\")", false, true),
        ("div().child(\"A \\u{00b7} B\")", false, true),
        ("div().child(\"A \\u{B7} B\")", false, true),
        ("div().child(\"A • B\")", false, true),
        ("div().child(\"A | B\")", false, true),
        ("s.split_once(\" · \")", false, true),
        ("s.split_once(\" · \")", true, false),
        (
            "// A · B in a comment\nlet prefix = \"• \";\nlet bullet = \"•\";",
            false,
            false,
        ),
        (
            "let ok = \"1 task, 2 occurrences\";\nlet kv = \"Suggested action: check logs\";\nlet sent = \"Can't reach the server. Attachments saved.\";\n#[cfg(test)]\nmod tests { const TABLE: &str = \"| a | b |\"; }",
            false,
            false,
        ),
    ] {
        assert_eq!(has_inline_separator(src, allow_split), expected, "{src}");
    }
}
