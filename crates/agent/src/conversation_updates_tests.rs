use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use super::*;

#[tokio::test]
async fn snapshot_watermark_survives_concurrent_commit_and_rollback() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let mut snapshot = ConversationUpdateReader::begin(&pool, "local", "desktop")
        .await
        .unwrap();
    let watermark = snapshot.head;
    let mut writer = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('after','desktop','assistant','published','2026-11-14T00:00:00Z')")
        .execute(&mut *writer).await.unwrap();
    sqlx::query("INSERT INTO trace_message_links(message_id,conversation_id,trace_id,created_at) VALUES('after','desktop','trace-after','now')")
        .execute(&mut *writer).await.unwrap();
    writer.commit().await.unwrap();
    assert!(snapshot.page(None, 100).await.unwrap().messages.is_empty());
    assert!(snapshot
        .changes(watermark)
        .await
        .unwrap()
        .upserts
        .is_empty());
    drop(snapshot);
    let mut updates = ConversationUpdateReader::begin(&pool, "local", "desktop")
        .await
        .unwrap();
    let changed = updates.changes(watermark).await.unwrap();
    assert_eq!(changed.upserts.len(), 1);
    assert_eq!(changed.upserts[0].message.id, "after");
    assert_eq!(
        changed.upserts[0].message.trace_id.as_deref(),
        Some("trace-after")
    );
    let committed = updates.head;
    drop(updates);
    let mut writer = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("DELETE FROM messages WHERE id='after'")
        .execute(&mut *writer)
        .await
        .unwrap();
    writer.rollback().await.unwrap();
    let mut updates = ConversationUpdateReader::begin(&pool, "local", "desktop")
        .await
        .unwrap();
    assert_eq!(updates.head, committed);
    assert!(updates
        .changes(committed)
        .await
        .unwrap()
        .removed_message_ids
        .is_empty());
    assert_eq!(
        updates.page(None, 100).await.unwrap().messages[0]
            .message
            .id,
        "after"
    );
}

async fn counted_work(
    reader: &mut ConversationUpdateReader<'_>,
    before: Option<&DisplayOrder>,
) -> (usize, usize) {
    let counter = Arc::new(AtomicUsize::new(0));
    let observed = counter.clone();
    reader
        .tx
        .lock_handle()
        .await
        .unwrap()
        .set_progress_handler(1, move || {
            observed.fetch_add(1, Ordering::Relaxed);
            true
        });
    let page = reader.page(before, 10).await.unwrap();
    assert_eq!(page.messages.len(), 10);
    let page_ops = counter.swap(0, Ordering::Relaxed);
    let changed = reader.changes(reader.head).await.unwrap();
    assert!(changed.upserts.is_empty());
    assert!(!changed.state_changed);
    let idle_ops = counter.load(Ordering::Relaxed);
    reader
        .tx
        .lock_handle()
        .await
        .unwrap()
        .remove_progress_handler();
    (page_ops, idle_ops)
}

#[tokio::test]
async fn history_and_idle_work_do_not_scale_with_transcript_length_or_equal_timestamp_offset() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let mut measurements = Vec::new();
    for size in [100, 10_000] {
        sqlx::query("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<?) INSERT INTO messages(id,conversation_id,role,content,created_at) SELECT ?||x,'desktop','user','body','2026-11-14T00:00:00Z' FROM n")
            .bind(size).bind(format!("batch-{size}-")).execute(&pool).await.unwrap();
        sqlx::query("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<?) INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) SELECT ?||x,'desktop','r','progress','body','2026-11-14T00:00:00Z' FROM n")
            .bind(size).bind(format!("progress-{size}-")).execute(&pool).await.unwrap();
        let mut reader = ConversationUpdateReader::begin(&pool, "local", "desktop")
            .await
            .unwrap();
        // The same early rowid lies behind many newer equal-timestamp rows in the second case.
        for stream in [0, 1] {
            let before = DisplayOrder {
                created_at_text: "2026-11-14T00:00:00Z".into(),
                stream,
                position: "80".into(),
            };
            measurements.push(counted_work(&mut reader, Some(&before)).await);
        }
    }
    for stream in [0, 1] {
        let (short_page, short_idle) = measurements[stream];
        let (long_page, long_idle) = measurements[stream + 2];
        assert!(
            long_page < short_page * 2,
            "page SQLite instructions grew with history: {measurements:?}"
        );
        assert!(
            long_idle < short_idle * 2,
            "idle SQLite instructions grew with history: {measurements:?}"
        );
    }
}

#[tokio::test]
async fn batched_changes_and_finish_return_all_message_and_run_updates() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let initial = ConversationUpdateReader::begin(&pool, "local", "desktop")
        .await
        .unwrap();
    let watermark = initial.head;
    initial.finish().await.unwrap();

    sqlx::query(
        "INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) \
         VALUES('run-batch-1','assistant','running','desktop','t1','p','m','2026-11-14T00:00:01Z','2026-11-14T00:00:01Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO messages(id,conversation_id,role,content,created_at) \
         VALUES('m-b1','desktop','user','hi','2026-11-14T00:00:01Z'), \
               ('m-b2','desktop','assistant','hello','2026-11-14T00:00:02Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) \
         VALUES('n-b1','desktop','run-batch-1','progress','working','2026-11-14T00:00:03Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO trace_message_links(message_id,conversation_id,trace_id,created_at) \
         VALUES('m-b2','desktop','trace-b2','2026-11-14T00:00:02Z')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let mut updates = ConversationUpdateReader::begin(&pool, "local", "desktop")
        .await
        .unwrap();
    let delta = updates.changes(watermark).await.unwrap();
    updates.finish().await.unwrap();

    assert!(delta.state_changed);
    assert_eq!(delta.run_upserts.len(), 1);
    assert_eq!(delta.run_upserts[0].id, "run-batch-1");
    let upsert_ids: Vec<&str> = delta
        .upserts
        .iter()
        .map(|entry| entry.message.id.as_str())
        .collect();
    assert_eq!(upsert_ids, ["m-b1", "m-b2", "notification:n-b1"]);
    assert_eq!(
        delta.upserts[1].message.trace_id.as_deref(),
        Some("trace-b2")
    );
}
