use super::*;

#[tokio::test]
async fn fixtures_are_independent_and_reopening_keeps_data_and_validates_history() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("nested/data.db");
    let (memory, second, file) = tokio::join!(memory_pool(), memory_pool(), file_pool(&path));
    let (memory, second, file) = (memory.unwrap(), second.unwrap(), file.unwrap());
    for (pool, name) in [(&memory, "memory"), (&file, "file")] {
        sqlx::query("INSERT INTO claim_attributes(name,description,created_at) VALUES(?,?,'now')")
            .bind(name)
            .bind(name)
            .execute(pool)
            .await
            .unwrap();
    }
    let marked = |pool: SqlitePool| async move {
        sqlx::query_scalar::<_, String>(
            "SELECT name FROM claim_attributes WHERE name IN ('memory','file') ORDER BY name",
        )
        .fetch_all(&pool)
        .await
        .unwrap()
    };
    assert_eq!(marked(memory.clone()).await, ["memory"]);
    assert!(marked(second.clone()).await.is_empty());
    assert_eq!(marked(file.clone()).await, ["file"]);
    file.close().await;
    let reopened = file_pool(&path).await.unwrap();
    assert_eq!(marked(reopened.clone()).await, ["file"]);
    sqlx::query("UPDATE _sqlx_migrations SET checksum=X'00' WHERE version=(SELECT MIN(version) FROM _sqlx_migrations)")
        .execute(&reopened).await.unwrap();
    reopened.close().await;
    assert!(file_pool(&path).await.is_err());
    memory.close().await;
    second.close().await;
}
