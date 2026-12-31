/// A store with one dream and active pin `pin` on "response language".
async fn with_pin() -> (tempfile::TempDir, sqlx::SqlitePool) {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    for statement in [
        "INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'completed', 'now')",
        "INSERT INTO pinned_instructions (id, text, original_text, attribute, created_at, updated_at) VALUES ('pin', 'reply vietnamese pls', 'reply vietnamese pls', 'response language', 'now', 'v0')",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    (home, pool)
}

async fn apply_pin_change(pool: &sqlx::SqlitePool, id: &str, operation: &str, text: &str) {
    use rushdino_agent::pinned_instructions::{self as pins, PinEdit};
    let mut tx = pool.begin().await.unwrap();
    let before = pins::snapshot_in(&mut tx, "pin").await.unwrap();
    let edit = if operation == "pin_retire" {
        PinEdit::Retire
    } else {
        PinEdit::Rephrase { text }
    };
    pins::edit_in(&mut tx, &before, edit).await.unwrap();
    let after = pins::snapshot_in(&mut tx, "pin").await.unwrap();
    let mut change = super::DreamChange::new("dream", operation, "applied");
    change.id = id.to_owned();
    change.pin_id = Some("pin".into());
    change.detail =
        serde_json::json!({"undo":{"pins":[before],"versions":{"pin":after.updated_at}}});
    super::store::insert_change(&mut tx, &change).await.unwrap();
    tx.commit().await.unwrap();
}
async fn pin_row(pool: &sqlx::SqlitePool) -> (String, String, Option<String>, Option<String>) {
    sqlx::query_as(
        "SELECT text, original_text, removed_at, superseded_by FROM pinned_instructions WHERE id='pin'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_pin_rephrase_and_retire_keep_the_users_words_and_undo_restores_them() {
    let (_home, pool) = with_pin().await;
    apply_pin_change(&pool, "rephrase", "pin_rephrase", "Reply in Vietnamese.").await;
    let rephrased = pin_row(&pool).await;
    assert_eq!(
        (rephrased.0.as_str(), rephrased.1.as_str()),
        ("Reply in Vietnamese.", "reply vietnamese pls")
    );
    super::undo(&pool, "rephrase", "unclear").await.unwrap();
    assert_eq!(pin_row(&pool).await.0, "reply vietnamese pls");
    let again = super::undo(&pool, "rephrase", "unclear").await.unwrap_err();
    assert!(again.to_string().contains("undone"), "{again}");

    // A retire stops delivery but keeps the text readable.
    apply_pin_change(&pool, "retire", "pin_retire", "reply vietnamese pls").await;
    let retired = pin_row(&pool).await;
    assert!(retired.2.is_some(), "{retired:?}");
    assert_eq!(retired.0, "reply vietnamese pls");

    // Undo never restores a pin while another is active on its key.
    sqlx::query("INSERT INTO pinned_instructions (id, text, original_text, attribute, created_at, updated_at) VALUES ('newer', 'Reply in English.', 'Reply in English.', 'response language', 'now', 'now')")
        .execute(&pool).await.unwrap();
    let clash = super::undo(&pool, "retire", "wrong").await.unwrap_err();
    assert!(clash.to_string().contains("active on"), "{clash}");
    assert!(pin_row(&pool).await.2.is_some(), "the retire stays");
}

#[tokio::test]
async fn undo_refuses_a_pin_superseded_since() {
    let (_home, pool) = with_pin().await;
    apply_pin_change(&pool, "rephrase", "pin_rephrase", "Reply in Vietnamese.").await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "UPDATE pinned_instructions SET superseded_by='newer', updated_at='later' WHERE id='pin'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO pinned_instructions (id, text, original_text, attribute, created_at, updated_at) VALUES ('newer', 'Reply in English.', 'Reply in English.', 'response language', 'now', 'now')")
        .execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let error = super::undo(&pool, "rephrase", "wrong").await.unwrap_err();
    assert!(error.to_string().contains("changed since"), "{error}");
    assert_eq!(pin_row(&pool).await.3.as_deref(), Some("newer"));
}

#[tokio::test]
async fn maintenance_respects_scope_instructions_and_undo() {
    let (_home, pool) = with_pin().await;
    for channel in ["a", "b"] {
        sqlx::query("INSERT INTO channels(id,platform,external_chat_id,kind,state,conversation_id) VALUES(?1,'telegram',?1,'group','active',?1)")
            .bind(channel).execute(&pool).await.unwrap();
    }
    for (id, channel, kind) in [
        ("a1", "a", "lesson"),
        ("a2", "a", "lesson"),
        ("b1", "b", "lesson"),
        ("i1", "a", "instruction"),
        ("i2", "a", "instruction"),
    ] {
        sqlx::query("INSERT INTO channel_memory_items(id,channel_id,kind,text,created_at,updated_at) VALUES(?1,?2,?3,'private chat','now','now')")
            .bind(id).bind(channel).bind(kind).execute(&pool).await.unwrap();
    }
    let note = "private lesson ".repeat(30);
    let doubled = format!("{note}\n\n{note}");
    sqlx::query("INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at) VALUES('n','owner','general',?1,'fixture','now')")
        .bind(&doubled).execute(&pool).await.unwrap();
    for id in ["g1", "g2"] {
        sqlx::query("INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at) VALUES(?1,'owner','conversation:group:a',?2,'operator:group:'||?1,'now')")
            .bind(id).bind(&doubled).execute(&pool).await.unwrap();
    }
    assert_eq!(super::tidy(&pool, "dream", 1).await.unwrap(), 1);
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 1);
    let items: Vec<String> = sqlx::query_scalar("SELECT id FROM channel_memory_items ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(items, ["a1", "b1", "i1", "i2"]);
    assert_eq!(pin_row(&pool).await.0, "reply vietnamese pls");
    let changes = super::changelog(&pool, 10).await.unwrap();
    assert_eq!(changes.iter().filter(|c| c.undoable).count(), 2);
    let journal = super::journal(&pool, 10).await.unwrap();
    assert!(!serde_json::to_string(&journal).unwrap().contains("private"));
    for change in journal {
        super::undo(&pool, &change.id, "wrong").await.unwrap();
    }
    let restored: String = sqlx::query_scalar("SELECT content FROM memory_lessons WHERE id='n'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(restored, doubled);
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 0);
}

#[tokio::test]
async fn only_one_dream_runs_and_a_stopped_one_is_marked() {
    let (_home, pool) = with_pin().await;
    let first = crate::runs::begin(&pool).await.unwrap();
    assert!(matches!(
        crate::runs::begin(&pool).await,
        Err(rushdino_common::AppError::Conflict(_))
    ));
    crate::runs::interrupt_stale(&pool).await.unwrap();
    assert_eq!(
        crate::runs::get(&pool, &first.id).await.unwrap().status,
        "interrupted"
    );
}

/// Changes to the retired store stay readable, and never offer an undo that cannot work.
#[tokio::test]
async fn changes_from_the_retired_store_are_history_only() {
    let (_home, pool) = with_pin().await;
    sqlx::query(
        "INSERT INTO dream_changes(id,dream_id,operation,record_id,text,detail_json,status,created_at,decided_at)
         VALUES('old','dream','rephrase','note','New wording',
           '{\"undo\":{\"restore\":[{\"id\":\"note\",\"text\":\"Old wording\"}],\"versions\":{\"note\":2}}}','applied','now','now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let entry = super::changelog(&pool, 10)
        .await
        .unwrap()
        .into_iter()
        .find(|entry| entry.id == "old")
        .unwrap();
    assert_eq!(entry.previous_text.as_deref(), Some("Old wording"));
    assert_eq!(entry.record_id.as_deref(), Some("note"));
    assert!(!entry.undoable);
    assert!(matches!(
        super::undo(&pool, "old", "wrong").await,
        Err(rushdino_common::AppError::Conflict(_))
    ));
}

#[tokio::test]
async fn lesson_cleanup_respects_owner_and_rejects_stale_undo() {
    let (_home, pool) = with_pin().await;
    for (id, owner, scope) in [
        ("a", "bot1", "general"),
        ("b", "bot1", "general"),
        ("c", "bot2", "general"),
        ("d", "bot1", "space:one"),
    ] {
        sqlx::query(
            "INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at)
            VALUES(?1,?2,?3,'same','fixture','now')",
        )
        .bind(id)
        .bind(owner)
        .bind(scope)
        .execute(&pool)
        .await
        .unwrap();
    }
    let dreamer = crate::Dreamer::new(std::sync::Arc::new(pool.clone()));
    let run = dreamer.run(Default::default()).await.unwrap();
    assert_eq!(run.status, "completed", "{run:?}");
    assert_eq!((run.operations, run.tokens), (1, 0));
    let change = super::journal(&pool, 1).await.unwrap().remove(0);
    assert_eq!(change.detail["lessonId"], "b");
    sqlx::query("UPDATE memory_lessons SET version=version+1, content='changed' WHERE id='b'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        super::undo(&pool, &change.id, "wrong").await,
        Err(rushdino_common::AppError::Conflict(_))
    ));
    assert!(super::changelog(&pool, 10)
        .await
        .unwrap()
        .iter()
        .all(|entry| !entry.undoable));
    assert_eq!(
        dreamer.run(Default::default()).await.unwrap().status,
        "skipped"
    );
}

#[tokio::test]
async fn expiry_is_explicit_reversible_and_respects_instructions() {
    let (_home, pool) = with_pin().await;
    sqlx::query(
        "INSERT INTO memory_lessons(id,scope,owner,content,provenance,updated_at,expires_at) VALUES
        ('stale','general','bot','private deadline','source','2000','2001-01-01T01:00:00+01:00'),
        ('old','general','bot','evergreen','source','2000',NULL),
        ('future','general','bot','temporary','source','2000','2999-01-01T00:00:00Z'),
        ('group','conversation:group:g','bot','instruction','operator:group:g','2000','2001-01-01T00:00:00Z')",
    ).execute(&pool).await.unwrap();
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 1);
    let change = super::journal(&pool, 1).await.unwrap().remove(0);
    assert_eq!(change.detail["lessonId"], "stale");
    assert_eq!(change.detail["expired"], true);
    assert!(!serde_json::to_string(&change).unwrap().contains("private"));
    let before: String = sqlx::query_scalar(
        "SELECT expires_at FROM memory_lesson_versions WHERE id='stale' AND version=1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(before, "2001-01-01T01:00:00+01:00");
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 0);
    for _ in 0..2 {
        let undone = super::undo(&pool, &change.id, "wrong").await.unwrap();
        assert_eq!(undone.status, "undone");
    }
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 0);
    let restored: i64 = sqlx::query_scalar(
        "SELECT version FROM memory_lessons WHERE id='stale' AND removed_at IS NULL
           AND expires_at IS NULL AND content='private deadline' AND provenance='source'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(restored, 3);
}

#[tokio::test]
async fn dedup_keeps_source_history_and_distinct_conditions() {
    let (_home, pool) = with_pin().await;
    for (id, content, model, tool, expiry) in [
        ("a", "Use Foo\nnow", None, None, None),
        ("b", "  Use Foo\r\nnow ", None, None, None),
        ("c", "Use Foo\nnow", Some("m"), None, None),
        ("d", "Use Foo\nnow", None, Some("t"), None),
        (
            "e",
            "Use Foo\nnow",
            None,
            None,
            Some("2999-01-01T00:00:00Z"),
        ),
        ("f", "Use foo\nnow", None, None, None),
        ("g", "Never use Foo\nnow", None, None, None),
        ("h", "Use  Foo\nnow", None, None, None),
    ] {
        sqlx::query(
            "INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at,model_id,tool_name,expires_at)
             VALUES(?1,'writer','general',?2,'source:'||?1,'now',?3,?4,?5)",
        ).bind(id).bind(content).bind(model).bind(tool).bind(expiry).execute(&pool).await.unwrap();
    }
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 1);
    let change = super::journal(&pool, 1).await.unwrap().remove(0);
    assert_eq!(change.detail["kept"], "a");
    assert_eq!(change.detail["lessonId"], "b");
    let source: String = sqlx::query_scalar(
        "SELECT provenance FROM memory_lesson_versions WHERE id='b' AND version=1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(source, "source:b");
    super::undo(&pool, &change.id, "wrong").await.unwrap();
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 0);
}

#[tokio::test]
async fn compact_only_whole_repeated_notes() {
    let (_home, pool) = with_pin().await;
    let body = "Gửi bản tóm tắt mỗi sáng. ".repeat(10);
    let tripled = format!("{body}\n\n{body}\n\n{body}");
    sqlx::query(
        "INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at) VALUES
         ('a','writer','general',?1,'one','now'),
         ('b','writer','general',?1||'Except on weekends.','two','now')",
    )
    .bind(&tripled)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 1);
    let compacted: String = sqlx::query_scalar("SELECT content FROM memory_lessons WHERE id='a'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(compacted, body);
    let shown = super::changelog(&pool, 10)
        .await
        .unwrap()
        .into_iter()
        .find(|entry| entry.operation == "rephrase")
        .unwrap();
    assert_eq!(shown.record_id.as_deref(), Some("a"));
    assert_eq!(shown.text.as_deref(), Some(body.as_str()));
    assert_eq!(shown.previous_text.as_deref(), Some(tripled.as_str()));
    let change = super::journal(&pool, 1).await.unwrap().remove(0);
    super::undo(&pool, &change.id, "wrong").await.unwrap();
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 0);
}

#[tokio::test]
async fn duplicate_undo_never_revives_a_changed_or_forgotten_lesson() {
    let (_home, pool) = with_pin().await;
    sqlx::query(
        "INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at) VALUES
         ('a','writer','general','first','one','now'), ('b','writer','general','first','two','now'),
         ('c','writer','general','second','one','now'), ('d','writer','general','second','two','now')",
    ).execute(&pool).await.unwrap();
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 2);
    assert_eq!(
        super::changelog(&pool, 10)
            .await
            .unwrap()
            .iter()
            .filter(|c| c.undoable)
            .count(),
        2
    );
    sqlx::query(
        "UPDATE memory_lessons SET version=version+1,
         content=CASE WHEN id='a' THEN 'edited' ELSE content END,
         removed_at=CASE WHEN id='c' THEN 'later' END WHERE id IN ('a','c')",
    )
    .execute(&pool)
    .await
    .unwrap();
    for change in super::journal(&pool, 10).await.unwrap() {
        assert!(matches!(
            super::undo(&pool, &change.id, "wrong").await,
            Err(rushdino_common::AppError::Conflict(_))
        ));
    }
    assert!(super::changelog(&pool, 10)
        .await
        .unwrap()
        .iter()
        .all(|c| !c.undoable));
    let active: Vec<String> =
        sqlx::query_scalar("SELECT content FROM memory_lessons WHERE removed_at IS NULL")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(active, ["edited"]);
}

#[tokio::test]
#[ignore = "local maintenance timing with up to 11,000 persisted lessons"]
async fn long_term_maintenance_benchmark() {
    use std::time::Instant;
    for unique in [100_i64, 1_000, 10_000] {
        let (_home, pool) = with_pin().await;
        // Distinct sources repeat the first preference, as repeated feedback would.
        sqlx::query(
            "WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<?1+1000)
             INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at)
             SELECT printf('%05d',n),'writer','general',
                 'Preferred delivery time for project '||CASE WHEN n>?1 THEN 1 ELSE n END,
                 'feedback:'||n,'2026-01-01T00:00:00Z' FROM ids",
        )
        .bind(unique)
        .execute(&pool)
        .await
        .unwrap();
        let start = Instant::now();
        let mut archived = 0;
        for _ in 0..10 {
            archived += super::tidy(&pool, "dream", 100).await.unwrap();
        }
        let elapsed = start.elapsed();
        assert_eq!(archived, 1000);
        let idle = Instant::now();
        for _ in 0..3 {
            assert_eq!(super::tidy(&pool, "dream", 100).await.unwrap(), 0);
        }
        let idle_mean = idle.elapsed() / 3;
        let counts: (i64, i64, i64) = sqlx::query_as(
            "SELECT count(*),count(DISTINCT content),(SELECT count(*) FROM dream_changes)
             FROM memory_lessons WHERE removed_at IS NULL",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(counts, (unique, unique, 1000));
        eprintln!(
            "active={unique} archived={archived} cleanup={elapsed:?} idle_mean={idle_mean:?}"
        );
    }
}
