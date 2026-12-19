use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use regex::Regex;

use crate::types::{
    anchor_area_id, anchor_file_id, anchor_pr_id, anchor_subject_id, anchor_sym_id,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnchorKind {
    File,
    Pr,
    Symbol,
    Subject,
    Area,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedAnchor {
    pub id: String,
    pub kind: AnchorKind,
    pub label: String,
}

#[derive(Debug, Clone, Default)]
pub struct DictionaryTerms {
    pub subjects: Vec<String>,
    pub areas: Vec<String>,
    pub missions: Vec<String>,
    pub bot_slugs: Vec<String>,
}

#[derive(Debug, Clone)]
struct DictEntry {
    canonical_id: String,
    kind: AnchorKind,
    label: String,
}

pub struct AnchorExtractor {
    default_repo: Option<String>,
    ac: Option<AhoCorasick>,
    dict_entries: Vec<DictEntry>,
}

const KNOWN_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "sql", "toml", "md", "json", "yaml", "yml", "sh",
    "py", "css", "scss", "html", "lock",
];

const WORKSPACE_PREFIXES: &[&str] = &[
    "crates/",
    "landing/",
    "scripts/",
    "evals/",
    "docs/",
    ".scratch/",
    "deploy/",
    "assets/",
];

const SYMBOL_STOPWORDS: &[&str] = &[
    "true", "false", "none", "some", "null", "nil", "string", "str", "result", "option", "error",
    "value", "vec", "sql", "json", "toml", "yaml", "todo", "done", "id", "name", "text", "body",
    "data", "info", "item", "list", "main", "test", "self", "type", "kind", "user", "team",
    "status", "state", "ok", "err",
];

const EXTERNAL_PATH_PREFIXES: &[&str] = &[
    "/rustc/",
    "/usr/",
    "/opt/",
    "/system/",
    "/library/",
    "node_modules/",
    "target/",
];

fn file_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?x)
            (?:^|[\s`"'(\[<,;])
            (
                (?:\./)?
                (?:[A-Za-z0-9_.\-]+/)*
                [A-Za-z0-9_.\-]+
                \.[A-Za-z0-9]{1,8}
                (?::\d+(?::\d+)?)?
                (?:\#L\d+(?:-L\d+)?)?
            )
            "#,
        )
        .expect("valid file anchor regex")
    })
}

fn github_pr_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"https?://github\.com/([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+)/(pull|issues)/(\d+)(?:[^\s)\]>]*)?",
        )
        .expect("valid github pr regex")
    })
}

fn short_pr_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:pr|pull\s+request)\s*#(\d+)\b").expect("valid short pr regex")
    })
}

fn backtick_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"`([^`\n]{2,80})`").expect("valid backtick symbol regex"))
}

fn version_or_date_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:v?\d+(?:\.\d+)+|\d{4}/\d{1,2}/\d{1,2}|http/\d+(?:\.\d+)?)$")
            .expect("valid trap regex")
    })
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn has_word_boundaries(haystack: &[u8], start: usize, end: usize) -> bool {
    let left_ok = start == 0 || !is_word_byte(haystack[start - 1]);
    let right_ok = end >= haystack.len() || !is_word_byte(haystack[end]);
    left_ok && right_ok
}

fn is_camel_case_multi_hump(s: &str) -> bool {
    let mut uppers = 0usize;
    let mut has_lower = false;
    for ch in s.chars() {
        if ch.is_ascii_uppercase() {
            uppers += 1;
        } else if ch.is_ascii_lowercase() {
            has_lower = true;
        } else if !ch.is_ascii_digit() {
            return false;
        }
    }
    uppers >= 2 && has_lower
}

pub fn normalize_file_path(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | ',' | ';' | ')' | ']' | '>'));
    if trimmed.is_empty() || trimmed.contains("://") || version_or_date_regex().is_match(trimmed) {
        return None;
    }

    let mut path = trimmed.replace('\\', "/");
    while let Some(stripped) = path.strip_prefix("./") {
        path = stripped.to_owned();
    }
    // Strip trailing `#L10-L20` or `:10:4`
    if let Some((before_frag, frag)) = path.split_once('#') {
        if frag.starts_with('L') && frag[1..].chars().any(|c| c.is_ascii_digit()) {
            path = before_frag.to_owned();
        }
    }
    while let Some((before_colon, tail)) = path.rsplit_once(':') {
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
            path = before_colon.to_owned();
        } else {
            break;
        }
    }

    let lower = path.to_ascii_lowercase();
    if EXTERNAL_PATH_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix) || lower.contains(prefix))
    {
        return None;
    }
    if path.starts_with('/') {
        return None;
    }

    let (_, ext) = path.rsplit_once('.')?;
    let ext_lower = ext.to_ascii_lowercase();
    if !KNOWN_EXTENSIONS.contains(&ext_lower.as_str()) {
        return None;
    }

    let has_slash = path.contains('/');
    let known_root_file = matches!(
        lower.as_str(),
        "cargo.toml" | "cargo.lock" | "agents.md" | "readme.md" | "design_rules.md"
    );
    let has_workspace_prefix = WORKSPACE_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix));

    if !(has_slash || known_root_file || has_workspace_prefix) {
        return None;
    }

    // Preserve segment casing while normalizing extension to lowercase.
    let stem_len = path.len() - ext.len();
    let canonical = format!("{}{}", &path[..stem_len], ext_lower);
    Some(canonical)
}

fn sanitize_text(text: &str, excluded_quotes: &[String]) -> String {
    let mut cleaned = text.to_owned();
    for quote in excluded_quotes {
        let q = quote.trim();
        if !q.is_empty() {
            cleaned = cleaned.replace(q, " ");
        }
    }
    let mut kept_lines = Vec::new();
    for line in cleaned.lines() {
        let trimmed = line.trim();
        if trimmed.contains("/rustc/")
            || trimmed.contains("tokio::runtime::")
            || trimmed.contains("sqlx_core::")
        {
            continue;
        }
        kept_lines.push(line);
    }
    kept_lines.join("\n")
}

fn slugify(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

impl Default for AnchorExtractor {
    fn default() -> Self {
        Self::new(None, DictionaryTerms::default())
    }
}

impl AnchorExtractor {
    pub fn new(default_repo: Option<String>, terms: DictionaryTerms) -> Self {
        let mut patterns = Vec::new();
        let mut entries = Vec::new();
        let mut seen_patterns = BTreeSet::new();

        let mut push_term = |raw: String, kind: AnchorKind| {
            let trimmed = raw.trim();
            if trimmed.len() < 3 {
                return;
            }
            let lower = trimmed.to_ascii_lowercase();
            if SYMBOL_STOPWORDS.contains(&lower.as_str()) {
                return;
            }
            let slug = slugify(trimmed);
            if slug.len() < 3 {
                return;
            }
            if !seen_patterns.insert(lower) {
                return;
            }
            let canonical_id = match kind {
                AnchorKind::Subject => anchor_subject_id(&slug),
                AnchorKind::Area => anchor_area_id(&slug),
                _ => anchor_subject_id(&slug),
            };
            patterns.push(trimmed.to_owned());
            entries.push(DictEntry {
                canonical_id,
                kind,
                label: trimmed.to_owned(),
            });
        };

        for s in terms.subjects {
            push_term(s, AnchorKind::Subject);
        }
        for a in terms.areas {
            push_term(a, AnchorKind::Area);
        }
        for m in terms.missions {
            push_term(m, AnchorKind::Subject);
        }
        // Only register bot slugs if explicitly long enough; bot nodes themselves are operational entities.
        for b in terms.bot_slugs {
            if b.trim().len() >= 4 {
                push_term(b, AnchorKind::Subject);
            }
        }

        let ac = if patterns.is_empty() {
            None
        } else {
            AhoCorasickBuilder::new()
                .ascii_case_insensitive(true)
                .match_kind(MatchKind::LeftmostLongest)
                .build(&patterns)
                .ok()
        };

        Self {
            default_repo: default_repo.map(|r| r.trim().to_ascii_lowercase()),
            ac,
            dict_entries: entries,
        }
    }

    pub fn extract(&self, text: &str, excluded_quotes: &[String]) -> Vec<ExtractedAnchor> {
        let sanitized = sanitize_text(text, excluded_quotes);
        if sanitized.trim().is_empty() {
            return Vec::new();
        }

        let mut found: BTreeMap<String, ExtractedAnchor> = BTreeMap::new();

        // 1. GitHub PR / Issue URLs
        for cap in github_pr_regex().captures_iter(&sanitized) {
            let org = cap[1].to_ascii_lowercase();
            let repo = cap[2].to_ascii_lowercase();
            let kind_seg = &cap[3];
            let num = &cap[4];
            let canonical_pr = if kind_seg == "pull" {
                format!("{org}/{repo}#{num}")
            } else {
                format!("{org}/{repo}#issue-{num}")
            };
            let id = anchor_pr_id(&canonical_pr);
            found.entry(id.clone()).or_insert(ExtractedAnchor {
                id,
                kind: AnchorKind::Pr,
                label: format!("PR #{num}"),
            });
        }

        // 2. Short `PR #42` when default_repo is configured
        if let Some(default_repo) = self.default_repo.as_deref() {
            for cap in short_pr_regex().captures_iter(&sanitized) {
                let num = &cap[1];
                let canonical_pr = format!("{default_repo}#{num}");
                let id = anchor_pr_id(&canonical_pr);
                found.entry(id.clone()).or_insert(ExtractedAnchor {
                    id,
                    kind: AnchorKind::Pr,
                    label: format!("PR #{num}"),
                });
            }
        }

        // 3. Backtick symbols (and file paths inside backticks)
        for cap in backtick_regex().captures_iter(&sanitized) {
            let inner = cap[1].trim();
            if let Some(path) = normalize_file_path(inner) {
                let id = anchor_file_id(&path);
                found.entry(id.clone()).or_insert(ExtractedAnchor {
                    id,
                    kind: AnchorKind::File,
                    label: path,
                });
                continue;
            }
            if is_valid_backtick_symbol(inner) {
                let id = anchor_sym_id(inner);
                found.entry(id.clone()).or_insert(ExtractedAnchor {
                    id,
                    kind: AnchorKind::Symbol,
                    label: inner.to_owned(),
                });
            }
        }

        // 4. Bare file paths in prose
        for cap in file_regex().captures_iter(&sanitized) {
            if let Some(path) = normalize_file_path(&cap[1]) {
                let id = anchor_file_id(&path);
                found.entry(id.clone()).or_insert(ExtractedAnchor {
                    id,
                    kind: AnchorKind::File,
                    label: path,
                });
            }
        }

        // 5. Controlled dictionary terms via Aho-Corasick
        if let Some(ac) = &self.ac {
            let bytes = sanitized.as_bytes();
            for mat in ac.find_iter(&sanitized) {
                if !has_word_boundaries(bytes, mat.start(), mat.end()) {
                    continue;
                }
                let entry = &self.dict_entries[mat.pattern().as_usize()];
                found
                    .entry(entry.canonical_id.clone())
                    .or_insert_with(|| ExtractedAnchor {
                        id: entry.canonical_id.clone(),
                        kind: entry.kind,
                        label: entry.label.clone(),
                    });
            }
        }

        found.into_values().collect()
    }
}

fn is_valid_backtick_symbol(raw: &str) -> bool {
    if raw.len() < 4 || raw.contains(' ') || raw.contains('/') || raw.contains('\\') {
        return false;
    }
    if version_or_date_regex().is_match(raw) {
        return false;
    }
    let lower = raw.to_ascii_lowercase();
    if SYMBOL_STOPWORDS.contains(&lower.as_str()) {
        return false;
    }
    if !raw
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '.' | '-'))
    {
        return false;
    }
    if raw.contains("::") && !raw.starts_with("tokio::") && !raw.starts_with("std::") {
        return true;
    }
    if raw.contains('_') && raw.chars().any(|c| c.is_ascii_alphabetic()) {
        return true;
    }
    is_camel_case_multi_hump(raw)
}
