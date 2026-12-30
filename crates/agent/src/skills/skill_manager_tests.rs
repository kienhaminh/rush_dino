use std::fs;

use tempfile::tempdir;

use super::SkillManager;

fn write_skill(root: &std::path::Path, name: &str, description: &str, body: &str) {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n"),
    )
    .unwrap();
}

#[test]
fn search_and_snapshot_read_fresh_edits_and_return_exact_content_hash() {
    let home = tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    let skills = SkillManager::new(skills_dir.clone());

    write_skill(
        &skills_dir,
        "fresh-skill",
        "A newly installed skill",
        "First instructions.",
    );
    let first_search = skills.search("newly installed", 10).unwrap();
    assert_eq!(first_search.len(), 1);
    assert_eq!(first_search[0].name, "fresh-skill");
    assert_eq!(first_search[0].description, "A newly installed skill");

    let first = skills.snapshot("fresh-skill").unwrap();
    let first_bytes = fs::read(skills_dir.join("fresh-skill/SKILL.md")).unwrap();
    assert_eq!(first.instructions, "First instructions.");
    assert_eq!(first.hash, rushdino_common::digest::sha256_hex(first_bytes));
    assert!(std::path::Path::new(&first.path).is_absolute());
    assert_eq!(
        std::path::Path::new(&first.path).file_name().unwrap(),
        "SKILL.md"
    );

    write_skill(
        &skills_dir,
        "fresh-skill",
        "An edited skill description",
        "Updated instructions.",
    );
    let edited_search = skills.search("edited", 10).unwrap();
    let edited = skills.snapshot("fresh-skill").unwrap();
    assert_eq!(edited_search[0].description, "An edited skill description");
    assert_eq!(edited.instructions, "Updated instructions.");
    assert_ne!(edited.hash, first.hash);
}

#[test]
fn search_is_sorted_bounded_and_returns_only_summaries() {
    let home = tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    write_skill(&skills_dir, "zeta", "A search skill", "private body zeta");
    write_skill(&skills_dir, "alpha", "A search skill", "private body alpha");
    write_skill(&skills_dir, "beta", "A search skill", "private body beta");

    let results = SkillManager::new(skills_dir).search("search", 2).unwrap();

    assert_eq!(results.len(), 2);
    assert_eq!(results[0].name, "alpha");
    assert_eq!(results[1].name, "beta");
    let encoded = serde_json::to_string(&results).unwrap();
    assert!(!encoded.contains("private body"));
}

#[test]
fn search_matches_whole_words_and_localized_tags_without_exposing_metadata() {
    let home = tempdir().unwrap();
    let root = home.path().join("skills");
    write_skill(&root, "emil-design-eng", "Design engineering", "Body");
    fs::create_dir_all(root.join("video")).unwrap();
    fs::write(
        root.join("video/SKILL.md"),
        "---\nname: video\ndescription: Edit a recording\nmetadata:\n  tags: dựng video, cắt ghép\n  author: someone\n---\nBody",
    )
    .unwrap();
    let skills = SkillManager::new(root);
    for query in [
        "Anh sắp gửi em một video anh ngồi nói, hơi dài. Em tính dựng sao cho ổn?",
        "Anh quay xong clip chia sẻ rồi gửi em dựng nhé. Em sẽ làm thế nào?",
    ] {
        let results = skills.search(query, 5).unwrap();
        assert_eq!(results.len(), 1, "{query}");
        assert_eq!(results[0].name, "video");
        assert!(!serde_json::to_string(&results).unwrap().contains("dựng"));
    }
    assert!(skills.search("em someone body", 5).unwrap().is_empty());
}

#[test]
fn search_counts_each_word_once_and_prioritizes_exact_compound_names() {
    let home = tempdir().unwrap();
    let root = home.path().join("skills");
    write_skill(&root, "git-tools", "Manage your repository", "Body");
    write_skill(&root, "release-notes", "Describe changes", "Body");
    write_skill(&root, "auto-release-notes", "Draft release notes", "Body");
    let skills = SkillManager::new(root);

    let results = skills.search("git Git GIT release notes", 3).unwrap();
    assert_eq!(results[0].name, "auto-release-notes");
    assert_eq!(results[1].name, "release-notes");
    assert_eq!(results[2].name, "git-tools");
    let exact = skills.search(" RELEASE-NOTES ", 1).unwrap();
    assert_eq!(exact[0].name, "release-notes");
    assert!(skills.search("---", 1).is_err());
}

#[test]
fn disabled_skills_are_hidden_from_search_and_rejected_by_snapshot() {
    let home = tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    write_skill(&skills_dir, "blocked", "Disabled skill", "do not load");
    let skills = SkillManager::new(skills_dir).with_disabled(vec!["blocked".to_owned()]);

    assert!(skills.search("disabled", 10).unwrap().is_empty());
    let error = skills.snapshot("blocked").unwrap_err().to_string();
    assert!(error.contains("blocked"));
    assert!(error.to_lowercase().contains("disabled"));
}

#[test]
fn malformed_documents_are_skipped_by_search_and_rejected_by_snapshot() {
    let home = tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    let malformed = skills_dir.join("broken");
    fs::create_dir_all(&malformed).unwrap();
    fs::write(malformed.join("SKILL.md"), "not frontmatter").unwrap();
    write_skill(&skills_dir, "valid", "A valid skill", "valid body");
    let skills = SkillManager::new(skills_dir);

    let results = skills.search("skill", 10).unwrap();
    assert_eq!(
        results
            .iter()
            .map(|skill| skill.name.as_str())
            .collect::<Vec<_>>(),
        ["valid"]
    );
    assert!(skills.snapshot("broken").is_err());
}

#[test]
fn snapshot_rejects_traversal_names_and_oversized_skill_files() {
    let home = tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    fs::create_dir_all(&skills_dir).unwrap();
    let skills = SkillManager::new(skills_dir.clone());

    assert!(skills
        .snapshot("../outside")
        .unwrap_err()
        .to_string()
        .contains("invalid skill name"));
    assert!(skills
        .snapshot("missing")
        .unwrap_err()
        .to_string()
        .contains("not installed"));

    write_skill(&skills_dir, "large", "Large skill", &"x".repeat(128 * 1024));
    assert!(skills
        .snapshot("large")
        .unwrap_err()
        .to_string()
        .contains("128 KiB"));
}

#[cfg(unix)]
#[test]
fn snapshot_rejects_skill_files_that_resolve_outside_the_skills_directory() {
    use std::os::unix::fs::symlink;

    let home = tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    fs::create_dir_all(&skills_dir).unwrap();
    let outside = home.path().join("outside.md");
    fs::write(
        &outside,
        "---\nname: escaped\ndescription: Escaped\n---\n\nbody",
    )
    .unwrap();
    let escaped = skills_dir.join("escaped");
    fs::create_dir_all(&escaped).unwrap();
    symlink(&outside, escaped.join("SKILL.md")).unwrap();
    assert!(SkillManager::new(skills_dir)
        .snapshot("escaped")
        .unwrap_err()
        .to_string()
        .contains("outside the skills directory"));
}

#[test]
fn discovers_enabled_plugin_skills_skips_disabled_and_prefers_local() {
    let home = tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    let plugins_dir = home.path().join("plugins");
    fs::create_dir_all(&skills_dir).unwrap();
    write_skill(
        &plugins_dir.join("test-pack/skills"),
        "git-worktrees",
        "Plugin worktrees",
        "Use worktrees.",
    );
    write_skill(
        &plugins_dir.join("test-pack/skills"),
        "shared-skill",
        "From plugin",
        "Plugin body.",
    );
    write_skill(&skills_dir, "shared-skill", "From local", "Local body.");
    write_skill(
        &plugins_dir.join("disabled-pack/skills"),
        "hidden-skill",
        "Hidden",
        "Hidden body.",
    );

    let manager = SkillManager::new(skills_dir);
    manager.set_enabled_plugins(vec!["test-pack".into()]);
    let listed = manager.list().unwrap();
    let worktrees = listed.iter().find(|s| s.name == "git-worktrees").unwrap();
    assert_eq!(worktrees.plugin_id.as_deref(), Some("test-pack"));

    let shared = listed.iter().find(|s| s.name == "shared-skill").unwrap();
    assert_eq!(shared.plugin_id, None);
    assert_eq!(shared.description, "From local");
    assert!(!listed.iter().any(|s| s.name == "hidden-skill"));

    assert_eq!(manager.search("worktrees", 5).unwrap().len(), 1);
    assert!(manager.search("hidden", 5).unwrap().is_empty());
    assert_eq!(
        manager.load("git-worktrees").unwrap().plugin_id.as_deref(),
        Some("test-pack")
    );
}

#[test]
fn builtin_selection_follows_live_toggles_and_ignores_retired_cache_entries() {
    let home = tempdir().unwrap();
    let skills = SkillManager::new(home.path().join("skills"));
    SkillManager::prepare_builtin_plugins(home.path()).unwrap();
    write_skill(
        &home.path().join("builtin-plugins/video/skills"),
        "obsolete",
        "Obsolete",
        "old",
    );
    let peer = skills.clone();
    let mut registry = crate::tool_registry::ToolRegistry::new();
    registry.plugins = crate::tool_registry::PluginSelection::live(skills.enabled_plugins.clone());
    skills.set_enabled_plugins(vec!["video".into()]);
    let (turn, _) = crate::tool_registry::SessionToolContext::new(vec![]).for_turn(&registry);
    assert!(!turn.is_disabled("video"));
    assert!(peer.snapshot("video-editing").is_ok());
    assert!(peer.snapshot("obsolete").is_err());
    assert!(!peer.list().unwrap().iter().any(|s| s.name == "obsolete"));
    skills.set_enabled_plugins(vec![]);
    assert!(turn.is_disabled("video"));
    assert!(!turn.is_disabled("tasks"));
    assert!(peer.snapshot("video").is_err());
    assert!(peer.search("video", 3).unwrap().is_empty());
    assert!(peer.list().unwrap().is_empty());
}

#[test]
fn english_skill_retrieval() {
    let home = tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    SkillManager::prepare_builtin_plugins(home.path()).unwrap();
    let skills = SkillManager::new(home.path().join("skills"));
    skills.set_enabled_plugins(
        rushdino_catalog::plugins::PLUGINS
            .iter()
            .map(|p| p.id.to_owned())
            .collect(),
    );
    let mut seen = std::collections::BTreeSet::new();
    let (mut first, mut three, mut empty) = (0, 0, 0);
    let start = std::time::Instant::now();
    for line in include_str!("queries.tsv").lines() {
        let (expected, query) = line.split_once('\t').unwrap();
        assert!(seen.insert(query));
        let rows = skills.search(query, 3).unwrap();
        if rows.first().is_some_and(|s| s.name == expected) {
            first += 1;
        } else {
            eprintln!(
                "miss {query} -> {:?}",
                rows.iter().map(|v| &v.name).collect::<Vec<_>>()
            );
        }
        if rows.iter().any(|s| s.name == expected) {
            three += 1;
        }
        if rows.is_empty() {
            empty += 1;
        }
    }
    eprintln!(
        "skill search top1={first} top3={three} empty={empty} elapsed={:?}",
        start.elapsed()
    );
    assert_eq!(seen.len(), 100);
    assert!(first >= 78 && three >= 92 && empty <= 2);
}
