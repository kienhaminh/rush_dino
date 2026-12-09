use serde_json::json;

use super::user_speaker;
use crate::observations::Provenance;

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
    use crate::dreaming::runs;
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
    // A deferred feedback turn and a running tool must hold their respective checkpoints.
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
    let gatherer = Gatherer {
        pool: &pool,
        jev: None,
        provider: &provider,
        model: "noop",
        dream_id: "dream",
        token_budget: 1000,
    };
    assert!(matches!(
        gatherer.run(Default::default()).await.unwrap(),
        Gathered::Deferred(_)
    ));
    let checkpoint = runs::checkpoint(&pool).await.unwrap();
    assert_eq!(checkpoint.message_rowid, HISTORY_PAGE_ROWS + 2);
    assert_eq!(checkpoint.tool_rowid, HISTORY_PAGE_ROWS + 2);
    sqlx::query("UPDATE tool_invocations SET status='succeeded' WHERE id='running'")
        .execute(&pool)
        .await
        .unwrap();
    // Remove the unavailable feedback turn so the next run can advance past it.
    sqlx::query("DELETE FROM messages WHERE id='feedback'")
        .execute(&pool)
        .await
        .unwrap();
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
}

#[tokio::test]
async fn gathering_defers_traffic_arriving_during_tool_processing() {
    use super::{Gathered, Gatherer};
    use crate::dreaming::runs;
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
    let gatherer = Gatherer {
        pool: &pool,
        jev: None,
        provider: &provider,
        model: "noop",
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
