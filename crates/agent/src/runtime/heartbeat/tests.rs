use super::*;
use crate::{agent_message_store::AgentMessageStore, conversation::ConversationManager};
use chrono::{Duration, Utc};
use std::sync::Arc;

#[tokio::test]
async fn losing_one_destination_blocks_only_its_own_check() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let now = Utc::now();
    let store = HeartbeatStore::new(pool.clone());
    let inbox = AgentMessageStore::new(Arc::new(pool.clone()));
    let conversations = ConversationManager::new(Arc::new(pool.clone()));
    sqlx::query("INSERT INTO bot_tasks(id,title,created_at,updated_at) VALUES('task','Task',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)")
        .execute(&pool).await.unwrap();
    for chat in ["a", "b"] {
        sqlx::query(
            "INSERT INTO conversations(id,title,source,created_at,updated_at)
                     VALUES(?,?,'desktop',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
        )
        .bind(chat)
        .bind(chat)
        .execute(&pool)
        .await
        .unwrap();
        store
            .create(CreateGoal {
                request_key: chat.into(),
                chat_id: chat.into(),
                task_id: "task".into(),
                request: "Check the assignment".into(),
                mode: "once".into(),
                condition: "unassigned".into(),
                wake_at: now,
            })
            .await
            .unwrap();
    }
    assert_eq!(store.enqueue_due(&inbox, now, 8).await.unwrap(), 2);
    let messages: Vec<String> = sqlx::query_scalar(
        "SELECT h.message_id FROM task_follow_up_checks h
            JOIN task_follow_ups g ON g.id=h.goal_id ORDER BY g.chat_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(store.for_message(&messages[0]).await.unwrap().is_some());
    sqlx::query("UPDATE conversations SET archived_at=CURRENT_TIMESTAMP WHERE id='a'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(!store
        .finish(&conversations, &messages[0], "{}", Some("stale"), now, true)
        .await
        .unwrap());
    assert!(store
        .finish(
            &conversations,
            &messages[1],
            "{}",
            Some("report"),
            now,
            true
        )
        .await
        .unwrap());
    assert_eq!(
        store
            .enqueue_due(&inbox, now + Duration::days(2), 8)
            .await
            .unwrap(),
        0
    );
    let blocked: (String, String) = sqlx::query_as(
        "SELECT g.blocker,h.state FROM task_follow_ups g
        JOIN task_follow_up_checks h ON h.goal_id=g.id WHERE g.chat_id='a' AND g.status='waiting_input'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(blocked, ("chat_unavailable".into(), "blocked".into()));
    let delivered: Vec<String> =
        sqlx::query_scalar("SELECT conversation_id FROM user_notifications")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(delivered, ["b"]);
}

#[tokio::test]
async fn durable_receipts_reject_stale_results_and_publish_once() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("heartbeat.db"))
        .await
        .unwrap();
    let now = Utc::now();
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('chat','Chat','desktop',?,?)").bind(now.to_rfc3339()).bind(now.to_rfc3339()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO bot_tasks(id,title,created_at,updated_at) VALUES('task','Task',?,?)")
        .bind(now.to_rfc3339())
        .bind(now.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
    let store = HeartbeatStore::new(pool.clone());
    let inbox = AgentMessageStore::new(Arc::new(pool.clone()));
    let conversations = ConversationManager::new(Arc::new(pool.clone()));
    let create = CreateGoal {
        request_key: "request".into(),
        chat_id: "chat".into(),
        task_id: "task".into(),
        request: "Check task".into(),
        mode: "once".into(),
        condition: "unassigned".into(),
        wake_at: now,
    };
    let goal = store.create(create.clone()).await.unwrap();
    assert_eq!(store.create(create.clone()).await.unwrap().id, goal.id);
    assert_eq!(store.enqueue_due(&inbox, now, 10).await.unwrap(), 1);
    assert_eq!(store.enqueue_due(&inbox, now, 10).await.unwrap(), 0);
    let first: String =
        sqlx::query_scalar("SELECT message_id FROM task_follow_up_checks WHERE goal_id=?")
            .bind(&goal.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    store
        .reschedule("chat", &goal.id, now + Duration::hours(1))
        .await
        .unwrap();
    assert!(!store
        .finish(&conversations, &first, "{}", Some("stale"), now, true)
        .await
        .unwrap());
    assert_eq!(store.create(create).await.unwrap().id, goal.id);
    assert_eq!(
        store
            .enqueue_due(&inbox, now + Duration::hours(2), 10)
            .await
            .unwrap(),
        1
    );
    let second: String = sqlx::query_scalar(
        "SELECT message_id FROM task_follow_up_checks WHERE goal_id=? ORDER BY generation DESC LIMIT 1",
    )
    .bind(&goal.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(store
        .finish(
            &conversations,
            &second,
            "{}",
            Some("unassigned"),
            now + Duration::hours(2),
            true
        )
        .await
        .unwrap());
    assert!(!store
        .finish(
            &conversations,
            &second,
            "{}",
            Some("duplicate"),
            now + Duration::hours(2),
            true
        )
        .await
        .unwrap());
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM user_notifications WHERE conversation_id='chat'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn disabled_work_recovers_once_and_recurring_reports_only_changes() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("recovery.db"))
        .await
        .unwrap();
    let now = Utc::now();
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('chat','Chat','desktop',?,?)")
        .bind(now.to_rfc3339()).bind(now.to_rfc3339()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO bot_tasks(id,title,created_at,updated_at) VALUES('task','Task',?,?)")
        .bind(now.to_rfc3339())
        .bind(now.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
    let store = HeartbeatStore::new(pool.clone());
    let inbox = AgentMessageStore::new(Arc::new(pool.clone()));
    let conversations = ConversationManager::new(Arc::new(pool.clone()));
    assert!(store.enabled().await.unwrap());
    let goal = store
        .create(CreateGoal {
            request_key: "recurring".into(),
            chat_id: "chat".into(),
            task_id: "task".into(),
            request: "Follow task".into(),
            mode: "until_assigned".into(),
            condition: "unassigned".into(),
            wake_at: now,
        })
        .await
        .unwrap();
    assert_eq!(store.enqueue_due(&inbox, now, 10).await.unwrap(), 1);
    let old: String =
        sqlx::query_scalar("SELECT message_id FROM task_follow_up_checks WHERE goal_id=?")
            .bind(&goal.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    store.set_enabled("chat", false).await.unwrap();
    store.set_enabled("chat", true).await.unwrap();
    assert!(!store
        .finish(&conversations, &old, "{}", Some("stale"), now, false)
        .await
        .unwrap());
    let later = now + Duration::hours(8);
    let other = HeartbeatStore::new(pool.clone());
    let (a, b) = tokio::join!(
        store.enqueue_due(&inbox, later, 10),
        other.enqueue_due(&inbox, later, 10)
    );
    assert_eq!(a.unwrap() + b.unwrap(), 1);
    let first: String = sqlx::query_scalar(
        "SELECT message_id FROM task_follow_up_checks WHERE goal_id=? ORDER BY generation DESC LIMIT 1",
    )
    .bind(&goal.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(store
        .finish(
            &conversations,
            &first,
            "{}",
            Some("still unassigned"),
            later,
            false
        )
        .await
        .unwrap());
    assert_eq!(
        store
            .enqueue_due(&inbox, later + Duration::hours(1), 10)
            .await
            .unwrap(),
        1
    );
    let second: String = sqlx::query_scalar(
        "SELECT message_id FROM task_follow_up_checks WHERE goal_id=? ORDER BY generation DESC LIMIT 1",
    )
    .bind(&goal.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(store
        .finish(
            &conversations,
            &second,
            "{}",
            Some("still unassigned again"),
            later + Duration::hours(1),
            false
        )
        .await
        .unwrap());
    let notifications: i64 =
        sqlx::query_scalar("SELECT count(*) FROM user_notifications WHERE conversation_id='chat'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(notifications, 1);
}

#[tokio::test]
async fn reviews_share_the_hour_and_timers_remain_precise() {
    use chrono::TimeZone;

    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("boundaries.db"))
        .await
        .unwrap();
    let time = |hour, minute, second| {
        Utc.with_ymd_and_hms(2026, 12, 11, hour, minute, second)
            .unwrap()
    };
    let stamp = time(10, 0, 0).to_rfc3339();
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('chat','Chat','desktop',?,?)")
        .bind(&stamp).bind(&stamp).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO bot_tasks(id,title,created_at,updated_at) VALUES('task','Task',?,?)")
        .bind(&stamp)
        .bind(&stamp)
        .execute(&pool)
        .await
        .unwrap();
    let store = HeartbeatStore::new(pool.clone());
    let inbox = AgentMessageStore::new(Arc::new(pool.clone()));
    let conversations = ConversationManager::new(Arc::new(pool.clone()));
    assert_eq!(next_review(time(10, 5, 0)), time(11, 0, 0));
    assert_eq!(next_review(time(10, 59, 59)), time(11, 0, 0));
    for (key, created) in [("early", time(10, 5, 0)), ("late", time(10, 59, 59))] {
        store
            .create(CreateGoal {
                request_key: key.into(),
                chat_id: "chat".into(),
                task_id: "task".into(),
                request: "Follow".into(),
                mode: "until_assigned".into(),
                condition: "assigned".into(),
                wake_at: next_review(created),
            })
            .await
            .unwrap();
    }
    store
        .create(CreateGoal {
            request_key: "timer".into(),
            chat_id: "chat".into(),
            task_id: "task".into(),
            request: "Check".into(),
            mode: "once".into(),
            condition: "unassigned".into(),
            wake_at: time(10, 45, 0),
        })
        .await
        .unwrap();
    assert_eq!(
        store
            .enqueue_due(&inbox, time(10, 44, 59), 10)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        store
            .enqueue_due(&inbox, time(10, 45, 0), 10)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .enqueue_due(&inbox, time(10, 59, 59), 10)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        store.enqueue_due(&inbox, time(11, 0, 0), 10).await.unwrap(),
        2
    );
    let timer: (String, String) = sqlx::query_as("SELECT h.goal_id, h.message_id FROM task_follow_up_checks h JOIN task_follow_ups g ON g.id=h.goal_id WHERE g.request_key='timer'")
        .fetch_one(&pool).await.unwrap();
    store
        .retry(&timer.1, "unavailable", time(11, 10, 0))
        .await
        .unwrap();
    assert_eq!(
        store
            .enqueue_due(&inbox, time(11, 9, 59), 10)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        store
            .enqueue_due(&inbox, time(11, 10, 0), 10)
            .await
            .unwrap(),
        1
    );
    let receipts = store.recent_checks("chat").await.unwrap();
    let receipt = receipts
        .iter()
        .find(|item| item.goal_id == timer.0)
        .unwrap();
    assert_eq!(receipt.due_at, time(10, 45, 0).to_rfc3339());
    assert_eq!(receipt.queued_at, time(10, 45, 0).to_rfc3339());
    assert_eq!(receipt.attempt, 2);
    let first: String = sqlx::query_scalar("SELECT h.message_id FROM task_follow_up_checks h JOIN task_follow_ups g ON g.id=h.goal_id WHERE g.request_key='early'")
        .fetch_one(&pool).await.unwrap();
    assert!(store
        .finish(&conversations, &first, "{}", None, time(11, 4, 0), false)
        .await
        .unwrap());
    let deadline: String =
        sqlx::query_scalar("SELECT wake_at FROM task_follow_ups WHERE request_key='early'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        chrono::DateTime::parse_from_rfc3339(&deadline)
            .unwrap()
            .with_timezone(&Utc),
        time(12, 0, 0)
    );
}

#[tokio::test]
async fn desktop_peer_check_delivers_once_and_blocks_when_peer_disabled() {
    use crate::agent_message_store::{insert_structured, SendMessageOptions};
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let now = Utc::now();
    sqlx::query("INSERT INTO bots(id,slug) VALUES('11111111-1111-4111-8111-111111111111','peer'),('22222222-2222-4222-8222-222222222222','other')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO bot_tasks(id,title,created_at,updated_at) VALUES('task','Task',?,?)")
        .bind(now.to_rfc3339())
        .bind(now.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    insert_structured(
        &mut conn,
        SendMessageOptions {
            id: Some("request".into()),
            from: "operator".into(),
            to: "11111111-1111-4111-8111-111111111111".into(),
            content: "Check task".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    drop(conn);
    let store = HeartbeatStore::new(pool.clone());
    let inbox = AgentMessageStore::new(Arc::new(pool.clone()));
    let conversations = ConversationManager::new(Arc::new(pool.clone()));
    let input = CreateGoal {
        request_key: format!(
            "peer-v1:{}",
            serde_json::to_string(&(
                "request",
                rushdino_common::digest::sha256_null_delimited(&[
                    "request",
                    "task",
                    "once",
                    "unassigned",
                    "Check task"
                ])
            ))
            .unwrap()
        ),
        chat_id: "desktop-peer:11111111-1111-4111-8111-111111111111".into(),
        task_id: "task".into(),
        request: "Check task".into(),
        mode: "once".into(),
        condition: "unassigned".into(),
        wake_at: now,
    };
    let goal = store.create(input.clone()).await.unwrap();
    assert_eq!(store.enqueue_due(&inbox, now, 10).await.unwrap(), 1);
    let message: String =
        sqlx::query_scalar("SELECT message_id FROM task_follow_up_checks WHERE goal_id=?")
            .bind(&goal.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(store
        .finish(&conversations, &message, "{}", Some("Notice"), now, false)
        .await
        .unwrap());
    assert!(!store
        .finish(
            &conversations,
            &message,
            "{}",
            Some("Duplicate"),
            now,
            false
        )
        .await
        .unwrap());
    let delivered: Vec<(String, String)> =
        sqlx::query_as("SELECT conversation_id,content FROM messages WHERE role='assistant'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        delivered,
        [(
            "desktop-peer:11111111-1111-4111-8111-111111111111".into(),
            "Notice".into()
        )]
    );
    let second = store
        .create(CreateGoal {
            request_key: "second".into(),
            ..input
        })
        .await
        .unwrap();
    assert_eq!(store.enqueue_due(&inbox, now, 10).await.unwrap(), 1);
    let missing: String =
        sqlx::query_scalar("SELECT message_id FROM task_follow_up_checks WHERE goal_id=?")
            .bind(&second.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!store
        .finish(
            &conversations,
            &missing,
            "{}",
            Some("No source"),
            now,
            false
        )
        .await
        .unwrap());
    let blocker: Option<String> =
        sqlx::query_scalar("SELECT blocker FROM task_follow_ups WHERE id=?")
            .bind(&second.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(blocker.as_deref(), Some("operator_request_unavailable"));
    let third = store
        .create(CreateGoal {
            request_key: "third".into(),
            chat_id: "desktop-peer:11111111-1111-4111-8111-111111111111".into(),
            task_id: "task".into(),
            request: "Check task".into(),
            mode: "once".into(),
            condition: "unassigned".into(),
            wake_at: now,
        })
        .await
        .unwrap();
    sqlx::query("UPDATE bots SET inbox_enabled=0 WHERE id='11111111-1111-4111-8111-111111111111'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(store.enqueue_due(&inbox, now, 10).await.unwrap(), 0);
    let state: (String, Option<String>) =
        sqlx::query_as("SELECT status,blocker FROM task_follow_ups WHERE id=?")
            .bind(third.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        state,
        ("waiting_input".into(), Some("chat_unavailable".into()))
    );
}
