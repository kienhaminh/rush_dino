//! Native Rust architecture, migration, hygiene, and documentation-link invariants.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use pulldown_cmark::{Event, Parser, Tag};
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};

#[path = "repo_rules/api_contract.rs"]
mod api_contract;

const SKIP_DIRS: &[&str] = &[
    "target",
    "node_modules",
    ".git",
    "dist",
    ".scratch",
    ".rushdino",
    ".impeccable",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/common has repo root ancestor")
        .to_path_buf()
}

fn rel_posix(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn collect_files(dir: &Path, suffix: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !SKIP_DIRS.contains(&name) {
                collect_files(&path, suffix, out);
            }
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(suffix))
        {
            out.push(path);
        }
    }
}

fn tracked_files(root: &Path) -> Option<HashSet<String>> {
    if !root.join(".git").exists() {
        return None;
    }
    let out = Command::new("git")
        .args(["ls-files"])
        .current_dir(root)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Some(
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
    )
}

fn dep_enables_test_support(val: &toml::Value) -> bool {
    match val {
        toml::Value::String(s) => s.contains("test-support"),
        toml::Value::Table(tbl) => tbl
            .get("features")
            .and_then(toml::Value::as_array)
            .is_some_and(|arr| {
                arr.iter()
                    .any(|v| v.as_str().is_some_and(|s| s == "test-support"))
            }),
        _ => false,
    }
}

fn check_crate_dependencies(root: &Path, errors: &mut Vec<String>) {
    let crates_dir = root.join("crates");
    let Ok(entries) = fs::read_dir(&crates_dir) else {
        return;
    };
    let mut manifests: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path().join("Cargo.toml"))
        .filter(|p| p.exists())
        .collect();
    manifests.sort();

    for manifest in manifests {
        let rel = rel_posix(root, &manifest);
        let Ok(raw) = fs::read_to_string(&manifest) else {
            continue;
        };
        let Ok(doc) = raw.parse::<toml::Value>() else {
            errors.push(format!("{rel}: invalid Cargo.toml"));
            continue;
        };

        if let Some(deps) = doc.get("dependencies").and_then(toml::Value::as_table) {
            if rel == "crates/security/Cargo.toml" && deps.contains_key("rushdino-common") {
                errors.push(format!(
                    "{rel}: [dependencies] must not depend on rushdino-common"
                ));
            }
            if rel == "crates/providers/Cargo.toml" && deps.contains_key("rushdino-auth") {
                errors.push(format!(
                    "{rel}: [dependencies] must not depend on rushdino-auth"
                ));
            }
            for (dep_name, dep_val) in deps {
                if dep_enables_test_support(dep_val) {
                    errors.push(format!(
                        "{rel}: [dependencies] entry '{dep_name}' must not enable test-support"
                    ));
                }
            }
        }

        if let Some(default_feats) = doc
            .get("features")
            .and_then(toml::Value::as_table)
            .and_then(|f| f.get("default"))
            .and_then(toml::Value::as_array)
        {
            if default_feats
                .iter()
                .any(|v| v.as_str().is_some_and(|s| s.contains("test-support")))
            {
                errors.push(format!(
                    "{rel}: default features must not enable test-support"
                ));
            }
        }
    }
}

fn check_adapter_boundaries(root: &Path, errors: &mut Vec<String>) {
    let mut route_files = Vec::new();
    collect_files(
        &root.join("crates/server/src/routes"),
        ".rs",
        &mut route_files,
    );
    for path in route_files {
        let rel = rel_posix(root, &path);
        if rel.ends_with("_tests.rs") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap_or_default();
        if text.contains("sqlx::query") {
            errors.push(format!("{rel}: route adapter must not contain sqlx::query"));
        }
        let needle = "crate::routes::";
        let mut rest = text.as_str();
        while let Some(idx) = rest.find(needle) {
            let after = &rest[idx + needle.len()..];
            let mod_name: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !mod_name.is_empty()
                && after[mod_name.len()..].starts_with("::")
                && mod_name != "common"
            {
                errors.push(format!(
                    "{rel}: route adapter must not call crate::routes::{mod_name}"
                ));
            }
            rest = after;
        }
    }

    for dir in ["crates/agent/src/tools", "crates/server/src/agent_tools"] {
        let mut tool_files = Vec::new();
        collect_files(&root.join(dir), ".rs", &mut tool_files);
        for path in tool_files {
            let rel = rel_posix(root, &path);
            if rel.ends_with("_tests.rs") || rel.ends_with("/tests.rs") {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap_or_default();
            if text.contains("sqlx::query") {
                errors.push(format!(
                    "{rel}: bot tool adapter must not contain sqlx::query"
                ));
            }
        }
    }

    let mut cli_files = Vec::new();
    collect_files(&root.join("crates/cli/src/commands"), ".rs", &mut cli_files);
    for path in cli_files {
        let rel = rel_posix(root, &path);
        if rel.ends_with("_tests.rs") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap_or_default();
        if text.contains("sqlx::query") {
            errors.push(format!(
                "{rel}: CLI command adapter must not contain sqlx::query"
            ));
        }
    }
}

fn is_valid_migration_filename(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".sql") else {
        return false;
    };
    let Some((ts, desc)) = stem.split_once('_') else {
        return false;
    };
    ts.len() == 14
        && ts.bytes().all(|b| b.is_ascii_digit())
        && !desc.is_empty()
        && desc
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn has_bare_begin_query(text: &str) -> bool {
    for pattern in ["sqlx::query(", "sqlx::query_with("] {
        let mut rest = text;
        while let Some(idx) = rest.find(pattern) {
            let after = rest[idx + pattern.len()..].trim_start();
            if let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let inner = &after[1..];
                if let Some(end) = inner.find(quote) {
                    let sql = inner[..end].trim().to_ascii_uppercase();
                    if matches!(
                        sql.as_str(),
                        "BEGIN" | "BEGIN DEFERRED" | "BEGIN TRANSACTION"
                    ) {
                        return true;
                    }
                }
            }
            rest = &rest[idx + pattern.len()..];
        }
    }
    false
}

/// Migrations applied to databases before they had a '--' contract comment, with the SHA-256 of
/// their bytes. Adding the comment now would change SQLx's checksum and stop those upgrades.
const HEADERLESS_MIGRATIONS: &[(&str, &str)] = &[
    (
        "20261224000000_agent_message_rich_content.sql",
        "7dc935d7816535589e0a7943d32d28111642161c6f4c6e900f4f61166440f86b",
    ),
    (
        "20261225000000_board_task_comments.sql",
        "c8289b4f1d9311303cc41f60d5877d772d3533742b3f24f611b0fefbc8ea3e03",
    ),
    (
        "20261227000000_task_retention.sql",
        "f83165a8e096465e5aeb7eaf2ab493634be32419e8b45f53f6dc76c5afc103e7",
    ),
    (
        "20261228000000_task_evidence.sql",
        "bdcaa539758ed5fd6b13c46a8ef28bc19dba5112a491430d6588c861835670f6",
    ),
    (
        "20261229000000_channel_dialogue_skipped.sql",
        "bc7c66ebf1dba106d6a22c915c9504190057d3642fc22135ac4e27e7227f19a2",
    ),
];

fn check_sqlite_and_migrations(root: &Path, errors: &mut Vec<String>) {
    let mig_dir = root.join("crates/common/migrations");
    if let Ok(entries) = fs::read_dir(&mig_dir) {
        let mut sqls: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("sql"))
            .collect();
        sqls.sort();
        // SQLx records each migration by its version alone, so a second file with the same
        // timestamp fails every database upgrade on `_sqlx_migrations.version`.
        let mut versions = std::collections::HashMap::new();
        for sql_path in sqls {
            let rel = rel_posix(root, &sql_path);
            let name = sql_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !is_valid_migration_filename(name) {
                errors.push(format!(
                    "{rel}: migration filename must match YYYYMMDDHHMMSS_description.sql"
                ));
            } else if let Some(first) = versions.insert(name[..14].to_owned(), name.to_owned()) {
                errors.push(format!(
                    "{rel}: migration version {} is already used by {first}",
                    &name[..14]
                ));
            }
            let raw = fs::read(&sql_path).unwrap_or_default();
            if raw.contains(&b'\r') {
                errors.push(format!("{rel}: migration must use LF line endings only"));
            }
            let text = String::from_utf8_lossy(&raw);
            if let Some((_, digest)) = HEADERLESS_MIGRATIONS.iter().find(|(n, _)| *n == name) {
                // Applied without a header. SQLx checks the original bytes on every upgrade.
                if hex::encode(Sha256::digest(&raw)) != *digest {
                    errors.push(format!(
                        "{rel}: published migration changed, add a new migration instead"
                    ));
                }
            } else if !text.trim_start().starts_with("--") {
                errors.push(format!(
                    "{rel}: new migrations must start with a '--' contract comment"
                ));
            }
        }
    }

    let mut rust_files = Vec::new();
    collect_files(&root.join("crates"), ".rs", &mut rust_files);
    for path in rust_files {
        let rel = rel_posix(root, &path);
        if rel == "crates/common/tests/repo_rules.rs" {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap_or_default();
        if has_bare_begin_query(&text) {
            errors.push(format!(
                "{rel}: write transactions must open with BEGIN IMMEDIATE, not bare BEGIN"
            ));
        }
    }
}

fn check_test_and_config_hygiene(
    root: &Path,
    tracked: Option<&HashSet<String>>,
    errors: &mut Vec<String>,
) {
    let mut candidates = vec![".cargo/config.toml".to_owned(), "Cargo.toml".to_owned()];
    if let Ok(entries) = fs::read_dir(root.join("crates")) {
        let mut crate_tomls: Vec<String> = entries
            .flatten()
            .map(|e| e.path().join("Cargo.toml"))
            .filter(|p| p.exists())
            .map(|p| rel_posix(root, &p))
            .collect();
        crate_tomls.sort();
        candidates.extend(crate_tomls);
    }
    if let Ok(entries) = fs::read_dir(root.join(".github/workflows")) {
        let mut ymls: Vec<String> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("yml"))
            .map(|p| rel_posix(root, &p))
            .collect();
        ymls.sort();
        candidates.extend(ymls);
    }

    for rel in candidates {
        if rel == ".cargo/config.toml"
            && tracked.is_some_and(|tracked_set| !tracked_set.contains(&rel))
        {
            continue;
        }
        let path = root.join(&rel);
        if path.exists()
            && fs::read_to_string(&path)
                .unwrap_or_default()
                .contains("RUST_TEST_THREADS")
        {
            errors.push(format!(
                "{rel}: RUST_TEST_THREADS must remain machine-local, never tracked"
            ));
        }
    }

    let mut rust_files = Vec::new();
    collect_files(&root.join("crates"), ".rs", &mut rust_files);
    for path in rust_files {
        let rel = rel_posix(root, &path);
        let is_test = rel.ends_with("_tests.rs") || rel.contains("/tests/");
        if !is_test
            || rel == "crates/agent/src/tools/bash_tests.rs"
            || rel == "crates/common/tests/repo_rules.rs"
        {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap_or_default();
        for (idx, line) in text.lines().enumerate() {
            if line.contains("~/.rushdino")
                && !line.contains("never ~/.rushdino")
                && !line.trim_start().starts_with("//")
            {
                errors.push(format!(
                    "{rel}:{}: tests must use disposable RUSHDINO_HOME, never ~/.rushdino",
                    idx + 1
                ));
            }
        }
    }
}

fn check_docs_integrity(root: &Path, errors: &mut Vec<String>) {
    let docs_json = root.join("docs/docs.json");
    if docs_json.exists() {
        if let Some(groups) = fs::read_to_string(&docs_json)
            .ok()
            .and_then(|s| serde_json::from_str::<JsonValue>(&s).ok())
            .and_then(|cfg| {
                cfg.get("navigation")
                    .and_then(|n| n.get("groups"))
                    .and_then(JsonValue::as_array)
                    .cloned()
            })
        {
            for group in groups {
                if let Some(pages) = group.get("pages").and_then(JsonValue::as_array) {
                    for page in pages.iter().filter_map(JsonValue::as_str) {
                        if !root.join("docs").join(format!("{page}.md")).exists() {
                            errors.push(format!(
                                "docs/docs.json: referenced page docs/{page}.md is missing"
                            ));
                        }
                    }
                }
            }
        }
    }

    let mut md_files = Vec::new();
    collect_files(root, ".md", &mut md_files);
    for md_path in md_files {
        let rel = rel_posix(root, &md_path);
        if rel.starts_with("crates/catalog/skills/") {
            continue;
        }
        let text = fs::read_to_string(&md_path).unwrap_or_default();
        for event in Parser::new(&text) {
            if let Event::Start(Tag::Link { dest_url, .. }) = event {
                let target = dest_url.trim();
                if target.starts_with("http://")
                    || target.starts_with("https://")
                    || target.starts_with("mailto:")
                    || target.starts_with('#')
                {
                    continue;
                }
                let path_part = target.split('#').next().unwrap_or("");
                if path_part.is_empty() {
                    continue;
                }
                let exists = if let Some(stripped) = path_part.strip_prefix('/') {
                    let cand = root.join("docs").join(stripped);
                    cand.exists() || cand.with_extension("md").exists()
                } else {
                    md_path
                        .parent()
                        .is_some_and(|parent| parent.join(path_part).exists())
                };
                if !exists {
                    errors.push(format!("{rel}: broken markdown link '{target}'"));
                }
            }
        }

        if rel.starts_with("docs/features/") {
            if let Some(code_section) = text
                .split("\n## Code")
                .nth(1)
                .or_else(|| text.strip_prefix("## Code"))
            {
                let mut rest = code_section;
                while let Some(start) = rest.find('`') {
                    let after = &rest[start + 1..];
                    let Some(end) = after.find('`') else {
                        break;
                    };
                    let token = &after[..end];
                    if (token.starts_with("crates/") || token.starts_with("scripts/"))
                        && !token.contains(char::is_whitespace)
                    {
                        for expanded in expand_braces(token) {
                            if !root.join(&expanded).exists() {
                                errors.push(format!(
                                    "{rel}: ## Code references missing path '{expanded}'"
                                ));
                            }
                        }
                    }
                    rest = &after[end + 1..];
                }
            }
        }
    }
}

fn expand_braces(pattern: &str) -> Vec<String> {
    let Some(open) = pattern.find('{') else {
        return vec![pattern.to_owned()];
    };
    let Some(rel_close) = pattern[open + 1..].find('}') else {
        return vec![pattern.to_owned()];
    };
    let close = open + 1 + rel_close;
    let prefix = &pattern[..open];
    let suffix = &pattern[close + 1..];
    let mut out = Vec::new();
    for part in pattern[open + 1..close].split(',') {
        let joined = format!("{prefix}{}{suffix}", part.trim());
        out.extend(expand_braces(&joined));
    }
    out
}

fn check_repo(root: &Path) -> Vec<String> {
    let mut errors = Vec::new();
    let tracked = tracked_files(root);
    check_crate_dependencies(root, &mut errors);
    check_adapter_boundaries(root, &mut errors);
    check_sqlite_and_migrations(root, &mut errors);
    check_test_and_config_hygiene(root, tracked.as_ref(), &mut errors);
    check_docs_integrity(root, &mut errors);
    api_contract::check(root, &mut errors);
    errors
}

fn setup_clean_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("crates/common/migrations")).unwrap();
    dir
}

#[test]
fn live_repo_satisfies_all_rules() {
    let errors = check_repo(&repo_root());
    assert!(
        errors.is_empty(),
        "repo rule violations:\n{}",
        errors.join("\n")
    );
}

#[test]
fn clean_fixture_passes() {
    let dir = setup_clean_fixture();
    assert_eq!(check_repo(dir.path()), Vec::<String>::new());
}

#[test]
fn rejects_security_depending_on_common_and_test_support_in_deps() {
    let dir = setup_clean_fixture();
    let sec = dir.path().join("crates/security/Cargo.toml");
    fs::create_dir_all(sec.parent().unwrap()).unwrap();
    fs::write(
        &sec,
        "[package]\nname = \"rushdino-security\"\n[dependencies]\nrushdino-common = { path = \"../common\", features = [\"test-support\"] }\n",
    )
    .unwrap();
    let errors = check_repo(dir.path());
    assert!(
        errors.iter().any(|e| e.contains("rushdino-common")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("test-support")),
        "{errors:?}"
    );
}

#[test]
fn rejects_route_with_sqlx_or_cross_route() {
    let dir = setup_clean_fixture();
    let route = dir.path().join("crates/server/src/routes/foo.rs");
    fs::create_dir_all(route.parent().unwrap()).unwrap();
    fs::write(
        &route,
        "pub fn bad() { let _ = sqlx::query(\"SELECT 1\"); crate::routes::bar::x(); }\n",
    )
    .unwrap();
    let errors = check_repo(dir.path());
    assert!(
        errors.iter().any(|e| e.contains("sqlx::query")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("crate::routes::bar")),
        "{errors:?}"
    );
}

#[test]
fn rejects_bot_tool_with_sqlx() {
    let dir = setup_clean_fixture();
    for tool in [
        "crates/agent/src/tools/foo.rs",
        "crates/server/src/agent_tools/bar.rs",
    ] {
        let path = dir.path().join(tool);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            "pub fn bad() { let _ = sqlx::query(\"SELECT 1\"); }\n",
        )
        .unwrap();
    }
    let errors = check_repo(dir.path());
    for tool in ["tools/foo.rs", "agent_tools/bar.rs"] {
        assert!(
            errors
                .iter()
                .any(|e| e.contains(tool) && e.contains("bot tool adapter")),
            "{errors:?}"
        );
    }
}

#[test]
fn rejects_bad_migration_name_crlf_and_missing_comment() {
    let dir = setup_clean_fixture();
    let mig = dir.path().join("crates/common/migrations/bad_name.sql");
    fs::write(&mig, b"CREATE TABLE t (id TEXT);\r\n").unwrap();
    let errors = check_repo(dir.path());
    assert!(
        errors.iter().any(|e| e.contains("YYYYMMDDHHMMSS")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("LF line endings")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("'--' contract comment")),
        "{errors:?}"
    );
}

#[test]
fn rejects_two_migrations_with_the_same_version() {
    let dir = setup_clean_fixture();
    let migrations = dir.path().join("crates/common/migrations");
    fs::write(migrations.join("20990101000000_first.sql"), "-- first\n").unwrap();
    fs::write(migrations.join("20990101000000_second.sql"), "-- second\n").unwrap();
    let errors = check_repo(dir.path());
    assert!(
        errors
            .iter()
            .any(|e| e
                .contains("version 20990101000000 is already used by 20990101000000_first.sql")),
        "{errors:?}"
    );
}

#[test]
fn rejects_even_a_header_added_to_the_published_rich_content_migration() {
    let dir = setup_clean_fixture();
    let path = dir
        .path()
        .join("crates/common/migrations/20261224000000_agent_message_rich_content.sql");
    fs::write(
        path,
        "-- Optional rich content\nALTER TABLE agent_messages ADD COLUMN rich_content TEXT;\n",
    )
    .unwrap();
    let errors = check_repo(dir.path());
    assert!(
        errors
            .iter()
            .any(|e| e.contains("published migration changed")),
        "{errors:?}"
    );
}

#[test]
fn rejects_bare_begin() {
    let dir = setup_clean_fixture();
    let store = dir.path().join("crates/agent/src/store.rs");
    fs::create_dir_all(store.parent().unwrap()).unwrap();
    fs::write(&store, "fn f() { let _ = sqlx::query(\"BEGIN\"); }\n").unwrap();

    let errors = check_repo(dir.path());
    assert!(
        errors.iter().any(|e| e.contains("BEGIN IMMEDIATE")),
        "{errors:?}"
    );
}

#[test]
fn rejects_broken_markdown_link_and_missing_docs_json_target() {
    let dir = setup_clean_fixture();
    fs::create_dir_all(dir.path().join("docs/features")).unwrap();
    fs::write(
        dir.path().join("docs/docs.json"),
        r#"{"navigation":{"groups":[{"group":"G","pages":["missing"]}]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("docs/index.md"), "See [bad](nope.md).\n").unwrap();
    fs::write(
        dir.path().join("docs/features/sample.md"),
        "## Code\n\n| Path | Holds |\n| --- | --- |\n| `crates/missing/mod.rs` | Missing |\n",
    )
    .unwrap();

    let errors = check_repo(dir.path());
    assert!(
        errors.iter().any(|e| e.contains("docs/missing.md")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("broken markdown link")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("crates/missing/mod.rs")),
        "{errors:?}"
    );
}
