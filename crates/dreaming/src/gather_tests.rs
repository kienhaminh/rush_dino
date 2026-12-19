use serde_json::json;

use super::user_speaker;
use rushdino_agent::observations::Provenance;

#[test]
fn a_desktop_message_is_the_users_except_what_it_quotes() {
    let speaker = user_speaker("Use English from now on.\n> Bob: use Spanish");
    assert_eq!(speaker.provenance, Provenance::User);
    assert_eq!(speaker.own, "Use English from now on.");
    assert_eq!(speaker.quotes, ["Bob: use Spanish"]);
}

#[test]
fn a_json_message_without_a_sender_is_the_users() {
    let speaker = user_speaker(&json!({"tool": "read", "args": {"path": "a"}}).to_string());
    assert_eq!(speaker.provenance, Provenance::User);
}

#[tokio::test]
async fn gathering_pages_resume_and_leave_new_traffic_for_the_next_run() {
    use super::{Gathered, Gatherer, HISTORY_PAGE_ROWS};
    use crate::runs;
    use rushdino_providers::{CompletionsProvider, Provider};

    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_runs (id,trigger,status,started_at) VALUES ('dream','manual','running','now')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO conversations (id,title,kind,source,created_at,updated_at) VALUES ('in','in','user','desktop','now','now'), ('out','out','user','telegram','now','now')")
        .execute(&pool).await.unwrap();
    for i in 0..(HISTORY_PAGE_ROWS + 2) {
        sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?1,'in','assistant','hello','now')")
            .bind(format!("m{i}")).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO tool_invocations (id,tool_call_id,conversation_id,agent_id,provider,model,selection_source,tool_name,status,task_excerpt,arguments_excerpt,judge_status,created_at) VALUES (?1,?1,'in','main','test','test','test','test','succeeded','','','skipped','now')")
            .bind(format!("t{i}")).execute(&pool).await.unwrap();
    }
    // A deferred feedback turn is queued while a running tool holds its checkpoint.
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('feedback','in','user','Please improve this','now'), ('outside','out','assistant','outside','now')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO tool_invocations (id,tool_call_id,conversation_id,agent_id,provider,model,selection_source,tool_name,status,task_excerpt,arguments_excerpt,judge_status,created_at) VALUES ('running','running','in','main','test','test','test','test','running','','','skipped','9999-01-01T00:00:00Z'), ('outside','outside','out','main','test','test','test','test','succeeded','','','skipped','now')")
        .execute(&pool).await.unwrap();
    // Simulate traffic arriving during the first checkpoint commit.
    sqlx::query("CREATE TRIGGER traffic AFTER UPDATE ON dream_checkpoints WHEN NOT EXISTS (SELECT 1 FROM messages WHERE id='late') BEGIN INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('late','in','assistant','late','now'); END")
        .execute(&pool).await.unwrap();
    let provider = Provider::OpenRouter(CompletionsProvider::new(
        "http://127.0.0.1:9".into(),
        "noop".into(),
        None,
        Some("openrouter".into()),
    ));
    let choice = rushdino_agent::background_model::BackgroundChoice {
        provider: std::sync::Arc::new(provider),
        provider_name: "openrouter".into(),
        profile_id: None,
        model: "noop".into(),
    };
    let judge = crate::judge::DreamJudge::new(None, None, &choice.provider, "noop");
    let routes = crate::routing::DreamRoutes::single_for_test("main", &choice, judge);
    let gatherer = Gatherer {
        pool: &pool,
        routes: &routes,
        dream_id: "dream",
        token_budget: 1000,
    };
    assert!(matches!(
        gatherer.run(Default::default()).await.unwrap(),
        Gathered::Done
    ));
    let checkpoint = runs::checkpoint(&pool).await.unwrap();
    assert_eq!(checkpoint.message_rowid, HISTORY_PAGE_ROWS + 3);
    assert_eq!(checkpoint.tool_rowid, HISTORY_PAGE_ROWS + 2);
    sqlx::query("UPDATE tool_invocations SET status='succeeded' WHERE id='running'")
        .execute(&pool)
        .await
        .unwrap();
    let pending: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM dream_judge_retries WHERE stage='gather' AND item_key='feedback'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending, 1);
    assert!(matches!(
        gatherer.run(checkpoint).await.unwrap(),
        Gathered::Done
    ));
    let checkpoint = runs::checkpoint(&pool).await.unwrap();
    let late: i64 = sqlx::query_scalar("SELECT rowid FROM messages WHERE id='late'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(checkpoint.message_rowid, late);
    assert_eq!(checkpoint.tool_rowid, HISTORY_PAGE_ROWS + 3);

    // A later dream retries the persisted item once even with no new messages.
    runs::finish(&pool, "dream", crate::DreamStatus::Completed, None)
        .await
        .unwrap();
    let run = runs::begin(&pool).await.unwrap();
    let next_judge = crate::judge::DreamJudge::new(None, None, &choice.provider, "noop");
    let next_routes = crate::routing::DreamRoutes::single_for_test("main", &choice, next_judge);
    let next = Gatherer {
        dream_id: &run.id,
        routes: &next_routes,
        ..gatherer
    };
    assert!(matches!(
        next.run(checkpoint).await.unwrap(),
        Gathered::Done
    ));
    let last_dream: String = sqlx::query_scalar(
        "SELECT last_dream FROM dream_judge_retries WHERE stage='gather' AND item_key='feedback'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(last_dream, run.id);
}

#[tokio::test]
async fn gathering_defers_traffic_arriving_during_tool_processing() {
    use super::{Gathered, Gatherer};
    use crate::runs;
    use rushdino_providers::{CompletionsProvider, Provider};

    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_runs (id,trigger,status,started_at) VALUES ('dream','manual','running','now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO conversations (id,title,kind,source,created_at,updated_at) VALUES ('in','in','user','desktop','now','now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('first','in','assistant','hello','now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO tool_invocations (id,tool_call_id,conversation_id,agent_id,provider,model,selection_source,tool_name,status,task_excerpt,arguments_excerpt,judge_status,created_at) VALUES ('tool','tool','in','main','test','test','test','test','succeeded','','','skipped','now')").execute(&pool).await.unwrap();
    sqlx::query("CREATE TRIGGER traffic AFTER UPDATE ON dream_checkpoints WHEN NEW.tool_rowid > 0 AND NOT EXISTS (SELECT 1 FROM messages WHERE id='late') BEGIN INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('late','in','assistant','late','now'); END").execute(&pool).await.unwrap();
    let provider = Provider::OpenRouter(CompletionsProvider::new(
        "http://127.0.0.1:9".into(),
        "noop".into(),
        None,
        Some("openrouter".into()),
    ));
    let choice = rushdino_agent::background_model::BackgroundChoice {
        provider: std::sync::Arc::new(provider),
        provider_name: "openrouter".into(),
        profile_id: None,
        model: "noop".into(),
    };
    let judge = crate::judge::DreamJudge::new(None, None, &choice.provider, "noop");
    let routes = crate::routing::DreamRoutes::single_for_test("main", &choice, judge);
    let gatherer = Gatherer {
        pool: &pool,
        routes: &routes,
        dream_id: "dream",
        token_budget: 1000,
    };
    assert!(matches!(
        gatherer.run(Default::default()).await.unwrap(),
        Gathered::Done
    ));
    let first = runs::checkpoint(&pool).await.unwrap();
    assert_eq!(first.message_rowid, 1);
    assert!(matches!(gatherer.run(first).await.unwrap(), Gathered::Done));
    assert_eq!(runs::checkpoint(&pool).await.unwrap().message_rowid, 2);
}

#[tokio::test]
async fn peer_inbox_attribution_requires_a_matching_operator_receipt() {
    use super::{label, Logged, LOGGED_COLUMNS};

    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
        .await
        .unwrap();
    for (id, kind, source) in [
        ("inbox-writer", "agent", "agent"),
        ("inbox-writer@telegram-dm:writer:1:2", "agent", "agent"),
        ("inbox-writer@telegram-dm:other:1:2", "agent", "agent"),
        ("inbox-writer@telegram-dm:writer:3:4", "agent", "agent"),
        ("telegram-dm:writer:3:4", "user", "desktop"),
        ("telegram-dm:writer:1:2", "user", "telegram_dm"),
        ("telegram-dm:other:1:2", "user", "telegram_dm"),
    ] {
        sqlx::query("INSERT INTO conversations (id,title,kind,source,created_at,updated_at) VALUES (?1,?1,?2,?3,'now','now')").bind(id).bind(kind).bind(source).execute(&pool).await.unwrap();
    }
    for (id, sender, target, root, queue, lane, kind, reply, expected) in [
        (
            "home",
            "operator",
            "writer",
            None,
            "writer",
            "inbox-writer",
            "request",
            None,
            true,
        ),
        (
            "dm",
            "operator",
            "writer",
            Some("telegram-dm:writer:1:2"),
            "writer@telegram-dm:writer:1:2",
            "inbox-writer@telegram-dm:writer:1:2",
            "request",
            None,
            true,
        ),
        (
            "teammate",
            "other",
            "writer",
            None,
            "writer",
            "inbox-writer",
            "request",
            None,
            false,
        ),
        (
            "wrong_target",
            "operator",
            "other",
            None,
            "other",
            "inbox-writer",
            "request",
            None,
            false,
        ),
        (
            "wrong_root",
            "operator",
            "writer",
            Some("telegram-dm:other:1:2"),
            "writer@telegram-dm:other:1:2",
            "inbox-writer@telegram-dm:other:1:2",
            "request",
            None,
            false,
        ),
        (
            "wrong_source",
            "operator",
            "writer",
            Some("telegram-dm:writer:3:4"),
            "writer@telegram-dm:writer:3:4",
            "inbox-writer@telegram-dm:writer:3:4",
            "request",
            None,
            false,
        ),
        (
            "reply",
            "operator",
            "writer",
            None,
            "writer",
            "inbox-writer",
            "request",
            Some("previous"),
            false,
        ),
        (
            "other_kind",
            "operator",
            "writer",
            None,
            "writer",
            "inbox-writer",
            "deliverable",
            None,
            false,
        ),
    ] {
        sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,created_at,queue_key,root_chat_conversation_id,kind,reply_to_message_id) VALUES (?1,?2,?3,'original words','now',?4,?5,?6,?7)")
            .bind(id).bind(sender).bind(target).bind(queue).bind(root).bind(kind).bind(reply).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?1,?2,'user','original words plus appended task material','now')")
            .bind(format!("inbox-user:{id}")).bind(lane).execute(&pool).await.unwrap();
        let row = sqlx::query(&format!(
            "SELECT {LOGGED_COLUMNS} FROM messages WHERE id=?1"
        ))
        .bind(format!("inbox-user:{id}"))
        .fetch_one(&pool)
        .await
        .unwrap();
        let logged = Logged::from_row(&row).unwrap();
        let lines = label(&[logged]);
        assert_eq!(lines[0].provenance == Provenance::User, expected, "{id}");
        assert_eq!(
            lines[0].text,
            if expected {
                "original words"
            } else {
                "original words plus appended task material"
            },
            "{id}"
        );
    }
}

#[tokio::test]
async fn personal_pin_source_is_not_gathered_and_later_feedback_loses_private_context() {
    use super::{Gatherer, Logged};
    use rushdino_agent::pinned_instructions::{
        NewPin, PinScope, PinnedInstructions, TrustedPinSource,
    };
    use rushdino_providers::{CompletionsProvider, Provider};
    use std::sync::Arc;

    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    PinnedInstructions::new(pool.clone(), 2000)
        .create_scoped(
            NewPin {
                text: "A private instruction".into(),
                ..Default::default()
            },
            TrustedPinSource {
                bot_id: "alice".into(),
                message_id: "receipt".into(),
                conversation_id: "chat".into(),
            },
            PinScope::Personal("alice".into()),
        )
        .await
        .unwrap();
    sqlx::query("INSERT INTO conversations(id,title,kind,source,created_at,updated_at) VALUES ('chat','chat','user','desktop','now','now')").execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES ('inbox-user:receipt','chat','user','A private instruction','now'), ('reply','chat','assistant','A private instruction','now'), ('later','chat','user','The answer was too long','now')").execute(pool.as_ref()).await.unwrap();
    let provider = Provider::OpenRouter(CompletionsProvider::new(
        "http://127.0.0.1:9".into(),
        "noop".into(),
        None,
        Some("openrouter".into()),
    ));
    let choice = rushdino_agent::background_model::BackgroundChoice {
        provider: std::sync::Arc::new(provider),
        provider_name: "openrouter".into(),
        profile_id: None,
        model: "noop".into(),
    };
    let judge = crate::judge::DreamJudge::new(None, None, &choice.provider, "noop");
    let routes = crate::routing::DreamRoutes::single_for_test("main", &choice, judge);
    let gatherer = Gatherer {
        pool: &pool,
        routes: &routes,
        dream_id: "dream",
        token_budget: 1000,
    };
    let logged = |id: &str, rowid, content: &str| Logged {
        rowid,
        id: id.into(),
        conversation_id: "chat".into(),
        role: "user".into(),
        content: content.into(),
        tool_calls: None,
        from_agent: false,
    };
    assert!(gatherer
        .feedback_turn(&logged("inbox-user:receipt", 1, "A private instruction"))
        .await
        .unwrap()
        .is_none());
    let turn = gatherer
        .feedback_turn(&logged("later", 3, "The answer was too long"))
        .await
        .unwrap()
        .unwrap();
    assert!(turn.private_context);
    assert_eq!(turn.messages.len(), 1);
    assert_eq!(turn.messages[0].content, "The answer was too long");
}

#[tokio::test]
async fn deleted_bot_feedback_is_skipped_without_retrying() {
    use super::{Gathered, Gatherer};
    use rushdino_providers::{CompletionsProvider, Provider};

    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query("INSERT INTO dream_runs (id,trigger,status,started_at) VALUES ('dream','manual','running','now')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO conversations (id,title,kind,source,created_at,updated_at) VALUES ('inbox-deleted-bot','deleted','agent','desktop_peer','now','now')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('ask-1','inbox-deleted-bot','user','Write a poem','now'), ('reply-1','inbox-deleted-bot','assistant','Here is a poem','now'), ('feedback-1','inbox-deleted-bot','user','Make it shorter','now')")
        .execute(&pool)
        .await
        .unwrap();
    let provider = Provider::OpenRouter(CompletionsProvider::new(
        "http://127.0.0.1:9".into(),
        "noop".into(),
        None,
        Some("openrouter".into()),
    ));
    let choice = rushdino_agent::background_model::BackgroundChoice {
        provider: std::sync::Arc::new(provider),
        provider_name: "openrouter".into(),
        profile_id: None,
        model: "noop".into(),
    };
    let judge = crate::judge::DreamJudge::new(None, None, &choice.provider, "noop");
    let routes = crate::routing::DreamRoutes::single_for_test("main", &choice, judge);
    let gatherer = Gatherer {
        pool: &pool,
        routes: &routes,
        dream_id: "dream",
        token_budget: 1000,
    };
    assert!(matches!(
        gatherer.run(Default::default()).await.unwrap(),
        Gathered::Done
    ));
    let retries: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM dream_judge_retries WHERE stage='gather' AND item_key='feedback-1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(retries, 0);
}
