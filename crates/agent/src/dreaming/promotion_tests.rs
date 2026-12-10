use super::*;

#[tokio::test]
async fn promotion_replay_retire_and_undo_preserve_memory_contract() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("test.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO spaces(id,name,path) VALUES('space','Space','/space')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_runs(id,trigger,status,started_at) VALUES('dream','manual','running','now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO observations(id,source_id,provenance,kind,content,created_at) VALUES('obs','source','user','feedback','use citations','now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO derived_records(id,kind,subject,attribute,claim_scope,memory_scope,polarity,text,evidence_json,status,version,created_at,updated_at) VALUES('memory','memory','s','a','global','project:space','positive','use citations','[\"obs\"]','active',1,'now','now')").execute(&pool).await.unwrap();
    let record = super::super::records::list(&pool)
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.id == "memory")
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    insert_proposal(&mut tx, "dream", &record).await.unwrap();
    insert_proposal(&mut tx, "dream", &record).await.unwrap();
    tx.commit().await.unwrap();
    let proposals = list(&pool).await.unwrap();
    assert_eq!(proposals.len(), 1);
    let id = &proposals[0].id;
    sqlx::query("UPDATE derived_records SET text='revised' WHERE id='memory'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        ensure_pending(&pool, id).await.is_err(),
        "a changed Memory cannot be published"
    );
    sqlx::query("UPDATE derived_records SET text='use citations' WHERE id='memory'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(finalize(&pool, id, "page.md", "revision").await.is_err());
    let status: String = sqlx::query_scalar("SELECT status FROM derived_records WHERE id='memory'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "active");
    sqlx::query("INSERT INTO knowledge_revisions(space_id,path,revision,content) VALUES('space','page.md','revision','page')").execute(&pool).await.unwrap();
    finalize(&pool, id, "page.md", "revision").await.unwrap();
    finalize(&pool, id, "page.md", "revision").await.unwrap();
    let status: String = sqlx::query_scalar("SELECT status FROM derived_records WHERE id='memory'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "retired");
    undo(&pool, id, "restore").await.unwrap();
    undo(&pool, id, "restore").await.unwrap();
    let (status, version): (String, i64) =
        sqlx::query_as("SELECT status,version FROM derived_records WHERE id='memory'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((status.as_str(), version), ("active", 3));
    let restored = super::super::records::list(&pool)
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.id == "memory")
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    insert_proposal(&mut tx, "dream", &restored).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        list(&pool).await.unwrap().len(),
        1,
        "undo suppresses an unchanged proposal"
    );
}
