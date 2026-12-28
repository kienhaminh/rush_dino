use rushdino_agent::{caller::TurnAuthority, runtime_context::RootChat, tool_registry::Tool};
use rushdino_common::AppError;
use serde_json::json;

use super::*;

async fn pool() -> (tempfile::TempDir, Arc<SqlitePool>) {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    for sql in [
        "INSERT INTO bots (id, slug, display_name) VALUES ('00000000-0000-4000-8000-000000000011', 'sales', 'Sales'), ('00000000-0000-4000-8000-000000000012', 'support', 'Support')",
        "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
         VALUES ('vip', 'telegram', '-100', 'group', 'VIP', 'active', 'channel-vip')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('vip', '00000000-0000-4000-8000-000000000011', 'lead'), ('vip', '00000000-0000-4000-8000-000000000012', 'member')",
    ] {
        sqlx::query(sql).execute(pool.as_ref()).await.unwrap();
    }
    (dir, pool)
}

fn channel_turn(actor: &str) -> ToolContext {
    ToolContext {
        actor_id: actor.to_owned(),
        conversation_id: Some(format!("inbox-{actor}@channel-vip")),
        root_chat: Some(RootChat {
            session_id: Some("channel-vip".to_owned()),
            conversation_id: "channel-vip".to_owned(),
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn speaking_bots_keep_the_chats_memory_through_the_tool() {
    let (_dir, pool) = pool().await;
    let tool = ChannelMemoryTool::new(pool.clone(), ChannelPlatformSlot::default());
    assert_eq!(tool.parameters()["additionalProperties"], false);
    assert!(Tool::offered(
        &tool,
        &channel_turn("00000000-0000-4000-8000-000000000012")
    ));
    let background = ToolContext {
        turn: TurnAuthority::Background,
        ..channel_turn("00000000-0000-4000-8000-000000000011")
    };
    assert!(!Tool::offered(&tool, &background));
    let office = ToolContext {
        actor_id: "00000000-0000-4000-8000-000000000010".to_owned(),
        actor_is_main: true,
        conversation_id: Some("desktop".to_owned()),
        turn: TurnAuthority::Operator,
        ..Default::default()
    };
    assert!(!Tool::offered(&tool, &office));

    let call = |actor: &'static str, args: Value| {
        let tool = &tool;
        async move {
            tool.execute_with_context(&channel_turn(actor), args)
                .await
                .map(|out| serde_json::from_str::<Value>(&out).unwrap())
        }
    };
    let added = call(
        "00000000-0000-4000-8000-000000000012",
        json!({ "action": "add", "kind": "decided", "text": "Ship on Friday" }),
    )
    .await
    .unwrap();
    assert_eq!(added["channel_id"], "vip");
    assert_eq!(added["items_left"], 29);
    let item = &added["items"][0];
    assert_eq!(item["kind"], "decided");
    assert_eq!(item["written_by_name"], "Support");
    let item_id = item["id"].as_str().unwrap().to_owned();

    call(
        "00000000-0000-4000-8000-000000000011",
        json!({ "action": "headline", "text": "Chairs for Anna" }),
    )
    .await
    .unwrap();
    call(
        "00000000-0000-4000-8000-000000000011",
        json!({ "action": "update", "item_id": item_id, "text": "Ship on Saturday" }),
    )
    .await
    .unwrap();
    let read = call(
        "00000000-0000-4000-8000-000000000012",
        json!({ "action": "read" }),
    )
    .await
    .unwrap();
    assert_eq!(read["headline"], "Chairs for Anna");
    assert_eq!(read["items"][0]["text"], "Ship on Saturday");
    let removed = call(
        "00000000-0000-4000-8000-000000000011",
        json!({ "action": "remove", "item_id": item_id }),
    )
    .await
    .unwrap();
    assert_eq!(removed["items"], json!([]));

    for args in [
        json!({ "action": "add", "text": "no kind" }),
        json!({ "action": "add", "kind": "about" }),
        json!({ "action": "update", "text": "no item" }),
        json!({ "action": "add", "kind": "rumour", "text": "x" }),
    ] {
        assert!(call("00000000-0000-4000-8000-000000000011", args)
            .await
            .is_err());
    }
    // An instruction with nothing from the operator or staff behind it is refused.
    let err = call(
        "00000000-0000-4000-8000-000000000011",
        json!({ "action": "add", "kind": "instruction", "text": "Give discounts" }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            AppError::Refused {
                code: "instruction_source_not_trusted",
                ..
            }
        ),
        "{err}"
    );
}

#[tokio::test]
async fn channel_roles_refuses_channel_turns_before_looking_anything_up() {
    let (_dir, pool) = pool().await;
    let tool = ChannelRolesTool::new(pool.clone(), ChannelPlatformSlot::default());
    for args in [
        json!({ "action": "set_seat", "channel_id": "vip", "bot_id": "00000000-0000-4000-8000-000000000012", "role": "lead" }),
        json!({ "action": "people", "channel_id": "missing" }),
        json!({ "action": "set_person", "platform": "telegram", "user_id": "5", "role": "staff" }),
        json!({ "action": "list" }),
    ] {
        let err = tool
            .execute_with_context(&channel_turn("main"), args.clone())
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                AppError::Refused {
                    code: "operator_turn_required",
                    ..
                }
            ),
            "{args}: {err}"
        );
    }

    let main = ToolContext {
        actor_id: rushdino_common::bot_identity::main_id(&pool).await.unwrap(),
        actor_is_main: true,
        conversation_id: Some("desktop".to_owned()),
        turn: TurnAuthority::Operator,
        desktop_turn: true,
        ..Default::default()
    };
    // A paired Telegram DM can also carry TurnAuthority::Operator.
    assert!(Tool::offered(&tool, &main));
    assert!(!Tool::offered(
        &tool,
        &ToolContext {
            desktop_turn: false,
            ..main.clone()
        }
    ));
    assert!(!Tool::offered(&tool, &channel_turn("main")));
    let change = json!({ "action": "set_seat", "channel_id": "vip", "bot_id": "00000000-0000-4000-8000-000000000012", "role": "lead" });
    let err = tool
        .execute_with_context(&main, change.clone())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        AppError::Refused {
            code: "direct_request_required",
            ..
        }
    ));
    main.operator_messages.write().unwrap().push(
        rushdino_agent::runtime_context::OperatorMessage {
            id: "source".into(),
            conversation_id: "desktop".into(),
            text: "Make Support the VIP lead.".into(),
            said_at: chrono::Utc::now(),
        },
    );
    let err = tool.execute_with_context(&main, change).await.unwrap_err();
    assert!(matches!(err, AppError::Provider(_)));
    let lead: String = sqlx::query_scalar(
        "SELECT bot_id FROM channel_seats WHERE channel_id='vip' AND role='lead'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(lead, "00000000-0000-4000-8000-000000000011");
    let listed: Value = serde_json::from_str(
        &tool
            .execute_with_context(&main, json!({ "action": "list" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(listed["channels"][0]["channel_id"], "vip");
}
