use super::*;
use serde_json::json;

const YES: &str = " Đồng ý!\n";

async fn setup() -> (TaskStore, NewTask) {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES
            ('work','Work','session','now','now'),('other','Other','session','now','now');
         INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at)
            VALUES('run','assistant','running','work','test','p','m','now','now');
         INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES
            ('old','work','user','Old request','2026-01-01T00:00:00Z'),
            ('tool','work','tool','Private result','2026-01-01T00:01:00Z'),
            ('ask','work','user','Viết báo cáo','2026-01-01T00:02:00Z'),
            ('proposal','work','assistant','Bản tiếng Việt?','2026-01-01T00:03:00Z'),
            ('detail','work','user','Thêm bảng','2026-01-01T00:04:00Z'),
            ('other-chat','other','user','Private','2026-01-01T00:05:00Z'),
            ('plan','work','assistant','Báo cáo kèm bảng?','2026-01-01T00:06:00Z');",
    ).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES
            ('run','work','user',?,'2026-01-01T00:07:00Z'),
            ('later','work','user','Different request','2026-01-01T00:07:00Z')",
    )
    .bind(YES)
    .execute(&pool)
    .await
    .unwrap();
    let task = NewTask {
        origin: TaskOrigin {
            channel: "desktop".into(),
            conversation_id: "work".into(),
            account_id: None,
            thread_id: None,
            reply_bot_id: "luna".into(),
            requester_id: "local".into(),
            source_message_id: "run".into(),
        },
        objective_key: "review".into(),
        assignee_bot_id: "reviewer".into(),
        goal: "Review".into(),
        space_id: None,
        due_at: None,
    };
    (TaskStore::new(Arc::new(pool)), task)
}

#[tokio::test]
async fn freezes_prior_exchange_independently_of_brief_and_retry() {
    let (store, mut task) = setup().await;
    let child = store
        .delegate(
            task.clone(),
            Some("run"),
            Some(YES),
            Some("Omit tables"),
            media::Files::default(),
            TaskSpec {
                delivery: Some("chat"),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let parent = store
        .get(child.parent_task_id.as_ref().unwrap())
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE messages SET content='changed' WHERE id='plan'")
        .execute(store.pool.as_ref())
        .await
        .unwrap();
    task.objective_key = "second".into();
    let result = store
        .delegate(
            task.clone(),
            Some("run"),
            Some("changed"),
            None,
            media::Files::default(),
            TaskSpec {
                delivery: Some("unexpected.md"),
                ..Default::default()
            },
        )
        .await;
    assert!(matches!(result, Err(AppError::Conflict(_))));
    store
        .delegate(
            task,
            Some("run"),
            Some("changed"),
            None,
            media::Files::default(),
            None,
        )
        .await
        .unwrap();
    let snapshot = store.handoff(&parent).await.unwrap().unwrap();
    assert_eq!(snapshot.operator_message.as_deref(), Some(YES));
    assert_eq!(
        json!(snapshot.agreement.0),
        json!([
            {"role":"user","content":"Viết báo cáo"},
            {"role":"assistant","content":"Bản tiếng Việt?"},
            {"role":"user","content":"Thêm bảng"},
            {"role":"assistant","content":"Báo cáo kèm bảng?"}
        ])
    );
    assert!(store.handoff(&child).await.unwrap().is_none());
}

#[tokio::test]
async fn private_history_stops_at_home_exchange_and_never_follows_group_or_other_owner() {
    let (store, task) = setup().await;
    let mut db = store.pool.acquire().await.unwrap();
    let mut origin = task.origin;
    sqlx::query("UPDATE conversations SET source='desktop_peer' WHERE id='work'")
        .execute(&mut *db)
        .await
        .unwrap();
    assert!(capture(&mut db, &origin, Some(YES))
        .await
        .unwrap()
        .1
        .is_empty());
    sqlx::query(
        "INSERT INTO conversations(id,title,source,created_at,updated_at)
        VALUES('desktop-peer:luna','Peer','desktop_peer','now','now')",
    )
    .execute(&mut *db)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE messages SET conversation_id='desktop-peer:luna' WHERE conversation_id='work'",
    )
    .execute(&mut *db)
    .await
    .unwrap();
    origin.conversation_id = "desktop-peer:luna".into();
    assert_eq!(
        capture(&mut db, &origin, Some(YES)).await.unwrap().1.len(),
        2
    );
    sqlx::query("UPDATE conversations SET owner_id='other' WHERE id='desktop-peer:luna'")
        .execute(&mut *db)
        .await
        .unwrap();
    assert!(capture(&mut db, &origin, Some(YES))
        .await
        .unwrap()
        .1
        .is_empty());
    origin.channel = "group".into();
    let (message, prior) = capture(&mut db, &origin, Some(YES)).await.unwrap();
    assert!(message.is_none() && prior.is_empty());
}

#[tokio::test]
async fn a_board_receipt_is_not_a_proposal() {
    let (store, task) = setup().await;
    let mut db = store.pool.acquire().await.unwrap();
    sqlx::query("UPDATE messages SET content='Board · 1 ⏳' WHERE id='plan'")
        .execute(&mut *db)
        .await
        .unwrap();
    assert!(capture(&mut db, &task.origin, Some(YES))
        .await
        .unwrap()
        .1
        .is_empty());
}

#[tokio::test]
async fn omitted_delivery_without_operator_authority_stays_chat_only() {
    let (store, task) = setup().await;
    let child = store
        .delegate(
            task,
            Some("run"),
            Some(YES),
            Some("Analysis"),
            media::Files::default(),
            None,
        )
        .await
        .unwrap();
    let root = store
        .get(child.parent_task_id.as_ref().unwrap())
        .await
        .unwrap()
        .unwrap();
    let handoff = store.handoff(&root).await.unwrap().unwrap();
    assert!(!handoff.auto_delivery);
    assert!(handoff.delivery_path.is_none());
}
