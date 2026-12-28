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
async fn conflict_review_never_crosses_scopes_or_picks_a_winner() {
    let (_home, pool) = with_pin().await;
    for (id, scope, polarity) in [
        ("a", "general", "positive"),
        ("b", "general", "negative"),
        ("c", "space:one", "negative"),
        ("d", "general", "positive"),
    ] {
        sqlx::query("INSERT INTO derived_records(id,kind,subject,attribute,claim_scope,memory_scope,polarity,text,status,created_at,updated_at)
            VALUES(?1,'memory','user','coffee','global',?2,?3,?3,'active','now','now')")
            .bind(id).bind(scope).bind(polarity).execute(&pool).await.unwrap();
    }
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 2);
    let collisions = super::list_collisions(&pool).await.unwrap();
    assert_eq!(collisions.len(), 1);
    assert_eq!(collisions[0].differs, ["polarity"]);
    assert_eq!(super::tidy(&pool, "dream", 10).await.unwrap(), 0);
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
    assert_eq!((run.operations, run.tokens, run.observations), (1, 0, 0));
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
