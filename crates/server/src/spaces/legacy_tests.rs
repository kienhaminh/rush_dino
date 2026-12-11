use super::*;

use std::fs;
use std::sync::Arc;

use rushdino_common::db;

use crate::spaces::SpaceStore;

/// The package tables exactly as their migrations left them on dev.
const OLD_TABLES: &str = include_str!("legacy_fixture.sql");

#[tokio::test]
async fn old_package_data_becomes_spaces_results_and_canvases_once() {
    let home = tempfile::tempdir().unwrap();
    let data_dir = home.path().join("runtime");
    fs::create_dir(&data_dir).unwrap();
    let pool = Arc::new(
        db::open_and_migrate(&data_dir.join("data.db"))
            .await
            .unwrap(),
    );
    let app = home.path().join("app");
    let thesis = home.path().join("thesis");
    // A design folder outside every project, one named as a canvas inside a project, and a plain
    // one inside a project.
    let design = home.path().join("work/Landing");
    let brand = app.join("Brand.canvas");
    let figures = thesis.join("figures");
    let orphan = home.path().join("old-app");
    for dir in [&app, &thesis, &design, &brand, &figures, &orphan] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(design.join("Hero.svg"), "<svg/>").unwrap();
    fs::write(brand.join("Logo.svg"), "<svg/>").unwrap();

    sqlx::raw_sql(OLD_TABLES)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let inserts = [
        format!(
            "INSERT INTO build_repos (id, name, path, created_at) \
             VALUES ('r1', 'App', '{}', '2026-01-01')",
            app.display()
        ),
        "INSERT INTO build_sessions (id, title, repo_id, repo_path, base_branch, branch_name, \
         conversation_id, mission_id, status, summary, worktree_path, created_at) VALUES \
         ('s1', 'Fix login', 'r1', '', 'main', 'build/fix', 'c-s1', 'm-s1', 'done', \
         'Login fixed', '/wt/s1', '2026-01-02')"
            .to_owned(),
        // A session whose project was removed keeps its folder (ON DELETE SET NULL).
        format!(
            "INSERT INTO build_sessions (id, title, repo_id, repo_path, conversation_id, \
             mission_id, status, created_at) VALUES ('s2', 'Old work', NULL, '{}', 'c-s2', \
             'm-s2', 'done', '2026-01-02')",
            orphan.display()
        ),
        "INSERT INTO build_threads (id, session_id, name, created_at) \
         VALUES ('t1', 's1', 'Backend', '2026-01-02')"
            .to_owned(),
        "INSERT INTO build_runs (id, session_id, agent_id, status, summary, verification_output, \
         started_at) VALUES ('b1', 's1', 'coder', 'done', 'tests pass', '42 passed', '2026-01-02')"
            .to_owned(),
        format!(
            "INSERT INTO research_projects (id, name, path, created_at) \
             VALUES ('p1', 'Thesis', '{}', '2026-01-01')",
            thesis.display()
        ),
        "INSERT INTO research_experiments (id, project_id, title, hypothesis, command, \
         branch_name, conversation_id, mission_id, status, summary, created_at) VALUES \
         ('e1', 'p1', 'Baseline', 'h', 'run.sh', 'orx/e1', 'c-e1', 'm-e1', 'done', 'ok', \
         '2026-01-03')"
            .to_owned(),
        "INSERT INTO research_experiments (id, project_id, parent_id, title, conversation_id, \
         mission_id, status, created_at) VALUES ('e2', 'p1', 'e1', 'Wider', 'c-e2', 'm-e2', \
         'planned', '2026-01-04')"
            .to_owned(),
        "INSERT INTO research_runs (id, experiment_id, label, status, metrics, series, created_at) \
         VALUES ('x1', 'e1', 'seed 1', 'done', '{\"acc\":0.9}', '[0.5,0.9]', '2026-01-03')"
            .to_owned(),
        "INSERT INTO research_papers (id, project_id, title, source, url, quote, created_at) \
         VALUES ('pa1', 'p1', 'Attention', 'NeurIPS', 'https://arxiv.org/abs/1706.03762', \
         'all you need', '2026-01-04')"
            .to_owned(),
        format!(
            "INSERT INTO design_files (id, name, path, conversation_id, mission_id, created_at) \
             VALUES ('d1', 'Landing', '{}', 'c-d1', 'design-d1', '2026-01-05')",
            design.display()
        ),
        format!(
            "INSERT INTO design_files (id, name, path, conversation_id, mission_id, created_at) \
             VALUES ('d2', 'Brand', '{}', 'c-d2', 'design-d2', '2026-01-06')",
            brand.display()
        ),
        format!(
            "INSERT INTO design_files (id, name, path, conversation_id, mission_id, created_at) \
             VALUES ('d3', 'Figures', '{}', 'c-d3', 'design-d3', '2026-01-07')",
            figures.display()
        ),
        "INSERT INTO office_pages (id, title) VALUES ('o1', 'Kept page')".to_owned(),
        "INSERT INTO mission_folders (mission_id, folder, space_id) VALUES ('m-s1', '/x', 'r1')"
            .to_owned(),
        "INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, text, \
         status, created_at, updated_at, memory_scope) VALUES ('mem1', 'memory', 'app', 'stack', \
         'project', 'positive', 'Uses Rust', 'active', '2026-01-01', '2026-01-01', 'project:r1')"
            .to_owned(),
    ];
    for sql in inserts {
        sqlx::query(&sql).execute(pool.as_ref()).await.unwrap();
    }

    import_legacy_spaces(pool.as_ref(), &data_dir)
        .await
        .unwrap();

    let store = SpaceStore::new(pool.clone(), data_dir.clone());
    let spaces = store.list().await.unwrap();
    let names: std::collections::BTreeSet<String> = spaces.iter().map(|s| s.name.clone()).collect();
    // No Space for the removed project's folder, nor for the folder above a design folder.
    assert_eq!(
        names,
        ["App", "Landing", "Thesis"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    );
    let app_space = spaces.iter().find(|s| s.name == "App").unwrap();
    let results = store.results(&app_space.id).await.unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].kind, "chat");
    assert_eq!(results[0].conversation_id.as_deref(), Some("c-s1"));
    assert!(
        results[0].summary.contains("build/fix"),
        "{}",
        results[0].summary
    );
    assert!(results[0].summary.contains("Backend"));
    assert!(results[0].summary.contains("tests pass"));
    assert!(results[0].summary.contains("42 passed"));
    assert!(results[0].summary.contains("/wt/s1"));
    let orphan_kept: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM build_sessions WHERE id = 's2'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(orphan_kept, 1);

    let thesis_space = spaces.iter().find(|s| s.name == "Thesis").unwrap();
    let results = store.results(&thesis_space.id).await.unwrap();
    let by_title = |title: &str| results.iter().find(|r| r.title == title).unwrap();
    assert_eq!(by_title("Attention").kind, "link");
    assert_eq!(by_title("Baseline").kind, "chat");
    assert!(by_title("Baseline").summary.contains("acc"));
    assert!(by_title("Baseline").summary.contains("[0.5,0.9]"));
    assert!(by_title("Wider")
        .summary
        .contains("Follows experiment: Baseline"));
    // A plain design folder inside a Space is listed with its chat.
    assert_eq!(by_title("Figures").conversation_id.as_deref(), Some("c-d3"));
    assert!(by_title("Figures").summary.contains("folder figures"));

    // Nothing on disk was renamed.
    assert!(design.join("Hero.svg").is_file());
    assert!(!home.path().join("work/Landing.canvas").exists());
    assert!(figures.is_dir());
    // A design folder outside every Space became a Space itself, with its chat in Results.
    let landing = spaces.iter().find(|s| s.name == "Landing").unwrap();
    let results = store.results(&landing.id).await.unwrap();
    assert_eq!(results[0].conversation_id.as_deref(), Some("c-d1"));
    // A `*.canvas` design folder inside a Space is that Space's canvas, with its chat kept.
    let runtime = rushdino_agent::AgentRuntime::new(pool.clone());
    let canvas = store
        .detail(&runtime, &app_space.id, "Brand.canvas")
        .await
        .unwrap();
    assert_eq!(canvas.file.conversation_id, "c-d2");
    assert_eq!(canvas.file.mission_id, "design-d2");

    // Memory scoped to the old project now names its Space.
    let scoped: Option<String> =
        sqlx::query_scalar("SELECT space_id FROM mission_folders WHERE mission_id = 'm-s1'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(scoped.as_deref(), Some(app_space.id.as_str()));
    let memory: String =
        sqlx::query_scalar("SELECT memory_scope FROM derived_records WHERE id = 'mem1'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(memory, format!("project:{}", app_space.id));

    // The old tables keep their rows for a later version.
    for table in IMPORTED_TABLES {
        assert!(
            table_exists(pool.as_ref(), table).await.unwrap(),
            "{table} dropped"
        );
    }
    let papers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM research_papers")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(papers, 1);
    assert!(table_exists(pool.as_ref(), "office_pages").await.unwrap());
    let backups = fs::read_dir(&data_dir)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("data-before-folder-spaces-")
        })
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert!(backups[0].ends_with(".db"), "{backups:?}");

    // A Space the operator removes is not brought back by the next start.
    let background =
        rushdino_agent::background_processes::BackgroundProcesses::new(home.path().join("bg"));
    store.remove(&background, &app_space.id).await.unwrap();
    import_legacy_spaces(pool.as_ref(), &data_dir)
        .await
        .unwrap();
    assert_eq!(store.list().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_database_without_packages_is_marked_imported_without_a_backup() {
    let home = tempfile::tempdir().unwrap();
    let pool = db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    import_legacy_spaces(&pool, home.path()).await.unwrap();
    let marked: Option<String> =
        sqlx::query_scalar("SELECT source FROM space_legacy_imports WHERE source = 'packages'")
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert!(marked.is_some());
    let backups = fs::read_dir(home.path())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("data-before-folder-spaces-")
        })
        .count();
    assert_eq!(backups, 0);
}
