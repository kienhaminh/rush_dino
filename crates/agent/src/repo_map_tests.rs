use std::path::Path;

use super::{find_symbol, map, MapOptions, MIN_BUDGET};
use crate::{repo_git::tests::run_git, repo_symbols::SymbolKind};

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// A small Rust and TypeScript project in a git repository with one commit.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, ".gitignore", "ignored/\n");
    write(
        root,
        "crates/core/src/lib.rs",
        "pub mod config;\n\npub fn start() {\n    config::load_config();\n}\n",
    );
    write(
        root,
        "crates/core/src/config.rs",
        "pub struct Config {\n    pub path: String,\n}\n\nimpl Config {\n    pub fn load_config() -> Self {\n        todo!()\n    }\n}\n\npub fn load_config() -> Config {\n    Config::load_config()\n}\n",
    );
    write(
        root,
        "crates/core/src/config_tests.rs",
        "#[test]\nfn loads() {\n    super::load_config();\n}\n",
    );
    write(
        root,
        "web/src/billing/invoice.ts",
        "export function renderInvoice(total: number): string {\n  return `${total}`;\n}\n",
    );
    write(
        root,
        "web/src/index.ts",
        "import { renderInvoice } from \"./billing/invoice\";\nrenderInvoice(3);\n",
    );
    write(root, "ignored/big.rs", "pub fn load_config() {}\n");
    write(root, "docs/notes.md", "load_config is documented here\n");
    run_git(root, &["init", "-q"]);
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "init"]);
    dir
}

#[test]
fn the_map_lists_folders_and_ranked_files_with_their_symbols() {
    let dir = project();
    let repo_map = map(dir.path(), &MapOptions::default()).unwrap();
    assert!(repo_map.git);
    assert_eq!(repo_map.total_files, 7);
    assert_eq!(repo_map.files_omitted, 0);
    let paths: Vec<&str> = repo_map.files.iter().map(|f| f.path.as_str()).collect();
    assert!(!paths.iter().any(|p| p.starts_with("ignored/")));
    // Entry points before other sources; tests and non-code last.
    let position = |path: &str| paths.iter().position(|p| *p == path).unwrap();
    assert!(position("crates/core/src/lib.rs") < position("crates/core/src/config.rs"));
    assert!(position("crates/core/src/config.rs") < position("crates/core/src/config_tests.rs"));
    assert!(position("web/src/index.ts") < position("docs/notes.md"));

    let config = &repo_map.files[position("crates/core/src/config.rs")];
    let symbols: Vec<(usize, SymbolKind, &str)> = config
        .symbols
        .iter()
        .map(|s| (s.line, s.kind, s.name.as_str()))
        .collect();
    assert_eq!(
        symbols,
        [
            (1, SymbolKind::Struct, "Config"),
            (5, SymbolKind::Impl, "Config"),
            (6, SymbolKind::Method, "load_config"),
            (11, SymbolKind::Function, "load_config"),
        ]
    );

    let folders: Vec<(&str, usize)> = repo_map
        .folders
        .iter()
        .map(|f| (f.path.as_str(), f.files))
        .collect();
    assert!(folders.contains(&("crates/", 3)));
    assert!(folders.contains(&("web/src/", 2)));

    let text = repo_map.render();
    assert!(text.contains("crates/core/src/config.rs\n  1: pub struct Config\n  5: impl Config\n    6: pub fn load_config() -> Self\n"), "{text}");
    assert!(text.contains("web/src/billing/invoice.ts\n  1: export function renderInvoice(total: number): string\n"), "{text}");
}

#[test]
fn a_query_ranks_matching_paths_and_symbols_first() {
    let dir = project();
    let options = MapOptions {
        query: Some("invoice".into()),
        budget: None,
    };
    let repo_map = map(dir.path(), &options).unwrap();
    assert_eq!(repo_map.files[0].path, "web/src/billing/invoice.ts");
    // The importer mentions it but defines nothing by that name: next, not first.
    assert_eq!(repo_map.files[1].path, "web/src/index.ts");
}

#[test]
fn changed_files_rank_above_untouched_ones() {
    let dir = project();
    let root = dir.path();
    // Recent commits: a newer commit touching only the invoice.
    write(
        root,
        "web/src/billing/invoice.ts",
        "export function renderInvoice() {}\n",
    );
    run_git(root, &["commit", "-q", "-am", "touch invoice"]);
    write(root, "docs/notes.md", "changed\n");
    let repo_map = map(root, &MapOptions::default()).unwrap();
    let paths: Vec<&str> = repo_map.files.iter().map(|f| f.path.as_str()).collect();
    // A dirty Markdown file beats untouched code despite its penalty.
    let position = |path: &str| paths.iter().position(|p| *p == path).unwrap();
    assert!(position("docs/notes.md") < position("crates/core/src/config.rs"));
}

#[test]
fn a_tight_budget_trims_files_and_symbols_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for i in 0..60 {
        let body: String = (0..30)
            .map(|j| format!("pub fn function_{i}_{j}() {{}}\n"))
            .collect();
        write(root, &format!("src/module_{i:02}.rs"), &body);
    }
    let repo_map = map(
        root,
        &MapOptions {
            query: None,
            budget: Some(MIN_BUDGET),
        },
    )
    .unwrap();
    assert!(!repo_map.git);
    assert_eq!(repo_map.budget, MIN_BUDGET);
    assert!(
        repo_map.used <= MIN_BUDGET,
        "{} > {MIN_BUDGET}",
        repo_map.used
    );
    assert!(repo_map.files_omitted > 0);
    assert!(repo_map.files.iter().any(|f| f.symbols_omitted > 0));
    let text = repo_map.render();
    assert!(text.contains("more files not shown"), "{text}");
    // The rendered text stays near the estimate.
    assert!(text.len() / 4 <= MIN_BUDGET + 60, "{}", text.len());

    let huge = map(
        root,
        &MapOptions {
            query: None,
            budget: Some(usize::MAX),
        },
    )
    .unwrap();
    assert_eq!(huge.budget, super::MAX_BUDGET);
    assert_eq!(huge.files_omitted, 0);
    // The per-file cap still holds.
    assert!(huge.files.iter().all(|f| f.symbols.len() <= 40));
}

#[test]
fn symbol_lookup_separates_definitions_from_references() {
    let dir = project();
    let found = find_symbol(dir.path(), "load_config", true).unwrap();
    let definitions: Vec<(&str, usize, Option<SymbolKind>)> = found
        .definitions
        .iter()
        .map(|hit| (hit.path.as_str(), hit.line, hit.kind))
        .collect();
    assert_eq!(
        definitions,
        [
            ("crates/core/src/config.rs", 6, Some(SymbolKind::Method)),
            ("crates/core/src/config.rs", 11, Some(SymbolKind::Function)),
        ]
    );
    let references: Vec<(&str, usize)> = found
        .references
        .iter()
        .map(|hit| (hit.path.as_str(), hit.line))
        .collect();
    // Whole words only, code before tests, no ignored files, definitions excluded.
    assert_eq!(
        references,
        [
            ("crates/core/src/config.rs", 12),
            ("crates/core/src/lib.rs", 4),
            ("docs/notes.md", 1),
            ("crates/core/src/config_tests.rs", 3),
        ]
    );
    assert_eq!(found.references_total, 4);
    assert_eq!(found.references[0].text, "Config::load_config()");

    let qualified = find_symbol(dir.path(), "Config::load_config", false).unwrap();
    assert_eq!(qualified.definitions.len(), 1);
    assert_eq!(qualified.definitions[0].line, 6);
    assert!(qualified.references.is_empty());

    let missing = find_symbol(dir.path(), "load", true).unwrap();
    assert!(missing.definitions.is_empty());
    assert_eq!(missing.references_total, 0, "{:?}", missing.references);
    assert!(missing.render().contains("No definition of `load`"));

    let error = find_symbol(dir.path(), "load config", false)
        .unwrap_err()
        .to_string();
    assert!(error.contains("is not a symbol name"), "{error}");
}
