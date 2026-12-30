use super::context_source::ContextSource;
use rushdino_agent::{tool_registry::ConversationReads, ToolContext};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::Arc;
fn reader(pool: Arc<SqlitePool>) -> ContextSource {
    ContextSource {
        files: crate::spaces::SpaceStore::new(pool.clone(), Default::default()),
        pool,
        audio_transcriber: None,
    }
}
async fn execute(
    tool: &ContextSource,
    ctx: &ToolContext,
    args: Value,
) -> rushdino_common::Result<String> {
    let field = |key: &str| args[key].as_str().map(str::to_owned);
    tool.history(
        ctx,
        field("query"),
        field("message_id"),
        field("before_message_id"),
    )
    .await
}

use rushdino_agent::{caller::TurnAuthority, runtime_context::RootChat};
use rushdino_common::AppError;

fn context(channel: &str, actor: &str) -> ToolContext {
    ToolContext {
        actor_id: actor.into(),
        conversation_id: Some(format!("inbox-{actor}@channel-{channel}")),
        root_chat: Some(RootChat {
            session_id: None,
            conversation_id: format!("channel-{channel}"),
        }),
        ..Default::default()
    }
}

async fn setup() -> (tempfile::TempDir, Arc<SqlitePool>) {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    for statement in [
        "INSERT INTO bots (id, slug, display_name) VALUES ('00000000-0000-4000-8000-000000000011','sales','Sales'), ('00000000-0000-4000-8000-000000000019','other','Other')",
        "INSERT INTO channels (id,platform,external_chat_id,external_thread_id,kind,state,conversation_id) VALUES ('group','telegram','-100','','group','active','channel-group'), ('topic','telegram','-100','3','topic','active','channel-topic'), ('dm','telegram','5','','dm','active','channel-dm'), ('paused','telegram','-101','','group','paused','channel-paused')",
        "INSERT INTO channel_seats(channel_id,bot_id,role) VALUES ('group','00000000-0000-4000-8000-000000000011','lead'), ('topic','00000000-0000-4000-8000-000000000011','member'), ('dm','00000000-0000-4000-8000-000000000011','lead'), ('paused','00000000-0000-4000-8000-000000000011','lead')",
    ] { sqlx::query(statement).execute(pool.as_ref()).await.unwrap(); }
    for id in 1..=12 {
        sqlx::query("INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,sender_user_id,sender_name,text,state) VALUES (?1,'group','in',?2,'42','Alice',?3,'routed')")
            .bind(format!("m{id}")).bind(id.to_string()).bind(if id == 2 { "needle % literal".to_owned() } else if id == 3 { "x".repeat(800) } else if id == 4 { "Gửi báo giá mới".to_owned() } else { format!("message {id}") }).execute(pool.as_ref()).await.unwrap();
    }
    for statement in [
        "INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,sender_user_id,sender_name,text,state) VALUES ('other-topic','topic','in','13','42','Alice','private topic','routed')",
        "INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,sender_user_id,sender_name,text,state) VALUES ('held','group','in','14','42','Alice','held secret','held')",
        "INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,bot_id,text,state) VALUES ('pending','group','out','15','00000000-0000-4000-8000-000000000011','pending secret','pending')",
        "INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,bot_id,text,state) VALUES ('failed','group','out','16','00000000-0000-4000-8000-000000000011','failed secret','failed')",
        "INSERT INTO channel_participants(platform,platform_user_id,role) VALUES ('telegram','99','blocked')",
        "INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,sender_user_id,sender_name,text,state) VALUES ('blocked','group','in','17','99','Blocked','blocked secret','routed')",
    ] { sqlx::query(statement).execute(pool.as_ref()).await.unwrap(); }
    (dir, pool)
}

async fn call(tool: &ContextSource, ctx: &ToolContext, args: Value) -> Value {
    serde_json::from_str(&execute(tool, ctx, args).await.unwrap()).unwrap()
}

#[tokio::test]
async fn history_pages_only_published_current_channel_and_reads_exact_or_literal_search() {
    let (_dir, pool) = setup().await;
    let tool = reader(pool);
    let ctx = context("group", "00000000-0000-4000-8000-000000000011");
    let first = call(&tool, &ctx, json!({})).await;
    assert_eq!(first["untrusted"], true);
    assert_eq!(first["has_more"], true);
    assert_eq!(first["before_message_id"], "3");
    assert_eq!(first["messages"].as_array().unwrap().len(), 10);
    assert_eq!(first["messages"][0]["message_id"], "3");
    assert_eq!(first["messages"][0]["truncated"], true);
    assert_eq!(first["messages"][9]["message_id"], "12");
    let older = call(&tool, &ctx, json!({"before_message_id":"3"})).await;
    assert_eq!(older["has_more"], false);
    assert_eq!(older["messages"][0]["message_id"], "1");
    assert_eq!(older["messages"][1]["sender_name"], "Alice");
    let exact = call(&tool, &ctx, json!({"message_id":"3"})).await;
    assert_eq!(exact["messages"][0]["text"].as_str().unwrap().len(), 800);
    assert_eq!(exact["messages"][0]["truncated"], false);
    let search = call(&tool, &ctx, json!({"query":"%"})).await;
    assert_eq!(search["messages"].as_array().unwrap().len(), 1);
    assert_eq!(search["messages"][0]["message_id"], "2");
    let ascii_ci = call(&tool, &ctx, json!({"query":"NEEDLE %"})).await;
    assert_eq!(ascii_ci["messages"].as_array().unwrap().len(), 1);
    assert_eq!(ascii_ci["messages"][0]["message_id"], "2");
    let vn_ci = call(&tool, &ctx, json!({"query":"BÁO GIÁ"})).await;
    assert_eq!(vn_ci["messages"].as_array().unwrap().len(), 1);
    assert_eq!(vn_ci["messages"][0]["message_id"], "4");
    for id in ["13", "14", "15", "16", "17"] {
        assert!(
            call(&tool, &ctx, json!({"message_id":id})).await["messages"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    for args in [
        json!({"message_id":"2", "query":"needle"}),
        json!({"before_message_id":"0"}),
        json!({"message_id":"2x"}),
        json!({"query":" "}),
    ] {
        assert!(matches!(
            execute(&tool, &ctx, args).await,
            Err(AppError::Validation(_))
        ));
    }
}

#[tokio::test]
async fn history_requires_current_active_group_seat_and_channel_turn() {
    let (_dir, pool) = setup().await;
    let tool = reader(pool);
    let mut background = context("group", "00000000-0000-4000-8000-000000000011");
    background.turn = TurnAuthority::Background;
    for ctx in [
        context("group", "other"),
        context("dm", "00000000-0000-4000-8000-000000000011"),
        context("paused", "00000000-0000-4000-8000-000000000011"),
        ToolContext {
            actor_id: "00000000-0000-4000-8000-000000000011".into(),
            ..Default::default()
        },
        background,
    ] {
        assert!(matches!(
            execute(&tool, &ctx, json!({})).await,
            Err(AppError::Refused {
                code: "channel_history_not_available",
                ..
            })
        ));
    }
    assert_eq!(
        call(
            &tool,
            &context("topic", "00000000-0000-4000-8000-000000000011"),
            json!({})
        )
        .await["messages"][0]["text"],
        "private topic"
    );
}

#[tokio::test]
async fn only_group_and_topic_turns_are_offered_the_history() {
    let (_dir, pool) = setup().await;

    for (channel, group) in [("group", true), ("topic", true), ("dm", false)] {
        let mut ctx = context(channel, "00000000-0000-4000-8000-000000000011");
        ctx.channel_group =
            rushdino_agent::channel_turn::serves_channel_group(pool.as_ref(), &ctx).await;
        assert_eq!(ctx.channel_group, group, "{channel}");
    }
    assert!(
        !rushdino_agent::channel_turn::serves_channel_group(pool.as_ref(), &ToolContext::default())
            .await
    );
}
