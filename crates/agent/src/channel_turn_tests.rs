use super::*;

#[test]
fn a_channel_conversation_and_its_lanes_name_the_channel() {
    assert_eq!(channel_of_conversation("channel-abc"), Some("abc"));
    assert_eq!(
        channel_of_conversation("inbox-sales@channel-abc"),
        Some("abc")
    );
    assert_eq!(channel_of_conversation("desktop"), None);
    assert_eq!(channel_of_conversation("inbox-sales@desktop"), None);
    assert_eq!(channel_of_conversation("inbox-sales"), None);
    assert_eq!(channel_of_conversation("channel-"), None);
}

#[test]
fn a_channel_sender_round_trips() {
    let sender = channel_sender("abc");
    assert_eq!(sender, "channel:abc");
    assert_eq!(channel_of_sender(&sender), Some("abc"));
    assert_eq!(channel_of_sender("main"), None);
    assert_eq!(channel_of_sender("channel:"), None);
}

#[test]
fn an_empty_or_marked_answer_says_nothing() {
    assert!(is_no_reply("  "));
    assert!(is_no_reply("[no_reply]"));
    assert!(!is_no_reply("Hello"));
}

#[test]
fn the_card_comes_before_the_outside_text() {
    let input = channel_turn_input(Some("Platform: Telegram"), "hi");
    let card = input.find("Platform: Telegram").unwrap();
    let text = input.find("## Message\nhi").unwrap();
    assert!(card < text);
}

mod channel_tools {
    use std::sync::Arc;

    use async_trait::async_trait;
    use serde_json::{json, Value};
    use sqlx::SqlitePool;

    use super::super::*;
    use crate::{
        tool_contract::{Tool, ToolAvailability, ToolCategory, ToolContext, ToolMetadata},
        tool_registry::ToolRegistry,
    };

    struct Named(&'static str, bool);

    #[async_trait]
    impl Tool for Named {
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            "fake"
        }
        fn parameters(&self) -> Value {
            json!({})
        }
        fn metadata(&self) -> ToolMetadata {
            if self.1 {
                ToolMetadata::mcp("notes", self.0)
            } else {
                ToolMetadata::builtin(self.0, ToolCategory::Runtime, ToolAvailability::BaseBot)
            }
        }
        async fn execute_with_context(
            &self,
            _: &ToolContext,
            _: Value,
        ) -> rushdino_common::Result<String> {
            Ok(String::new())
        }
    }

    async fn pool() -> (tempfile::TempDir, Arc<SqlitePool>) {
        let dir = tempfile::tempdir().unwrap();
        let pool = Arc::new(
            rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
                .await
                .unwrap(),
        );
        for sql in [
            "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
             VALUES ('shop', 'telegram', '-100', 'group', 'Shop', 'active', 'channel-shop')",
            "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id, tools) \
             VALUES ('team', 'telegram', '-200', 'group', 'Team', 'active', 'channel-team', 'full')",
        ] {
            sqlx::query(sql).execute(pool.as_ref()).await.unwrap();
        }
        (dir, pool)
    }

    fn turn(conversation: &str, pool: Option<Arc<SqlitePool>>) -> ToolExecutionContext {
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            conversation_id: Some(conversation.to_owned()),
            run_pool: pool,
            ..Default::default()
        }
    }

    // Failure cases: a channel the operator never widened, or one the database cannot answer
    // for, gets every tool; a widened channel stays restricted.
    #[tokio::test]
    async fn only_a_stored_full_widens_a_channel() {
        let (_dir, pool) = pool().await;
        let pool_ref = Some(pool.as_ref());
        assert_eq!(
            channel_tools(pool_ref, "shop").await,
            ChannelTools::Restricted
        );
        assert_eq!(channel_tools(pool_ref, "team").await, ChannelTools::Full);
        assert_eq!(
            channel_tools(pool_ref, "gone").await,
            ChannelTools::Restricted
        );
        assert_eq!(channel_tools(None, "team").await, ChannelTools::Restricted);
        assert_eq!(ChannelTools::parse("full"), Some(ChannelTools::Full));
        assert_eq!(ChannelTools::parse("all"), None);

        let invalid = sqlx::query("UPDATE channels SET tools = 'all' WHERE id = 'shop'")
            .execute(pool.as_ref())
            .await;
        assert!(invalid.is_err(), "the column only holds restricted or full");
    }

    // Failure cases: a teammate's lane for a channel escapes the limit, an office turn is
    // limited, or a channel turn with no database to ask gets every tool.
    #[tokio::test]
    async fn every_turn_serving_a_restricted_channel_is_restricted() {
        let (_dir, pool) = pool().await;
        assert!(restricted_turn(&turn("channel-shop", Some(pool.clone()))).await);
        assert!(restricted_turn(&turn("inbox-sales@channel-shop", Some(pool.clone()))).await);
        assert!(!restricted_turn(&turn("channel-team", Some(pool.clone()))).await);
        assert!(!restricted_turn(&turn("desktop", Some(pool.clone()))).await);
        assert!(restricted_turn(&turn("channel-team", None)).await);
        assert!(!restricted_turn(&turn("desktop", None)).await);
    }

    // Failure cases: a shell, file or outside MCP tool survives the limit, or a talking tool
    // is lost.
    #[test]
    fn a_restricted_turn_keeps_only_the_talking_and_web_tools() {
        let tools: Vec<Arc<dyn Tool>> = [
            "bash",
            "read",
            "write",
            "memory",
            "browser",
            "channel_send",
            "message_agent",
            "web_fetch",
        ]
        .into_iter()
        .map(|name| Arc::new(Named(name, false)) as Arc<dyn Tool>)
        .collect();
        let external = Arc::new(ToolRegistry::new());
        external.register(Named("notes_write", true));
        let full = SessionToolContext::with_external(tools, external);

        let (_, scoped) = restrict(&full).for_turn(&ToolRegistry::new());
        let names: Vec<String> = scoped
            .active_definitions()
            .into_iter()
            .map(|definition| definition.name)
            .collect();
        assert_eq!(names, ["channel_send", "message_agent", "web_fetch"]);
        for name in &names {
            assert!(RESTRICTED_TOOLS.contains(&name.as_str()));
        }
    }
}
