//! A budgeted outline of a folder's code and a symbol's definitions and references, so an
//! agent finds where to edit without reading many files (ADR 0059).
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write as _,
    path::{Path, PathBuf},
};

use serde::Serialize;

use rushdino_common::{AppError, Result};

use crate::{
    repo_files::{self, RepoFiles},
    repo_git,
    repo_symbols::{self, Language, Symbol, SymbolKind},
};

/// Tokens a map spends when no budget is given.
pub const DEFAULT_BUDGET: usize = 2_000;
pub const MIN_BUDGET: usize = 200;
pub const MAX_BUDGET: usize = 32_000;
/// Symbols listed per file; the rest are counted.
const MAX_SYMBOLS_PER_FILE: usize = 40;
/// The folder summary takes at most `budget / FOLDER_SHARE` tokens.
const FOLDER_SHARE: usize = 5;
/// Folder depth the summary goes down to.
const FOLDER_DEPTH: usize = 3;
/// Bytes read when looking for a symbol; files past it are not scanned.
const MAX_SCAN_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_DEFINITIONS: usize = 50;
pub const MAX_REFERENCES: usize = 200;
/// Characters of a reference's line kept as context.
const MAX_CONTEXT: usize = 200;

#[derive(Debug, Clone, Default)]
pub struct MapOptions {
    /// Words that rank matching paths and symbols first.
    pub query: Option<String>,
    /// Tokens to spend, clamped to [`MIN_BUDGET`]..=[`MAX_BUDGET`]; [`DEFAULT_BUDGET`] if unset.
    pub budget: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapFolder {
    /// Relative, ending in `/`.
    pub path: String,
    /// Files anywhere under it.
    pub files: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapFile {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    pub symbols: Vec<Symbol>,
    /// Symbols the budget or the per-file cap left out.
    pub symbols_omitted: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoMap {
    pub root: PathBuf,
    /// Listed through git (honoring `.gitignore`), or by walking the folder.
    pub git: bool,
    pub total_files: usize,
    /// The folder held more files than are listed.
    pub listing_truncated: bool,
    pub budget: usize,
    /// Estimated tokens of the rendered map (4 characters per token).
    pub used: usize,
    pub folders: Vec<MapFolder>,
    pub folders_omitted: usize,
    /// Most relevant first.
    pub files: Vec<MapFile>,
    pub files_omitted: usize,
}

fn tokens(text: &str) -> usize {
    text.len().div_ceil(4)
}

/// Outlines `dir` within a token budget: a folder summary with file counts, then files in
/// order of relevance (matching the query, changed in the working tree or recent commits,
/// entry points, shallow, not tests), each with its top-level symbols.
pub fn map(dir: &Path, options: &MapOptions) -> Result<RepoMap> {
    let listing = repo_files::list(dir)?;
    let budget = options
        .budget
        .unwrap_or(DEFAULT_BUDGET)
        .clamp(MIN_BUDGET, MAX_BUDGET);
    let terms = query_terms(options.query.as_deref());
    let activity = if listing.git {
        repo_git::activity(&listing.root)
    } else {
        None
    };

    let mut header = String::new();
    render_header(&mut header, &listing);
    let mut used = tokens(&header);

    let (folders, folders_omitted) = folder_summary(&listing.files, budget / FOLDER_SHARE);
    used += folders
        .iter()
        .map(|folder| tokens(&render_folder(folder)))
        .sum::<usize>();

    let mut ranked: Vec<(i64, &str, Option<Vec<Symbol>>)> = listing
        .files
        .iter()
        .map(|path| {
            let mut symbols = None;
            let mut score = base_score(path, activity.as_ref());
            if !terms.is_empty() {
                let lower = path.to_lowercase();
                score += 100 * terms.iter().filter(|t| lower.contains(t.as_str())).count() as i64;
                if let Some(language) = Language::of(Path::new(path)) {
                    if let Some(found) = symbols_matching(&listing.root, path, language, &terms) {
                        score += 60 * found.1 as i64;
                        symbols = Some(found.0);
                    }
                }
            }
            (score, path.as_str(), symbols)
        })
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));

    let mut files = Vec::new();
    let mut files_omitted = 0;
    for (_, path, symbols) in ranked {
        let path_cost = tokens(path) + 1;
        if used + path_cost > budget {
            files_omitted += 1;
            continue;
        }
        let language = Language::of(Path::new(path));
        let mut symbols = match (symbols, language) {
            (Some(symbols), _) => symbols,
            (None, Some(language)) => repo_files::read_text(&listing.root.join(path))
                .map(|text| repo_symbols::extract(language, &text))
                .unwrap_or_default(),
            (None, None) => Vec::new(),
        };
        prioritise_matches(&mut symbols, &terms);
        used += path_cost;
        let mut kept = Vec::new();
        let mut omitted = 0;
        for symbol in symbols {
            let cost = tokens(&render_symbol(&symbol)) + 1;
            if kept.len() >= MAX_SYMBOLS_PER_FILE || used + cost > budget {
                omitted += 1;
                continue;
            }
            used += cost;
            kept.push(symbol);
        }
        kept.sort_by_key(|symbol| symbol.line);
        files.push(MapFile {
            path: path.to_owned(),
            language,
            symbols: kept,
            symbols_omitted: omitted,
        });
    }

    Ok(RepoMap {
        root: listing.root,
        git: listing.git,
        total_files: listing.files.len(),
        listing_truncated: listing.truncated,
        budget,
        used,
        folders,
        folders_omitted,
        files,
        files_omitted,
    })
}

fn query_terms(query: Option<&str>) -> Vec<String> {
    let mut terms: Vec<String> = query
        .unwrap_or_default()
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|term| term.chars().count() >= 2)
        .map(str::to_lowercase)
        .collect();
    terms.dedup();
    terms
}

const ENTRY_POINTS: &[&str] = &[
    "main.rs",
    "lib.rs",
    "mod.rs",
    "main.go",
    "main.py",
    "__main__.py",
    "app.py",
    "index.ts",
    "index.tsx",
    "index.js",
    "main.ts",
    "main.tsx",
    "app.ts",
    "app.tsx",
    "server.ts",
    "server.js",
    "README.md",
    "Cargo.toml",
    "package.json",
    "go.mod",
    "pyproject.toml",
];

pub(crate) fn is_test_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.split('/').any(|part| {
        matches!(
            part,
            "tests" | "test" | "__tests__" | "testdata" | "fixtures"
        )
    }) || name.ends_with("_tests.rs")
        || name.ends_with("_test.go")
        || name.ends_with("_test.py")
        || name.starts_with("test_")
        || [".test.", ".spec."]
            .iter()
            .any(|infix| name.contains(infix))
}

fn base_score(path: &str, activity: Option<&repo_git::Activity>) -> i64 {
    let mut score = 0;
    if let Some(activity) = activity {
        if activity.dirty.contains(path) {
            score += 40;
        }
        if activity.recent.contains(path) {
            score += 20;
        }
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    if ENTRY_POINTS.contains(&name) {
        score += 15;
    }
    if Language::of(Path::new(path)).is_some() {
        score += 5;
    } else {
        score -= 20;
    }
    if is_test_file(path) {
        score -= 30;
    }
    score - 5 * path.matches('/').count() as i64
}

/// The file's symbols and how many query terms its symbol names contain, when the file
/// mentions any term at all.
fn symbols_matching(
    root: &Path,
    path: &str,
    language: Language,
    terms: &[String],
) -> Option<(Vec<Symbol>, usize)> {
    let text = repo_files::read_text(&root.join(path))?;
    let lower = text.to_lowercase();
    if !terms.iter().any(|term| lower.contains(term.as_str())) {
        return None;
    }
    let symbols = repo_symbols::extract(language, &text);
    let names: Vec<String> = symbols.iter().map(|s| s.name.to_lowercase()).collect();
    let hits = terms
        .iter()
        .filter(|term| names.iter().any(|name| name.contains(term.as_str())))
        .count();
    Some((symbols, hits))
}

/// Puts symbols whose names match the query first, so a tight budget keeps them.
fn prioritise_matches(symbols: &mut [Symbol], terms: &[String]) {
    if terms.is_empty() {
        return;
    }
    symbols.sort_by_key(|symbol| {
        let name = symbol.name.to_lowercase();
        (
            !terms.iter().any(|term| name.contains(term.as_str())),
            symbol.line,
        )
    });
}

/// Folders down to [`FOLDER_DEPTH`] with their file counts, shallow and large ones first
/// while `budget` lasts, returned in path order.
fn folder_summary(files: &[String], budget: usize) -> (Vec<MapFolder>, usize) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for path in files {
        let parts: Vec<&str> = path.split('/').collect();
        for depth in 1..parts.len().min(FOLDER_DEPTH + 1) {
            *counts
                .entry(format!("{}/", parts[..depth].join("/")))
                .or_default() += 1;
        }
    }
    let mut candidates: Vec<MapFolder> = counts
        .into_iter()
        .map(|(path, files)| MapFolder { path, files })
        .collect();
    candidates.sort_by(|a, b| {
        let depth = |folder: &MapFolder| folder.path.matches('/').count();
        depth(a)
            .cmp(&depth(b))
            .then(b.files.cmp(&a.files))
            .then(a.path.cmp(&b.path))
    });
    let mut used = 0;
    let mut kept = Vec::new();
    let mut omitted = 0;
    let mut kept_paths = HashSet::new();
    for folder in candidates {
        let parent_kept = match folder.path.trim_end_matches('/').rsplit_once('/') {
            Some((parent, _)) => kept_paths.contains(&format!("{parent}/")),
            None => true,
        };
        let cost = tokens(&render_folder(&folder));
        if !parent_kept || used + cost > budget {
            omitted += 1;
            continue;
        }
        used += cost;
        kept_paths.insert(folder.path.clone());
        kept.push(folder);
    }
    kept.sort_by(|a, b| a.path.cmp(&b.path));
    (kept, omitted)
}

fn render_header(out: &mut String, listing: &RepoFiles) {
    let _ = writeln!(
        out,
        "Repo map of {} ({} files{}, {})",
        listing.root.display(),
        listing.files.len(),
        if listing.truncated { "+" } else { "" },
        if listing.git {
            "git, .gitignore honored"
        } else {
            "not a git repository"
        }
    );
}

fn render_folder(folder: &MapFolder) -> String {
    let depth = folder.path.matches('/').count().saturating_sub(1);
    format!("{}{} ({})\n", "  ".repeat(depth), folder.path, folder.files)
}

fn render_symbol(symbol: &Symbol) -> String {
    let indent = if symbol.parent.is_some() {
        "    "
    } else {
        "  "
    };
    format!("{indent}{}: {}\n", symbol.line, symbol.signature)
}

impl RepoMap {
    /// The map as text: header, folders, then files with their symbols.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Repo map of {} ({} files{}, {}; ~{} of {} tokens)",
            self.root.display(),
            self.total_files,
            if self.listing_truncated { "+" } else { "" },
            if self.git {
                "git, .gitignore honored"
            } else {
                "not a git repository"
            },
            self.used,
            self.budget
        );
        if !self.folders.is_empty() {
            out.push_str("\nFolders (files):\n");
            for folder in &self.folders {
                out.push_str(&render_folder(folder));
            }
            if self.folders_omitted > 0 {
                let _ = writeln!(out, "… {} deeper folders not shown", self.folders_omitted);
            }
        }
        out.push_str("\nFiles (most relevant first; line: signature):\n");
        for file in &self.files {
            let _ = writeln!(out, "{}", file.path);
            for symbol in &file.symbols {
                out.push_str(&render_symbol(symbol));
            }
            if file.symbols_omitted > 0 {
                let _ = writeln!(out, "  … {} more symbols", file.symbols_omitted);
            }
        }
        if self.files_omitted > 0 {
            let _ = writeln!(
                out,
                "… {} more files not shown; narrow with --query or a deeper --dir, or raise --budget",
                self.files_omitted
            );
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolHit {
    pub path: String,
    /// 1-based.
    pub line: usize,
    /// The definition's kind; `None` for a reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<SymbolKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The line, trimmed and cut to 200 characters.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolSearch {
    pub root: PathBuf,
    pub name: String,
    /// At most [`MAX_DEFINITIONS`].
    pub definitions: Vec<SymbolHit>,
    /// Empty unless references were asked for; at most [`MAX_REFERENCES`].
    pub references: Vec<SymbolHit>,
    pub references_total: usize,
    pub files_scanned: usize,
    /// Files were left unscanned (byte bound) or hits were cut.
    pub truncated: bool,
}

/// Where `name` is defined under `dir` (by the same extraction as the repo map), and with
/// `references` every other whole-word use in readable text files. `Type::method` or
/// `Type.method` narrows definitions to that parent.
pub fn find_symbol(dir: &Path, name: &str, references: bool) -> Result<SymbolSearch> {
    let (parent, leaf) = split_qualified(name)?;
    let listing = repo_files::list(dir)?;
    let mut search = SymbolSearch {
        root: listing.root.clone(),
        name: name.to_owned(),
        definitions: Vec::new(),
        references: Vec::new(),
        references_total: 0,
        files_scanned: 0,
        truncated: listing.truncated,
    };
    let mut scanned_bytes = 0u64;
    for path in &listing.files {
        let language = Language::of(Path::new(path));
        if language.is_none() && !references {
            continue;
        }
        let full = listing.root.join(path);
        let Some(text) = repo_files::read_text(&full) else {
            continue;
        };
        scanned_bytes += text.len() as u64;
        if scanned_bytes > MAX_SCAN_BYTES {
            search.truncated = true;
            break;
        }
        search.files_scanned += 1;
        if !text.contains(leaf) {
            continue;
        }
        let mut definition_lines = HashSet::new();
        if let Some(language) = language {
            for symbol in repo_symbols::extract(language, &text) {
                if symbol.name != leaf || !parent_matches(parent, symbol.parent.as_deref()) {
                    continue;
                }
                definition_lines.insert(symbol.line);
                if search.definitions.len() >= MAX_DEFINITIONS {
                    search.truncated = true;
                    continue;
                }
                search.definitions.push(SymbolHit {
                    path: path.clone(),
                    line: symbol.line,
                    kind: Some(symbol.kind),
                    parent: symbol.parent,
                    text: symbol.signature,
                });
            }
        }
        if !references {
            continue;
        }
        for (index, line) in text.lines().enumerate() {
            if definition_lines.contains(&(index + 1)) || !contains_word(line, leaf) {
                continue;
            }
            search.references_total += 1;
            if search.references.len() >= MAX_REFERENCES {
                search.truncated = true;
                continue;
            }
            search.references.push(SymbolHit {
                path: path.clone(),
                line: index + 1,
                kind: None,
                parent: None,
                text: context(line),
            });
        }
    }
    // Code before tests, then path order, for both lists.
    let order = |hit: &SymbolHit| (is_test_file(&hit.path), hit.path.clone(), hit.line);
    search.definitions.sort_by_key(order);
    search.references.sort_by_key(order);
    Ok(search)
}

fn split_qualified(name: &str) -> Result<(Option<&str>, &str)> {
    let name = name.trim();
    let (parent, leaf) = match name.rsplit_once("::").or_else(|| name.rsplit_once('.')) {
        Some((parent, leaf)) => (Some(parent.rsplit("::").next().unwrap_or(parent)), leaf),
        None => (None, name),
    };
    let valid = |word: &str| {
        let mut chars = word.chars();
        chars
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
            && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
    };
    if !valid(leaf) || parent.is_some_and(|parent| !valid(parent)) {
        return Err(AppError::Validation(format!(
            "`{name}` is not a symbol name; give an identifier such as `parse_config` or `Config::load`"
        )));
    }
    Ok((parent, leaf))
}

/// A method's parent matches `Type` when it is `Type`, `Type<T>` or `Trait for Type`.
fn parent_matches(wanted: Option<&str>, parent: Option<&str>) -> bool {
    let Some(wanted) = wanted else {
        return true;
    };
    let Some(parent) = parent else {
        return false;
    };
    let target = parent.rsplit(" for ").next().unwrap_or(parent);
    let base = target.split('<').next().unwrap_or(target).trim();
    base == wanted || base.rsplit("::").next() == Some(wanted)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn contains_word(line: &str, word: &str) -> bool {
    let mut start = 0;
    while let Some(offset) = line[start..].find(word) {
        let at = start + offset;
        let end = at + word.len();
        let before = line[..at].chars().next_back();
        let after = line[end..].chars().next();
        if !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char) {
            return true;
        }
        start = end;
    }
    false
}

fn context(line: &str) -> String {
    let line = line.trim();
    if line.chars().count() <= MAX_CONTEXT {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(MAX_CONTEXT - 1).collect();
    cut.push('…');
    cut
}

impl SymbolSearch {
    pub fn render(&self) -> String {
        let mut out = String::new();
        if self.definitions.is_empty() {
            let _ = writeln!(
                out,
                "No definition of `{}` found under {} ({} files scanned)",
                self.name,
                self.root.display(),
                self.files_scanned
            );
        } else {
            let _ = writeln!(out, "Definitions of `{}`:", self.name);
            for hit in &self.definitions {
                let kind = hit.kind.map_or("", kind_label);
                let _ = writeln!(out, "  {}:{}  {kind}  {}", hit.path, hit.line, hit.text);
            }
        }
        if self.references_total > 0 || !self.references.is_empty() {
            let _ = writeln!(
                out,
                "References ({} of {}):",
                self.references.len(),
                self.references_total
            );
            for hit in &self.references {
                let _ = writeln!(out, "  {}:{}  {}", hit.path, hit.line, hit.text);
            }
        }
        if self.truncated {
            out.push_str("(results were cut; narrow with --dir)\n");
        }
        out
    }
}

fn kind_label(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Function => "fn",
        SymbolKind::Method => "method",
        SymbolKind::Struct => "struct",
        SymbolKind::Enum => "enum",
        SymbolKind::Union => "union",
        SymbolKind::Trait => "trait",
        SymbolKind::Interface => "interface",
        SymbolKind::Protocol => "protocol",
        SymbolKind::Class => "class",
        SymbolKind::Extension => "extension",
        SymbolKind::Impl => "impl",
        SymbolKind::Type => "type",
        SymbolKind::Module => "mod",
        SymbolKind::Const => "const",
        SymbolKind::Macro => "macro",
    }
}

#[cfg(test)]
#[path = "repo_map_tests.rs"]
mod tests;
