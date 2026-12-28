//! Automatic normalization and verification for file links emitted by bots in chat replies
//! and native UI cards (`send_user`, `render_ui`, and final assistant text).
//!
//! - Rewrites easily fixable mistakes silently (bare `/Users/...` or `~/...` paths into
//!   `file:///...`, paths inside `<runtime_home>/space/` into `rushdino://space/...`, literal
//!   spaces inside `rushdino://space/` URLs into `%20`).
//! - Checks remaining `rushdino://space/...`, `rushdino://source/...`, `file://...`, and
//!   unsafe schemes against known rules, the SQLite catalog, and (when local) the disk.
use std::{
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

use regex::Regex;
use sqlx::SqlitePool;

pub const PERSONAL_SPACE_ID: &str = "00000000-0000-4000-8000-000000000001";
const MAX_LISTED: usize = 8;

#[cfg(unix)]
const BLOCKED_UNIX_PREFIXES: &[&str] = &[
    "/etc",
    "/private/etc",
    "/System",
    "/usr",
    "/bin",
    "/sbin",
    "/dev",
    "/proc",
    "/sys",
];

static UI_LINK_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?:rushdino://(?:space|source)/|file://|javascript:|vbscript:)[^\s"'<>\]\)]+"#,
    )
    .unwrap()
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenLink {
    pub href: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
struct ParsedLink<'a> {
    target_start: usize,
    target_end: usize,
    target: &'a str,
}

/// Resolves the operator's home directory from the environment without extra crate deps.
pub fn env_user_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Rewrites easily fixable markdown link targets in `text` while leaving code fences and
/// inline code spans untouched.
pub fn normalize_links(
    text: &str,
    runtime_home: Option<&Path>,
    user_home: Option<&Path>,
) -> String {
    if !text.contains("](") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    let mut fence: Option<(char, usize)> = None;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        if let Some((fc, len)) = fence {
            if is_fence_close(bare, fc, len) {
                fence = None;
            }
            out.push_str(line);
            continue;
        }
        if let Some(open) = parse_fence_open(bare) {
            fence = Some(open);
            out.push_str(line);
            continue;
        }
        let mut copied = 0;
        for link in scan_links_in_line(line) {
            let trimmed = link.target.trim();
            let replacement = normalize_target(trimmed, runtime_home, user_home);
            if let Some(new_target) = replacement {
                out.push_str(&line[copied..link.target_start]);
                out.push_str(&new_target);
                copied = link.target_end;
                changed = true;
            }
        }
        out.push_str(&line[copied..]);
    }
    if changed {
        out
    } else {
        text.to_owned()
    }
}

fn normalize_target(
    target: &str,
    runtime_home: Option<&Path>,
    user_home: Option<&Path>,
) -> Option<String> {
    if target.is_empty() {
        return None;
    }
    // Literal spaces in rushdino://space/ URLs.
    if target.starts_with("rushdino://space/") && target.contains(' ') {
        return Some(target.replace(' ', "%20"));
    }
    // file:/// or file://localhost/ pointing inside <runtime_home>/space/<rel>.
    if let Some(raw_path) = target
        .strip_prefix("file:///")
        .or_else(|| target.strip_prefix("file://localhost/"))
    {
        if let Some(decoded) = percent_decode(raw_path) {
            if !decoded.is_empty() && !decoded.chars().any(char::is_control) {
                let path = uri_decoded_to_path(&decoded)?;
                if let Some(rel) = space_rel_from_path(&path, runtime_home) {
                    return Some(space_file_link(PERSONAL_SPACE_ID, &rel));
                }
            }
        }
        return None;
    }
    // Bare ~/... or /... paths (never protocol-relative //... or URLs with schemes).
    if target.starts_with("~/") || (target.starts_with('/') && !target.starts_with("//")) {
        let abs = if let Some(rest) = target.strip_prefix("~/") {
            user_home?.join(rest)
        } else {
            PathBuf::from(target)
        };
        if abs.to_string_lossy().chars().any(char::is_control)
            || abs.components().any(|c| matches!(c, Component::ParentDir))
            || is_blocked_system_path(&abs)
        {
            return None;
        }
        if let Some(rel) = space_rel_from_path(&abs, runtime_home) {
            return Some(space_file_link(PERSONAL_SPACE_ID, &rel));
        }
        return path_to_file_uri(&abs);
    }
    None
}

/// Checks markdown links in `text` (skipping code fences, inline code spans, and images).
pub async fn check_links(
    text: &str,
    pool: Option<&SqlitePool>,
    runtime_home: Option<&Path>,
    check_local_disk: bool,
) -> Vec<BrokenLink> {
    if !text.contains("](") {
        return Vec::new();
    }
    let mut hrefs = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        if let Some((fc, len)) = fence {
            if is_fence_close(bare, fc, len) {
                fence = None;
            }
            continue;
        }
        if let Some(open) = parse_fence_open(bare) {
            fence = Some(open);
            continue;
        }
        for link in scan_links_in_line(line) {
            let href = strip_angle_brackets(link.target.trim());
            if !href.is_empty() && !hrefs.contains(&href.to_owned()) {
                hrefs.push(href.to_owned());
            }
        }
    }
    verify_hrefs(hrefs, pool, runtime_home, check_local_disk).await
}

/// Checks URLs embedded in `render_ui` JSON or `send_user.ui` YAML strings.
pub async fn check_ui_links(
    ui_text: &str,
    pool: Option<&SqlitePool>,
    runtime_home: Option<&Path>,
    check_local_disk: bool,
) -> Vec<BrokenLink> {
    let mut hrefs = Vec::new();
    for found in UI_LINK_PATTERN.find_iter(ui_text) {
        let href = found.as_str().trim_end_matches(['.', ',', ';', '\\']);
        if !href.is_empty() && !hrefs.contains(&href.to_owned()) {
            hrefs.push(href.to_owned());
        }
    }
    verify_hrefs(hrefs, pool, runtime_home, check_local_disk).await
}

async fn verify_hrefs(
    hrefs: Vec<String>,
    pool: Option<&SqlitePool>,
    runtime_home: Option<&Path>,
    check_local_disk: bool,
) -> Vec<BrokenLink> {
    let mut broken = Vec::new();
    for href in hrefs {
        if let Some(reason) = validate_href(&href, pool, runtime_home, check_local_disk).await {
            broken.push(BrokenLink { href, reason });
        }
    }
    broken
}

async fn validate_href(
    href: &str,
    pool: Option<&SqlitePool>,
    runtime_home: Option<&Path>,
    check_local_disk: bool,
) -> Option<String> {
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("javascript:") || lower.starts_with("vbscript:") {
        return Some("unsupported link scheme".to_owned());
    }
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        return None;
    }
    if let Some(rest) = href.strip_prefix("rushdino://space/") {
        let Some((raw_space_id, encoded_path)) = rest.split_once('/') else {
            return Some("malformed Space link (expected rushdino://space/<id>/<path>)".to_owned());
        };
        if raw_space_id.is_empty() {
            return Some("missing Space ID".to_owned());
        }
        let Some(decoded_path) = percent_decode(encoded_path) else {
            return Some("invalid percent-encoding in Space path".to_owned());
        };
        if !space_relative_path(&decoded_path) {
            return Some("invalid or escaping Space path".to_owned());
        }
        let space_id = canonical_space_id(raw_space_id);
        let disk_exists = check_local_disk
            && space_id == PERSONAL_SPACE_ID
            && runtime_home.is_some_and(|home| home.join("space").join(&decoded_path).exists());
        if disk_exists {
            return None;
        }
        if let Some(pool) = pool {
            let has_spaces: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spaces)")
                .fetch_one(pool)
                .await
                .unwrap_or(false);
            if has_spaces {
                let space_exists: bool =
                    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spaces WHERE id = ?1)")
                        .bind(space_id)
                        .fetch_one(pool)
                        .await
                        .unwrap_or(false);
                if !space_exists {
                    return Some("unknown Space ID".to_owned());
                }
            }
            let in_local_entries: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM space_local_entries WHERE space_id = ?1 AND path = ?2 AND active = 1)",
            )
            .bind(space_id)
            .bind(&decoded_path)
            .fetch_one(pool)
            .await
            .unwrap_or(false);
            let in_space_files: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM space_files WHERE space_id = ?1 AND path = ?2 AND archived_at IS NULL)",
            )
            .bind(space_id)
            .bind(&decoded_path)
            .fetch_one(pool)
            .await
            .unwrap_or(false);
            if in_local_entries || in_space_files {
                return None;
            }
            let catalog_complete: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM space_local_catalogs WHERE space_id = ?1 AND truncated = 0)",
            )
            .bind(space_id)
            .fetch_one(pool)
            .await
            .unwrap_or(false);
            let local_space_dir_present = check_local_disk
                && space_id == PERSONAL_SPACE_ID
                && runtime_home.is_some_and(|home| home.join("space").is_dir());
            if catalog_complete || local_space_dir_present {
                return Some("file not found in Space".to_owned());
            }
        } else if check_local_disk
            && space_id == PERSONAL_SPACE_ID
            && runtime_home.is_some_and(|home| home.join("space").is_dir())
        {
            return Some("file not found in Space".to_owned());
        }
        return None;
    }
    if let Some(id) = href.strip_prefix("rushdino://source/") {
        if id.len() != 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Some("invalid attachment source ID (expected 64 lowercase hex)".to_owned());
        }
        if let Some(pool) = pool {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM context_sources WHERE id = ?1)")
                    .bind(id)
                    .fetch_one(pool)
                    .await
                    .unwrap_or(true);
            if !exists {
                return Some("attachment not found".to_owned());
            }
        }
        return None;
    }
    if lower.starts_with("file://") {
        let Some(raw_path) = href
            .strip_prefix("file:///")
            .or_else(|| href.strip_prefix("file://localhost/"))
        else {
            return Some("blocked or invalid file:// URI".to_owned());
        };
        let Some(decoded) = percent_decode(raw_path) else {
            return Some("blocked or invalid file:// URI".to_owned());
        };
        if decoded.is_empty() || decoded.chars().any(char::is_control) {
            return Some("blocked or invalid file:// URI".to_owned());
        }
        let Some(path) = uri_decoded_to_path(&decoded) else {
            return Some("blocked or invalid file:// URI".to_owned());
        };
        if path.components().any(|c| matches!(c, Component::ParentDir))
            || is_blocked_system_path(&path)
        {
            return Some("blocked or invalid file:// URI".to_owned());
        }
        #[cfg(unix)]
        if path == Path::new("/") {
            return Some("blocked or invalid file:// URI".to_owned());
        }
        if check_local_disk && !path.exists() {
            return Some("local file not found on disk".to_owned());
        }
        return None;
    }
    // Allow anchors (#section) and plain relative doc links.
    None
}

/// What the bot is told when a tool call (`send_user` / `render_ui`) is held once.
pub fn hold_message(broken: &[BrokenLink]) -> String {
    format!(
        "Not sent yet. These links failed verification: {}. Check the real path or tool output and fix or drop any broken link. If you intentionally need to keep a link as written, send the same call again and it will go through.",
        format_list(broken)
    )
}

/// Ephemeral reminder injected once when a final assistant message contains broken links.
pub fn recheck_prompt(broken: &[BrokenLink]) -> String {
    format!(
        "Before finishing, verify the links in your last draft: {}. Fix or remove any link that does not exist or is blocked (use `rushdino://space/...` for files in My Space and `file:///absolute/path` for existing local files outside Space), then write your corrected final reply.",
        format_list(broken)
    )
}

fn format_list(broken: &[BrokenLink]) -> String {
    let mut parts: Vec<String> = broken
        .iter()
        .take(MAX_LISTED)
        .map(|item| format!("`{}` ({})", item.href, item.reason))
        .collect();
    if broken.len() > MAX_LISTED {
        parts.push(format!("and {} more", broken.len() - MAX_LISTED));
    }
    parts.join(", ")
}

fn canonical_space_id(space_id: &str) -> &str {
    if space_id == PERSONAL_SPACE_ID
        || matches!(
            space_id.to_ascii_lowercase().as_str(),
            "personal" | "my-space" | "my_space" | "default"
        )
    {
        PERSONAL_SPACE_ID
    } else {
        space_id
    }
}

pub(crate) fn links_personal_file(markdown: &str, path: &str) -> bool {
    use pulldown_cmark::{Event, Parser, Tag};
    Parser::new(markdown).any(|event| {
        let Event::Start(Tag::Link { dest_url, .. }) = event else {
            return false;
        };
        dest_url
            .strip_prefix("rushdino://space/")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(id, encoded)| {
                canonical_space_id(id) == PERSONAL_SPACE_ID
                    && percent_decode(encoded).as_deref() == Some(path)
            })
    })
}

pub(crate) fn space_relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

pub(crate) fn space_file_link(space_id: &str, path: &str) -> String {
    let encoded: String = path
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("rushdino://space/{space_id}/{encoded}")
}

fn path_to_file_uri(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    let without_leading = text.strip_prefix('/')?;
    if without_leading.is_empty() {
        return None;
    }
    let encoded: String = without_leading
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    Some(format!("file:///{encoded}"))
}

fn space_rel_from_path(path: &Path, runtime_home: Option<&Path>) -> Option<String> {
    let home = runtime_home?;
    let space_dir = home.join("space");
    let rel = if let Ok(r) = path.strip_prefix(&space_dir) {
        r.to_path_buf()
    } else {
        let canon_space = space_dir.canonicalize().ok()?;
        let canon_path = path.canonicalize().ok()?;
        canon_path.strip_prefix(&canon_space).ok()?.to_path_buf()
    };
    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(seg) => seg.to_str().map(str::to_owned),
            _ => None,
        })
        .collect();
    let joined = parts.join("/");
    space_relative_path(&joined).then_some(joined)
}

fn uri_decoded_to_path(decoded: &str) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        Some(PathBuf::from(format!("/{decoded}")))
    }
    #[cfg(windows)]
    {
        let bytes = decoded.as_bytes();
        if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
            return None;
        }
        Some(PathBuf::from(decoded))
    }
}

fn is_blocked_system_path(path: &Path) -> bool {
    #[cfg(unix)]
    {
        BLOCKED_UNIX_PREFIXES
            .iter()
            .any(|prefix| path.starts_with(prefix))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn strip_angle_brackets(target: &str) -> &str {
    target
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(target)
}

fn strip_up_to_three_spaces(line: &str) -> Option<&str> {
    let spaces = line.bytes().take_while(|b| *b == b' ').count();
    if spaces > 3 || line.as_bytes().get(spaces) == Some(&b'\t') {
        return None;
    }
    Some(&line[spaces..])
}

fn parse_fence_open(line: &str) -> Option<(char, usize)> {
    let rest = strip_up_to_three_spaces(line)?;
    let first = rest.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let len = rest.bytes().take_while(|b| *b == first as u8).count();
    if len < 3 || (first == '`' && rest[len..].contains('`')) {
        return None;
    }
    Some((first, len))
}

fn is_fence_close(line: &str, fence_char: char, min_len: usize) -> bool {
    let Some(rest) = strip_up_to_three_spaces(line) else {
        return false;
    };
    let len = rest.bytes().take_while(|b| *b == fence_char as u8).count();
    len >= min_len && rest[len..].trim().is_empty()
}

fn closing_backticks(bytes: &[u8], from: usize, run: usize) -> Option<usize> {
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let len = bytes[i..].iter().take_while(|b| **b == b'`').count();
            if len == run {
                return Some(i + len);
            }
            i += len;
        } else {
            i += 1;
        }
    }
    None
}

/// Scans non-image Markdown links `[label](target)` on a single line, skipping escapes and
/// inline code spans. Supports balanced parentheses inside `target`.
fn scan_links_in_line(line: &str) -> Vec<ParsedLink<'_>> {
    let bytes = line.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'`' => {
                let run = bytes[i..].iter().take_while(|b| **b == b'`').count();
                i = closing_backticks(bytes, i + run, run).unwrap_or(i + run);
            }
            b'!' if bytes.get(i + 1) == Some(&b'[') => i += 2,
            b'[' => {
                let mut j = i + 1;
                let mut label_end = None;
                while j < bytes.len() {
                    match bytes[j] {
                        b'\\' => j += 2,
                        b']' => {
                            label_end = Some(j);
                            break;
                        }
                        _ => j += 1,
                    }
                }
                let Some(close_bracket) = label_end else {
                    break;
                };
                if bytes.get(close_bracket + 1) != Some(&b'(') {
                    i = close_bracket + 1;
                    continue;
                }
                let target_start = close_bracket + 2;
                let mut k = target_start;
                let mut depth = 0usize;
                let mut target_end = None;
                while k < bytes.len() {
                    match bytes[k] {
                        b'\\' => k += 2,
                        b'(' => {
                            depth += 1;
                            k += 1;
                        }
                        b')' if depth > 0 => {
                            depth -= 1;
                            k += 1;
                        }
                        b')' => {
                            target_end = Some(k);
                            break;
                        }
                        _ => k += 1,
                    }
                }
                let Some(close_paren) = target_end else {
                    break;
                };
                found.push(ParsedLink {
                    target_start,
                    target_end: close_paren,
                    target: &line[target_start..close_paren],
                });
                i = close_paren + 1;
            }
            _ => i += 1,
        }
    }
    found
}

#[cfg(test)]
#[path = "link_check_tests.rs"]
mod tests;
