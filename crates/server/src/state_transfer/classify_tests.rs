use super::*;

#[tokio::test]
async fn every_table_of_the_schema_has_a_class() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
        .await
        .unwrap();
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' AND name <> '_sqlx_migrations' ORDER BY name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let unclassified: Vec<&String> = tables
        .iter()
        .filter(|table| class_of(table).is_none() && !is_full_text(table))
        .collect();
    assert!(
        unclassified.is_empty(),
        "classify these tables in state_transfer/classify.rs (what moves to another server): \
         {unclassified:?}"
    );
    let stale: Vec<&str> = TABLES
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| !tables.iter().any(|table| table == name))
        .collect();
    assert!(stale.is_empty(), "no longer in the schema: {stale:?}");
    for (table, column) in PATH_COLUMNS {
        let present: bool = sqlx::query_scalar(&format!(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name = '{column}')"
        ))
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(present, "{table}.{column} is not in the schema");
    }
}

#[test]
fn every_folder_init_makes_has_a_class() {
    let dir = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(dir.path()).unwrap();
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        let known = CARRIED_DIRS.contains(&name.as_str())
            || SERVER_ONLY_ENTRIES.contains(&name.as_str())
            || ["config.toml", "credentials.toml"].contains(&name.as_str());
        assert!(known, "classify `{name}` in state_transfer/classify.rs");
    }
}

#[test]
fn full_text_shadow_tables_go_with_their_index() {
    assert!(is_full_text("messages_fts"));
    assert!(is_full_text("messages_fts_data"));
    assert!(!is_full_text("messages"));
    assert!(!is_full_text("messages_ftsx"));
}
