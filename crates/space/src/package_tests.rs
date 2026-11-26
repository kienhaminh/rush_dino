use std::fs;

use rushdino_common::{db, AppError};
use serde_json::{json, Value};

use crate::{
    install_package_from_source, load_package, load_packages_from_dir, remove_package_dir,
    Space, SpaceLedger,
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

    let (installed, pkg_dir) = install_package_from_source(
        src.path().to_str().unwrap(),
        spaces_dir.path(),
    )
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
    assert!(load_packages_from_dir(spaces_dir.path()).unwrap().is_empty());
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
    assert!(matches!(load_package(src.path()), Err(AppError::Validation(_))));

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
    assert_eq!(catalog.len(), 1);
    assert_eq!(catalog[0].id, "build");
    assert_eq!(catalog[0].source, "builtin:build");

    let spaces_dir = tempfile::tempdir().unwrap();
    let (pkg, pkg_dir) = install_package_from_source("builtin:build", spaces_dir.path())
        .await
        .expect("install builtin:build");
    assert_eq!(pkg.id(), "build");
    assert_eq!(pkg.version(), Some("0.2.0"));
    assert!(!pkg.migrations().is_empty());
    assert_eq!(pkg.skills().len(), 1);
    assert_eq!(pkg.skills()[0].name, "build-workflow");
    assert_eq!(pkg.screens().len(), 1);
    assert_eq!(pkg.screens()[0].route, "/spaces/build");
    assert!(pkg_dir.ends_with("build"));
}
