use std::fs;

use rushdino_common::{db, AppError};
use serde_json::{json, Value};

use crate::{
    install_package_from_source, load_package, load_packages_from_dir, remove_package_dir, Space,
    SpaceLedger,
};

fn write_sample_pkg(root: &std::path::Path, id: &str) {
    fs::create_dir_all(root.join("migrations")).unwrap();
    fs::create_dir_all(root.join("skills/notes-helper")).unwrap();
    fs::write(
        root.join("space.toml"),
        format!(
            r#"
id = "{id}"
version = "0.1.0"
description = "Simple notes Space package"

[[queries]]
name = "{id}_list"
description = "List notes filtered optionally by tag"
sql = "SELECT id, body, tag FROM {id}_items WHERE (?1 IS NULL OR tag = ?1) ORDER BY id"

[[queries.params]]
name = "tag"
description = "Optional tag filter"
kind = "string"
required = false
"#
        ),
    )
    .unwrap();
    fs::write(
        root.join("migrations/001_init.sql"),
        format!(
            "CREATE TABLE {id}_items (id INTEGER PRIMARY KEY, body TEXT NOT NULL, tag TEXT);
             INSERT INTO {id}_items (body, tag) VALUES ('hello', 'work'), ('world', 'life');"
        ),
    )
    .unwrap();
    fs::write(
        root.join("skills/notes-helper/SKILL.md"),
        "---\nname: notes-helper\ndescription: Helps manage notes\nallowed-tools: read bash\n---\n\nAlways tag notes clearly.\n",
    )
    .unwrap();
}

#[tokio::test]
async fn loads_migrates_queries_and_removes_folder_space() {
    let src = tempfile::tempdir().unwrap();
    let spaces_dir = tempfile::tempdir().unwrap();
    let db_dir = tempfile::tempdir().unwrap();
    write_sample_pkg(src.path(), "notes");

    let (installed, pkg_dir) =
        install_package_from_source(src.path().to_str().unwrap(), spaces_dir.path())
            .await
            .unwrap();
    assert_eq!(installed.id(), "notes");
    assert_eq!(installed.version(), Some("0.1.0"));
    assert!(pkg_dir.join("space.toml").is_file());

    let loaded = load_packages_from_dir(spaces_dir.path()).unwrap();
    assert_eq!(loaded.len(), 1);

    let db_path = db_dir.path().join("data.db");
    let pool = db::open_and_migrate(&db_path).await.unwrap();
    let ledger = SpaceLedger::new(pool, &db_path, loaded).await.unwrap();
    ledger.install("notes").await.unwrap();

    let reader = ledger.reader().await.unwrap();
    let space = load_package(&pkg_dir).unwrap();
    assert_eq!(space.skills().len(), 1);
    assert_eq!(
        space.skills()[0].tools,
        Some(vec!["read".to_owned(), "bash".to_owned()])
    );

    let tools = space.main_tools(reader);
    assert_eq!(tools.len(), 1);
    let all: Value = serde_json::from_str(&tools[0].execute(json!({})).await.unwrap()).unwrap();
    assert_eq!(all["rows"].as_array().unwrap().len(), 2);

    let filtered: Value =
        serde_json::from_str(&tools[0].execute(json!({ "tag": "work" })).await.unwrap()).unwrap();
    assert_eq!(filtered["rows"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["rows"][0]["body"], "hello");

    ledger.uninstall("notes").await.unwrap();
    assert!(remove_package_dir(spaces_dir.path(), "notes").unwrap());
    assert!(load_packages_from_dir(spaces_dir.path())
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn rejects_flag_source_and_symlink_and_non_select_sql() {
    let spaces_dir = tempfile::tempdir().unwrap();
    let err = install_package_from_source("--upload-pack=evil", spaces_dir.path())
        .await
        .err()
        .unwrap();
    assert!(matches!(err, AppError::Validation(_)));

    let src = tempfile::tempdir().unwrap();
    write_sample_pkg(src.path(), "badsql");
    fs::write(
        src.path().join("space.toml"),
        r#"
id = "badsql"
description = "Bad query"

[[queries]]
name = "badsql_drop"
description = "Not allowed"
sql = "DELETE FROM badsql_items"
"#,
    )
    .unwrap();
    assert!(matches!(
        load_package(src.path()),
        Err(AppError::Validation(_))
    ));

    #[cfg(unix)]
    {
        let sym_src = tempfile::tempdir().unwrap();
        write_sample_pkg(sym_src.path(), "sym");
        std::os::unix::fs::symlink("/etc/hosts", sym_src.path().join("leak")).unwrap();
        let err = install_package_from_source(sym_src.path().to_str().unwrap(), spaces_dir.path())
            .await
            .err()
            .unwrap();
        assert!(matches!(err, AppError::Validation(_)));
    }
}

#[tokio::test]
async fn installs_bundled_build_space_from_catalog_source() {
    let catalog = crate::bundled_space_catalog();
    let build = catalog.iter().find(|spec| spec.id == "build").unwrap();
    assert_eq!(build.source, "builtin:build");
    assert_eq!(build.version, "0.5.0");

    let spaces_dir = tempfile::tempdir().unwrap();
    let (pkg, pkg_dir) = install_package_from_source("builtin:build", spaces_dir.path())
        .await
        .expect("install builtin:build");
    assert_eq!(pkg.id(), "build");
    assert_eq!(pkg.version(), Some("0.5.0"));
    assert_eq!(pkg.migrations().len(), 6);
    assert_eq!(pkg.skills().len(), 1);
    assert_eq!(pkg.skills()[0].name, "build-workflow");
    assert_eq!(pkg.screens().len(), 1);
    assert_eq!(pkg.screens()[0].route, "/spaces/build");
    assert!(pkg_dir.ends_with("build"));
}

#[tokio::test]
async fn installs_bundled_research_space_and_its_queries_read_its_tables() {
    let entry = crate::bundled_space_catalog()
        .iter()
        .find(|spec| spec.id == "research")
        .expect("research in catalog");
    assert_eq!(entry.source, "builtin:research");

    let spaces_dir = tempfile::tempdir().unwrap();
    let db_dir = tempfile::tempdir().unwrap();
    let (pkg, pkg_dir) = install_package_from_source("builtin:research", spaces_dir.path())
        .await
        .expect("install builtin:research");
    assert_eq!(pkg.id(), "research");
    assert_eq!(pkg.version(), Some(entry.version));
    assert_eq!(pkg.skills()[0].name, "research-workflow");
    assert_eq!(pkg.screens()[0].route, "/spaces/research");
    assert!(pkg_dir.ends_with("research"));

    let db_path = db_dir.path().join("data.db");
    let pool = db::open_and_migrate(&db_path).await.unwrap();
    let ledger = SpaceLedger::new(
        pool.clone(),
        &db_path,
        load_packages_from_dir(spaces_dir.path()).unwrap(),
    )
    .await
    .unwrap();
    ledger.install("research").await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO research_projects (id, name, path) VALUES ('p', 'Oversight', '/x');
         INSERT INTO research_experiments (id, project_id, title, conversation_id, mission_id)
         VALUES ('base', 'p', 'Baseline', 'c1', 'm1');
         INSERT INTO research_experiments (id, project_id, parent_id, title, conversation_id, mission_id)
         VALUES ('child', 'p', 'base', 'Ask first', 'c2', 'm2');
         INSERT INTO research_runs (id, experiment_id, label, metrics)
         VALUES ('r', 'child', 'r-1', '{\"success\":75.1}');",
    )
    .execute(&pool)
    .await
    .unwrap();

    crate::sync_bundled_space_packages(spaces_dir.path()).unwrap();
    let space = load_package(&pkg_dir).unwrap();
    let tools = space.main_tools(ledger.reader().await.unwrap());
    let query = |name| tools.iter().find(|tool| tool.name() == name).unwrap();
    let experiments: Value = serde_json::from_str(
        &query("research_list_experiments")
            .execute(json!({ "project_id": "p" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(experiments["rows"][1]["parent_id"], "base");
    let runs: Value = serde_json::from_str(
        &query("research_list_runs")
            .execute(json!({ "experiment_id": "child" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(runs["rows"][0]["label"], "r-1");
}

#[tokio::test]
async fn installs_bundled_office_space_and_reads_its_pages() {
    let entry = crate::bundled_space_catalog()
        .iter()
        .find(|spec| spec.id == "office")
        .expect("office in the catalog");
    assert_eq!(entry.source, "builtin:office");

    let spaces_dir = tempfile::tempdir().unwrap();
    let (pkg, pkg_dir) = install_package_from_source("builtin:office", spaces_dir.path())
        .await
        .expect("install builtin:office");
    assert_eq!(pkg.version(), Some(entry.version));
    assert_eq!(pkg.migrations().len(), 2);
    assert_eq!(pkg.skills()[0].name, "office-writer");
    assert_eq!(pkg.screens()[0].route, "/spaces/office");

    // The migration passes the ledger's schema checks, and the query functions read the table.
    let db_dir = tempfile::tempdir().unwrap();
    let db_path = db_dir.path().join("data.db");
    let pool = db::open_and_migrate(&db_path).await.unwrap();
    let ledger = SpaceLedger::new(
        pool.clone(),
        &db_path,
        load_packages_from_dir(spaces_dir.path()).unwrap(),
    )
    .await
    .unwrap();
    ledger.install("office").await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO office_pages (id, title) VALUES ('p1', 'Roadmap');
         INSERT INTO office_pages (id, title, trashed_at) VALUES ('p2', 'Old', '2026-01-01T00:00:00Z');
         INSERT INTO office_pages (id, title, parent_id) VALUES ('p3', 'Child of old', 'p2');",
    )
    .execute(&pool)
    .await
    .unwrap();
    let space = load_package(&pkg_dir).unwrap();
    let tools = space.main_tools(ledger.reader().await.unwrap());
    let query = |name| tools.iter().find(|tool| tool.name() == name).unwrap();
    let pages: Value =
        serde_json::from_str(&query("office_list_pages").execute(json!({})).await.unwrap())
            .unwrap();
    // A page in Trash leaves with its children.
    assert_eq!(pages["rows"].as_array().unwrap().len(), 1);
    assert_eq!(pages["rows"][0]["id"], "p1");
    assert_eq!(pages["rows"][0]["created_by"], Value::Null);
    let page: Value = serde_json::from_str(
        &query("office_get_page")
            .execute(json!({ "id": "p1" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(page["rows"][0]["blocks"], "[]");

    // A re-sync keeps the recorded migration as it was.
    let migration = pkg_dir.join("migrations/001_office_pages.sql");
    fs::write(&migration, "-- edited").unwrap();
    crate::sync_bundled_space_packages(spaces_dir.path()).unwrap();
    assert_eq!(fs::read_to_string(&migration).unwrap(), "-- edited");
}

#[tokio::test]
async fn installs_bundled_design_space_and_its_table() {
    let catalog = crate::bundled_space_catalog();
    let design = catalog.iter().find(|spec| spec.id == "design").unwrap();
    assert_eq!(design.source, "builtin:design");

    let spaces_dir = tempfile::tempdir().unwrap();
    let (pkg, pkg_dir) = install_package_from_source("builtin:design", spaces_dir.path())
        .await
        .expect("install builtin:design");
    assert_eq!(pkg.id(), "design");
    assert_eq!(pkg.version(), Some(design.version));
    assert_eq!(pkg.skills()[0].name, "design-workflow");
    assert_eq!(pkg.screens()[0].route, "/spaces/design");
    assert!(pkg_dir.ends_with("design"));

    let db_dir = tempfile::tempdir().unwrap();
    let db_path = db_dir.path().join("data.db");
    let pool = db::open_and_migrate(&db_path).await.unwrap();
    let packages = load_packages_from_dir(spaces_dir.path()).unwrap();
    let ledger = SpaceLedger::new(pool.clone(), &db_path, packages)
        .await
        .unwrap();
    ledger.install("design").await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO design_files (id, name, path, conversation_id, mission_id)
         VALUES ('f1', 'Landing', '/designs/landing', 'chat', 'design-f1');",
    )
    .execute(&pool)
    .await
    .unwrap();
    let space = load_package(&pkg_dir).unwrap();
    let tools = space.main_tools(ledger.reader().await.unwrap());
    let list = tools
        .iter()
        .find(|tool| tool.name() == "design_list_files")
        .unwrap();
    let rows: Value = serde_json::from_str(&list.execute(json!({})).await.unwrap()).unwrap();
    assert_eq!(rows["rows"][0]["name"], "Landing");
}

#[tokio::test]
async fn syncs_and_upgrades_existing_build_space_package() {
    let spaces_dir = tempfile::tempdir().unwrap();
    let db_dir = tempfile::tempdir().unwrap();
    let build_dir = spaces_dir.path().join("build");
    fs::create_dir_all(build_dir.join("migrations")).unwrap();
    fs::create_dir_all(build_dir.join("skills/build-workflow")).unwrap();
    fs::write(
        build_dir.join("space.toml"),
        "id = \"build\"\nversion = \"0.3.0\"\ndescription = \"old\"\n",
    )
    .unwrap();
    fs::write(
        build_dir.join("migrations/001_build_tables.sql"),
        include_str!("../../../../spaces/build/migrations/001_build_tables.sql"),
    )
    .unwrap();
    fs::write(
        build_dir.join("migrations/002_build_projects.sql"),
        include_str!("../../../../spaces/build/migrations/002_build_projects.sql"),
    )
    .unwrap();
    fs::write(
        build_dir.join("skills/build-workflow/SKILL.md"),
        "---\nname: build-workflow\ndescription: old\n---\n\nOld body.\n",
    )
    .unwrap();

    let db_path = db_dir.path().join("data.db");
    let pool = db::open_and_migrate(&db_path).await.unwrap();
    let old_packages = load_packages_from_dir(spaces_dir.path()).unwrap();
    let old_ledger = SpaceLedger::new(pool.clone(), &db_path, old_packages)
        .await
        .unwrap();
    old_ledger.install("build").await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO build_repos (id, name, path, instructions, default_dispatch_mode)
         VALUES ('repo', 'Payments', '/projects/payments', 'Use test DB', 'assigned_bots');
         INSERT INTO build_sessions (id, title, repo_id, conversation_id, mission_id, mode, status)
         VALUES ('session', 'Fix invoice', 'repo', 'chat', 'mission', 'confirm_plan', 'reviewing');
         INSERT INTO build_runs (id, session_id, agent_id) VALUES ('run', 'session', 'main');
         INSERT INTO build_project_assignments (id, repo_id, agent_id)
         VALUES ('assignment', 'repo', 'build-engineer');",
    )
    .execute(&pool)
    .await
    .unwrap();

    crate::sync_bundled_space_packages(spaces_dir.path()).unwrap();
    let packages = load_packages_from_dir(spaces_dir.path()).unwrap();
    assert_eq!(packages[0].version(), Some("0.5.0"));
    let ledger = SpaceLedger::new(pool.clone(), &db_path, packages)
        .await
        .unwrap();
    ledger.install("build").await.unwrap();

    let space = load_package(&build_dir).unwrap();
    let tools = space.main_tools(ledger.reader().await.unwrap());
    let query = |name| tools.iter().find(|tool| tool.name() == name).unwrap();
    let repos: Value =
        serde_json::from_str(&query("build_list_repos").execute(json!({})).await.unwrap()).unwrap();
    assert_eq!(repos["rows"][0]["name"], "Payments");
    assert_eq!(repos["rows"][0].get("source_url"), Some(&Value::Null));
    let session: Value = serde_json::from_str(
        &query("build_get_session")
            .execute(json!({ "id": "session" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(session["rows"][0]["repo_id"], "repo");
    assert_eq!(session["rows"][0]["status"], "reviewing");
    let runs: Value = serde_json::from_str(
        &query("build_list_runs")
            .execute(json!({ "session_id": "session" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(runs["rows"][0]["id"], "run");

    // The upgrade adds threads to the existing session, and they go with it.
    sqlx::query(
        "INSERT INTO build_threads (id, session_id, name) VALUES ('t', 'session', 'Upload state')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM build_sessions WHERE id = 'session'")
        .execute(&pool)
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM build_threads")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn loads_bots_with_single_lead_and_rejects_multiple_leads() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("migrations")).unwrap();
    fs::write(
        dir.path().join("migrations/001_init.sql"),
        "CREATE TABLE triage_items (id INTEGER PRIMARY KEY);",
    )
    .unwrap();
    fs::write(
        dir.path().join("space.toml"),
        r#"
id = "triage"
description = "Triage Space"

[[bots]]
name = "triage-lead"
display_name = "Triage Lead"
lead = true
description = "Leads triage."
system_prompt = "You lead triage."
rules = "Keep queue clean."

[[bots]]
name = "triage-worker"
description = "Works triage items."
system_prompt = "You process items."
"#,
    )
    .unwrap();

    let pkg = load_package(dir.path()).unwrap();
    let starters = pkg.starter_bots();
    assert_eq!(starters.len(), 2);
    assert!(starters[0].lead);
    assert_eq!(starters[0].display_name.as_deref(), Some("Triage Lead"));
    assert_eq!(starters[0].rules.as_deref(), Some("Keep queue clean."));
    assert!(!starters[1].lead);
    assert!(starters[1].inbox_enabled);

    fs::write(
        dir.path().join("space.toml"),
        r#"
id = "triage"
description = "Triage Space"

[[bots]]
name = "lead-a"
lead = true
description = "First lead"
system_prompt = "First."

[[bots]]
name = "lead-b"
lead = true
description = "Second lead"
system_prompt = "Second."
"#,
    )
    .unwrap();
    let err = load_package(dir.path()).err().unwrap();
    assert!(matches!(err, AppError::Validation(_)));
    assert!(err.to_string().contains("more than one lead"));
}

#[tokio::test]
async fn every_bundled_space_declares_default_bots_and_one_lead() {
    let spaces_dir = tempfile::tempdir().unwrap();
    let cases: [(&str, &str, usize, &[&str]); 4] = [
        ("build", "build-lead", 5, &["build-eng-lead", "build-qa"]),
        ("research", "research-lead", 4, &["research-writer"]),
        ("office", "office-lead", 2, &[]),
        ("design", "design-lead", 4, &["design-ux", "design-trends"]),
    ];
    for (id, expected_lead, expected_count, required_members) in cases {
        let source = format!("builtin:{id}");
        let (pkg, _dir) = install_package_from_source(&source, spaces_dir.path())
            .await
            .unwrap();
        let starters = pkg.starter_bots();
        assert_eq!(starters.len(), expected_count, "space {id}");
        for member in required_members {
            assert!(
                starters.iter().any(|bot| bot.name == *member),
                "space {id} missing member {member}"
            );
        }
        let leads: Vec<_> = starters.iter().filter(|bot| bot.lead).collect();
        assert_eq!(leads.len(), 1, "space {id} leads");
        assert_eq!(leads[0].name, expected_lead, "space {id} lead name");
    }
}

#[tokio::test]
async fn clone_remote_git_enforces_bounded_timeout() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        if let Ok((_socket, _)) = listener.accept().await {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("cloned");
    let err = super::install::clone_remote_git(
        &format!("http://{addr}/space.git"),
        &dest,
        std::time::Duration::from_millis(100),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("timed out"), "{err}");
    server.abort();
}
