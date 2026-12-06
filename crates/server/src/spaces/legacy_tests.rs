use super::*;

use std::fs;
use std::sync::Arc;

use rushdino_common::db;

use crate::spaces::SpaceStore;

const OLD_TABLES: &str = "
CREATE TABLE build_repos (id TEXT PRIMARY KEY, name TEXT, path TEXT, created_at TEXT);
CREATE TABLE build_sessions (id TEXT PRIMARY KEY, title TEXT, repo_id TEXT, repo_path TEXT,
    base_branch TEXT, branch_name TEXT, conversation_id TEXT, mission_id TEXT, status TEXT,
    summary TEXT, created_at TEXT);
CREATE TABLE build_threads (id TEXT, session_id TEXT, name TEXT, position INTEGER, created_at TEXT);
CREATE TABLE build_runs (id TEXT, session_id TEXT, agent_id TEXT, status TEXT, summary TEXT,
    started_at TEXT);
CREATE TABLE research_projects (id TEXT PRIMARY KEY, name TEXT, path TEXT, created_at TEXT);
CREATE TABLE research_experiments (id TEXT PRIMARY KEY, project_id TEXT, title TEXT,
    hypothesis TEXT, command TEXT, branch_name TEXT, conversation_id TEXT, status TEXT,
    summary TEXT, created_at TEXT);
CREATE TABLE research_runs (id TEXT, experiment_id TEXT, label TEXT, status TEXT, metrics TEXT,
    created_at TEXT);
CREATE TABLE research_papers (id TEXT, project_id TEXT, title TEXT, source TEXT, url TEXT,
    quote TEXT, created_at TEXT);
CREATE TABLE design_files (id TEXT, name TEXT, path TEXT, conversation_id TEXT, mission_id TEXT,
    created_at TEXT);
CREATE TABLE office_pages (id TEXT PRIMARY KEY, title TEXT);
";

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
    let design = home.path().join("work/Landing");
    for dir in [&app, &thesis, &design] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(design.join("Hero.svg"), "<svg/>").unwrap();

    sqlx::raw_sql(OLD_TABLES)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let inserts = [
        format!("INSERT INTO build_repos VALUES ('r1', 'App', '{}', '2026-01-01')", app.display()),
        "INSERT INTO build_sessions VALUES ('s1', 'Fix login', 'r1', '', 'main', 'build/fix', \
         'c-s1', 'm-s1', 'done', 'Login fixed', '2026-01-02')"
            .to_owned(),
        "INSERT INTO build_threads VALUES ('t1', 's1', 'Backend', 0, '2026-01-02')".to_owned(),
        "INSERT INTO build_runs VALUES ('b1', 's1', 'coder', 'done', 'tests pass', '2026-01-02')"
            .to_owned(),
        format!("INSERT INTO research_projects VALUES ('p1', 'Thesis', '{}', '2026-01-01')", thesis.display()),
        "INSERT INTO research_experiments VALUES ('e1', 'p1', 'Baseline', 'h', 'run.sh', 'orx/e1', \
         'c-e1', 'done', 'ok', '2026-01-03')"
            .to_owned(),
        "INSERT INTO research_runs VALUES ('x1', 'e1', 'seed 1', 'done', '{\"acc\":0.9}', '2026-01-03')"
            .to_owned(),
        "INSERT INTO research_papers VALUES ('pa1', 'p1', 'Attention', 'NeurIPS', \
         'https://arxiv.org/abs/1706.03762', 'all you need', '2026-01-04')"
            .to_owned(),
        format!("INSERT INTO design_files VALUES ('d1', 'Landing', '{}', 'c-d1', 'design-d1', '2026-01-05')", design.display()),
        "INSERT INTO office_pages VALUES ('o1', 'Kept page')".to_owned(),
        "INSERT INTO mission_folders (mission_id, folder, space_id) VALUES ('m-s1', '/x', 'r1')"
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
    assert_eq!(
        names,
        ["App", "Thesis", "work"]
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

    let thesis_space = spaces.iter().find(|s| s.name == "Thesis").unwrap();
    let results = store.results(&thesis_space.id).await.unwrap();
    let kinds: Vec<&str> = results.iter().map(|r| r.kind.as_str()).collect();
    assert_eq!(kinds, ["link", "chat"]);
    assert!(results[1].summary.contains("acc"));

    // The design folder became a canvas of its parent's Space, with its chat kept.
    assert!(home.path().join("work/Landing.canvas/Hero.svg").is_file());
    let work = spaces.iter().find(|s| s.name == "work").unwrap();
    let runtime = rushdino_agent::AgentRuntime::new(pool.clone());
    let canvas = store
        .detail(&runtime, &work.id, "Landing.canvas")
        .await
        .unwrap();
    assert_eq!(canvas.file.conversation_id, "c-d1");
    assert_eq!(canvas.file.mission_id, "design-d1");

    // Memory scoped to the old project now names its Space.
    let scoped: Option<String> =
        sqlx::query_scalar("SELECT space_id FROM mission_folders WHERE mission_id = 'm-s1'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(scoped.as_deref(), Some(app_space.id.as_str()));

    for table in IMPORTED_TABLES {
        assert!(
            !table_exists(pool.as_ref(), table).await.unwrap(),
            "{table} kept"
        );
    }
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
        .count();
    assert_eq!(backups, 1);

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
