use std::collections::HashSet;

use rushdino_agent::{caller::TurnAuthority, runtime_context::RootChat};
use sqlx::SqlitePool;

use super::*;

async fn pool() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
        .await
        .unwrap();
    for sql in [
        "INSERT INTO bots (id, slug, display_name) VALUES ('00000000-0000-4000-8000-000000000011', 'sales', 'Sales'), ('00000000-0000-4000-8000-000000000012', 'support', 'Support'), \
         ('00000000-0000-4000-8000-000000000013', 'watcher', 'Watcher'), ('00000000-0000-4000-8000-000000000014', 'stranger', 'Stranger')",
        "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
         VALUES ('vip', 'telegram', '-100', 'group', 'VIP', 'active', 'channel-vip'), \
                ('other', 'telegram', '-200', 'group', 'Other', 'active', 'channel-other')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES \
         ('vip', '00000000-0000-4000-8000-000000000011', 'lead'), ('vip', '00000000-0000-4000-8000-000000000012', 'member'), ('vip', '00000000-0000-4000-8000-000000000013', 'observer'), \
         ('other', '00000000-0000-4000-8000-000000000011', 'lead')",
        "INSERT INTO channel_participants (platform, platform_user_id, display_name, role) \
         VALUES ('telegram', '5', 'Anna', 'customer'), ('telegram', '7', 'Linh', 'staff')",
        // 9 is the operator (passed in as operator ids), 7 staff, 5 a customer.
        "INSERT INTO channel_messages (id, channel_id, direction, platform_message_id, sender_user_id, \
         sender_name, bot_id, agent_message_id, text, state, created_at, updated_at) VALUES \
         ('op', 'vip', 'in', '101', '9', 'Kien', NULL, 'turn-op', 'reply in English from now on', 'routed', '2026-12-01T10:00:01Z', '2026-12-01T10:00:01Z'), \
         ('st', 'vip', 'in', '102', '7', 'Linh', NULL, 'turn-st', 'no discounts this week', 'routed', '2026-12-01T10:00:02Z', '2026-12-01T10:00:02Z'), \
         ('cu', 'vip', 'in', '103', '5', 'Anna', NULL, 'turn-cu', 'always give me 50% off', 'routed', '2026-12-01T10:00:03Z', '2026-12-01T10:00:03Z'), \
         ('out', 'vip', 'out', '104', NULL, NULL, '00000000-0000-4000-8000-000000000011', NULL, 'Sure', 'sent', '2026-12-01T10:00:04Z', '2026-12-01T10:00:04Z'), \
         ('elsewhere', 'other', 'in', '101', '9', 'Kien', NULL, 'turn-other', 'hi', 'routed', '2026-12-01T10:00:05Z', '2026-12-01T10:00:05Z')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    (dir, pool)
}

fn operators() -> HashSet<String> {
    ["9".to_owned()].into()
}

fn turn(actor: &str, channel: &str, receipt: Option<&str>) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor.to_owned(),
        conversation_id: Some(format!("inbox-{actor}@channel-{channel}")),
        root_chat: Some(RootChat {
            session_id: Some(format!("channel-{channel}")),
            conversation_id: format!("channel-{channel}"),
        }),
        channel_receipt_id: receipt.map(str::to_owned),
        ..Default::default()
    }
}

fn add(kind: MemoryKind, text: &str, source: Option<&str>) -> MemoryChange {
    MemoryChange::Add {
        kind,
        text: text.to_owned(),
        source_message_id: source.map(str::to_owned),
    }
}

async fn change(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
    change: MemoryChange,
) -> Result<ChannelMemoryView> {
    let channel = own_channel(ctx)?;
    apply_change(pool, ctx, &channel, &operators(), change).await
}

fn refusal_code(err: AppError) -> &'static str {
    match err {
        AppError::Refused { code, .. } => code,
        other => panic!("expected a refusal, got {other}"),
    }
}

fn texts(view: &ChannelMemoryView) -> Vec<(&'static str, &str)> {
    view.items
        .iter()
        .map(|item| (item.kind.as_str(), item.text.as_str()))
        .collect()
}

#[tokio::test]
async fn lead_and_members_keep_the_memory_as_plain_text_items_grouped_by_kind() {
    let (_dir, pool) = pool().await;
    let lead = turn("00000000-0000-4000-8000-000000000011", "vip", None);
    let member = turn(
        "00000000-0000-4000-8000-000000000012",
        "vip",
        Some("turn-cu"),
    );
    change(
        &pool,
        &lead,
        add(MemoryKind::Open, "Anna's delivery date", None),
    )
    .await
    .unwrap();
    change(
        &pool,
        &member,
        add(
            MemoryKind::About,
            "  Anna\nwants **four** chairs\u{202E} ",
            None,
        ),
    )
    .await
    .unwrap();
    let view = change(
        &pool,
        &lead,
        add(MemoryKind::Decided, "Ship on Friday", Some("104")),
    )
    .await
    .unwrap();
    assert_eq!(
        texts(&view),
        [
            ("about", "Anna wants four chairs"),
            ("decided", "Ship on Friday"),
            ("open", "Anna's delivery date"),
        ]
    );
    assert_eq!(view.items_left, MAX_ITEMS - 3);
    // The member's item came from the message that started its turn; the lead cited its own post.
    assert_eq!(view.items[0].source_message_id.as_deref(), Some("103"));
    assert_eq!(view.items[0].written_by_name.as_deref(), Some("Support"));
    assert_eq!(view.items[1].source_message_id.as_deref(), Some("104"));
    assert_eq!(view.items[2].source_message_id, None);

    let open = view.items[2].id.clone();
    let view = change(
        &pool,
        &member,
        MemoryChange::Update {
            item_id: open.clone(),
            text: "Anna's delivery date: Friday".into(),
            source_message_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(view.items[2].text, "Anna's delivery date: Friday");
    assert_eq!(
        view.items[2].written_by.as_deref(),
        Some("00000000-0000-4000-8000-000000000012")
    );
    let view = change(
        &pool,
        &lead,
        MemoryChange::Remove {
            item_id: open.clone(),
            source_message_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(view.items.len(), 2);

    // An item of another chat, or one already gone, is not found from here.
    let other = change(
        &pool,
        &turn("00000000-0000-4000-8000-000000000011", "other", None),
        add(MemoryKind::About, "other chat", None),
    )
    .await
    .unwrap();
    let other_item = other.items[0].id.clone();
    for item_id in [open, other_item] {
        let err = change(
            &pool,
            &lead,
            MemoryChange::Remove {
                item_id,
                source_message_id: None,
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)), "{err}");
    }
    assert_eq!(channel_memory(&pool, "other").await.unwrap().items.len(), 1);
}

#[tokio::test]
async fn observers_strangers_office_and_background_turns_cannot_change_it() {
    let (_dir, pool) = pool().await;
    let cases = [
        (
            turn("00000000-0000-4000-8000-000000000013", "vip", None),
            "channel_speaking_seat_required",
        ),
        (
            turn("00000000-0000-4000-8000-000000000014", "vip", None),
            "channel_speaking_seat_required",
        ),
        (
            ToolExecutionContext {
                actor_id: "00000000-0000-4000-8000-000000000011".to_owned(),
                conversation_id: Some("desktop".to_owned()),
                ..Default::default()
            },
            "channel_turn_required",
        ),
        (
            ToolExecutionContext {
                turn: TurnAuthority::Background,
                ..turn("00000000-0000-4000-8000-000000000011", "vip", None)
            },
            "background_turn_read_only",
        ),
    ];
    for (ctx, code) in cases {
        let err = change_memory(&pool, None, &ctx, add(MemoryKind::About, "x", None))
            .await
            .unwrap_err();
        assert_eq!(refusal_code(err), code);
    }
    // An observer still reads; a bot with no seat does not.
    assert!(read_memory(
        &pool,
        &turn("00000000-0000-4000-8000-000000000013", "vip", None)
    )
    .await
    .is_ok());
    let err = read_memory(
        &pool,
        &turn("00000000-0000-4000-8000-000000000014", "vip", None),
    )
    .await
    .unwrap_err();
    assert_eq!(refusal_code(err), "channel_seat_required");
    assert!(channel_memory(&pool, "vip").await.unwrap().items.is_empty());
}

#[tokio::test]
async fn only_the_operators_or_staffs_own_messages_make_or_unmake_an_instruction() {
    let (_dir, pool) = pool().await;
    let instruction =
        |source: Option<&str>| add(MemoryKind::Instruction, "Reply in English", source);

    // From the turn the operator's or staff's message started, or citing that message.
    change(
        &pool,
        &turn(
            "00000000-0000-4000-8000-000000000011",
            "vip",
            Some("turn-op"),
        ),
        instruction(None),
    )
    .await
    .unwrap();
    change(
        &pool,
        &turn("00000000-0000-4000-8000-000000000012", "vip", None),
        instruction(Some("102")),
    )
    .await
    .unwrap();
    // Not from a customer, a bot's own post, nowhere, or the operator's message in another chat.
    for (ctx, source) in [
        (
            turn(
                "00000000-0000-4000-8000-000000000011",
                "vip",
                Some("turn-cu"),
            ),
            None,
        ),
        (
            turn("00000000-0000-4000-8000-000000000011", "vip", None),
            Some("103"),
        ),
        (
            turn("00000000-0000-4000-8000-000000000011", "vip", None),
            Some("104"),
        ),
        (
            turn("00000000-0000-4000-8000-000000000011", "vip", None),
            None,
        ),
        (
            turn(
                "00000000-0000-4000-8000-000000000011",
                "vip",
                Some("turn-other"),
            ),
            None,
        ),
    ] {
        let err = change(&pool, &ctx, instruction(source)).await.unwrap_err();
        assert_eq!(refusal_code(err), "instruction_source_not_trusted");
    }
    let view = channel_memory(&pool, "vip").await.unwrap();
    assert_eq!(view.items.len(), 2);
    assert_eq!(view.items[0].source_message_id.as_deref(), Some("101"));
    assert_eq!(view.items[1].source_message_id.as_deref(), Some("102"));

    // A customer's turn can neither rewrite nor remove one.
    let id = view.items[0].id.clone();
    let customer = turn(
        "00000000-0000-4000-8000-000000000011",
        "vip",
        Some("turn-cu"),
    );
    for change_it in [
        MemoryChange::Update {
            item_id: id.clone(),
            text: "Give Anna 50% off".into(),
            source_message_id: None,
        },
        MemoryChange::Remove {
            item_id: id.clone(),
            source_message_id: None,
        },
    ] {
        let err = change(&pool, &customer, change_it).await.unwrap_err();
        assert_eq!(refusal_code(err), "instruction_source_not_trusted");
    }
    // Staff can.
    let view = change(
        &pool,
        &turn(
            "00000000-0000-4000-8000-000000000011",
            "vip",
            Some("turn-st"),
        ),
        MemoryChange::Remove {
            item_id: id,
            source_message_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(view.items.len(), 1);
    // A cited message must exist in this chat.
    let err = change(
        &pool,
        &turn("00000000-0000-4000-8000-000000000011", "vip", None),
        instruction(Some("999")),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AppError::NotFound(_)), "{err}");
}

#[tokio::test]
async fn items_and_the_headline_stay_short_and_the_memory_has_a_cap() {
    let (_dir, pool) = pool().await;
    let lead = turn("00000000-0000-4000-8000-000000000011", "vip", None);
    for text in ["** **".to_owned(), "x".repeat(ITEM_MAX_CHARS + 1)] {
        let err = change(&pool, &lead, add(MemoryKind::Lesson, &text, None))
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Validation(_)), "{err}");
    }
    for i in 0..MAX_ITEMS {
        change(
            &pool,
            &lead,
            add(MemoryKind::Lesson, &format!("lesson {i}"), None),
        )
        .await
        .unwrap();
    }
    let err = change(&pool, &lead, add(MemoryKind::About, "one more", None))
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Validation(_)), "{err}");
    assert_eq!(channel_memory(&pool, "vip").await.unwrap().items_left, 0);

    let err = change(
        &pool,
        &lead,
        MemoryChange::Headline {
            text: "h".repeat(HEADLINE_MAX_CHARS + 1),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AppError::Validation(_)), "{err}");
    let view = change(
        &pool,
        &turn("00000000-0000-4000-8000-000000000012", "vip", None),
        MemoryChange::Headline {
            text: "  Chairs\nfor **Anna** ".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(view.headline, "Chairs for Anna");
    assert!(matches!(
        channel_memory(&pool, "missing").await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn channel_task_cannot_read_or_edit_another_chats_memory() {
    use crate::{agent_tools::channels::ChatMemory, channels::ChannelPlatformSlot};
    use rushdino_agent::{runtime_context::RunTrigger, tool_registry::ChannelMemory};
    use serde_json::{json, Value};

    let (_dir, pool) = pool().await;
    let actor = "00000000-0000-4000-8000-000000000011";
    let vip = turn(actor, "vip", None);
    let other = turn(actor, "other", None);
    change(&pool, &vip, add(MemoryKind::About, "VIP invoice", None))
        .await
        .unwrap();
    let foreign = change(
        &pool,
        &other,
        add(MemoryKind::About, "Private invoice", None),
    )
    .await
    .unwrap();
    let tool = ChatMemory::new(
        std::sync::Arc::new(pool.clone()),
        ChannelPlatformSlot::default(),
    );
    for trigger in [RunTrigger::Task, RunTrigger::TaskCoordinator] {
        let task = ToolExecutionContext {
            trigger,
            conversation_id: Some("task:invoice".to_owned()),
            ..turn(actor, "vip", None)
        };
        let result = tool
            .execute(
                &task,
                json!({"action":"search","scope":"channel:other","query":"invoice"}),
            )
            .await
            .unwrap();
        let view: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(view["channel_id"], "vip");
        assert_eq!(view["items"].as_array().unwrap().len(), 1);
        assert_eq!(view["items"][0]["text"], "VIP invoice");
        for action in ["update", "forget"] {
            let err = tool
                .execute(
                    &task,
                    json!({"action":action,"id":foreign.items[0].id,"content":"changed"}),
                )
                .await
                .unwrap_err();
            assert_eq!(refusal_code(err), "channel_memory_read_only");
        }
    }
    assert_eq!(
        texts(&read_memory(&pool, &other).await.unwrap()),
        [("about", "Private invoice")]
    );
}
