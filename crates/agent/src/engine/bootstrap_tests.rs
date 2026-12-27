use std::sync::Arc;

use super::*;

const NO_SPACE: crate::space_binding::SpaceBinding = crate::space_binding::SpaceBinding::None;

#[test]
fn title_from_does_not_panic_on_multibyte_utf8() {
    let input = format!("a{}", "🎉".repeat(16));
    assert_eq!(title_from(&input), format!("a{}", "🎉".repeat(14)));
}

#[test]
fn uses_main_bot_from_db_and_ignores_legacy_core_markdown_files() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    for legacy in [
        "MEMORY.md",
        "SOUL.md",
        "IDENTITY.md",
        "USER.md",
        "AGENTS.md",
        "BOOTSTRAP.md",
        "TOOLS.md",
        "HEARTBEAT.md",
        "BOOT.md",
    ] {
        assert!(
            !home.path().join(legacy).exists(),
            "should not seed {legacy}"
        );
    }
    std::fs::write(home.path().join("IDENTITY.md"), "Legacy Identity").unwrap();
    std::fs::write(home.path().join("SOUL.md"), "Legacy Soul").unwrap();
    std::fs::write(home.path().join("AGENTS.md"), "Legacy Agents").unwrap();
    std::fs::write(home.path().join("USER.md"), "Legacy User").unwrap();

    let main = crate::agent_manager::AgentTemplate {
        system_prompt: "Custom Dino prompt".to_owned(),
        rules: Some("Rule 1\nRule 2".to_owned()),
        ..crate::agent_manager::default_main_template()
    };
    assert_eq!(
        crate::system_prompt::bot_prompt(&main),
        "You are Dino.\n\nCustom Dino prompt"
    );
    let prompt = runtime_prompt(&main);
    assert!(prompt.starts_with("You are Dino.\n\nCustom Dino prompt"));
    assert!(prompt.contains("Rule 1\nRule 2"));
    assert!(!prompt.contains("Legacy"));
}

#[test]
fn default_main_and_peer_runtime_prompts_stay_under_200_tokens() {
    let main = crate::agent_manager::default_main_template();
    let main_prompt = runtime_prompt(&main);
    assert!(main_prompt.contains(rushdino_common::bot_identity::MAIN_PERSONALITY.trim()));
    assert!(main_prompt.contains(rushdino_common::bot_identity::MAIN_RULES.trim()));
    assert!(main_prompt.contains(chat_prompt!(core.rules).trim()));
    assert!(
        rushdino_providers::estimate_tokens(&main_prompt) < 200,
        "default main runtime prompt exceeded 200 tokens: {main_prompt}"
    );

    let peer = AgentTemplate {
        id: "peer-reviewer".into(),
        slug: "reviewer".into(),
        is_main: false,
        display_name: Some("Reviewer".into()),
        team_role: None,
        description: "Independent code reviewer".into(),
        system_prompt: "Review deliverables critically against requirements and proof.".into(),
        rules: Some("Lead with Must-fix vs Optional findings.".into()),
        ..crate::agent_manager::default_main_template()
    };
    let peer_prompt = runtime_prompt(&peer);
    assert!(peer_prompt.starts_with("You are Reviewer."));
    assert!(peer_prompt.contains(chat_prompt!(core.rules).trim()));
    assert!(
        rushdino_providers::estimate_tokens(&peer_prompt) < 200,
        "peer runtime prompt exceeded 200 tokens: {peer_prompt}"
    );
}

#[test]
fn empty_personality_keeps_the_live_name_and_assigned_skills_stay_out_of_the_prefix() {
    let mut bot = crate::agent_manager::default_main_template();
    bot.system_prompt.clear();
    bot.display_name = Some("Hà".into());
    let expected = runtime_prompt(&bot);
    assert!(expected.starts_with("You are Hà."));
    assert!(!expected.contains("Dino"));
    bot.skills = Some("long-skill,".repeat(500));
    bot.description = "Internal directory description".into();
    assert_eq!(expected, runtime_prompt(&bot));
}

#[tokio::test]
async fn freshly_initialized_home_discovers_embedded_skills() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let skill_manager = crate::skill_manager::SkillManager::new(home.path().join("skills"));

    let listed = skill_manager.list().unwrap();
    assert!(listed
        .iter()
        .any(|skill| { skill.name == "manage-bots" && skill.description.contains("teammates") }));
    let loaded = skill_manager.load("manage-bots").unwrap();
    assert!(loaded.instructions.contains("display_name"));
}

#[tokio::test]
async fn context_map_is_ephemeral_and_tracks_bots_related_messages() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("db"))
            .await
            .unwrap(),
    );
    let mut tx = pool.begin().await.unwrap();
    let extractor = rushdino_context::AnchorExtractor::default();
    rushdino_context::sync_agent_message_in(
        &mut tx,
        &rushdino_context::AgentMessageGraphRecord {
            id: "msg-a-1".into(),
            from_agent: "bot-b".into(),
            to_agent: "bot-a".into(),
            content: "Check my active tasks and finish alpha".into(),
            kind: "handoff".into(),
            reply_to_message_id: None,
            mission_id: None,
            artifact_refs: vec![],
            root_chat_conversation_id: None,
            created_at: "2026-12-27T00:00:00Z".into(),
        },
        &extractor,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    rushdino_context::recompute_degrees(&pool).await.unwrap();

    let bot = AgentTemplate {
        id: "bot-a".into(),
        slug: "bot-a".into(),
        is_main: false,
        display_name: Some("Bot A".into()),
        team_role: None,
        description: "Worker A".into(),
        ..crate::agent_manager::default_main_template()
    };
    let tools = workspace_tools(&["message_bot"]);
    let mut history = vec![Message::new("u1", Role::User, "Check my active tasks")];
    TurnContext {
        bot: &bot,
        tools: &tools,
        scope: TurnEnvelope {
            event: "wake:bot-a-1",
            policy_key: "wake:bot-a-1",
            chat: "inbox:bot-a",
            mission: None,
            space: &NO_SPACE,
            receipt: None,
            trigger_text: None,
            trigger_node_id: None,
            audience: Audience::Team,
        },
        source: Some("inbox"),
        selected: &[],
    }
    .prepare(
        &pool,
        PinnedInstructions::new(pool.clone(), 1000),
        &mut history,
    )
    .await
    .unwrap();

    let map_msg = history
        .iter()
        .find(|m| m.id == "context-map:wake:bot-a-1")
        .expect("context-map injected at tail");
    assert_eq!(map_msg.is_ephemeral, Some(true));
    assert!(map_msg.content.contains("alpha"));
}

struct StubBuiltinTool(&'static str);

#[async_trait::async_trait]
impl crate::tool_contract::Tool for StubBuiltinTool {
    fn name(&self) -> &str {
        self.0
    }

    fn description(&self) -> &str {
        "stub builtin tool"
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({})
    }

    async fn execute_with_context(
        &self,
        _: &crate::tool_contract::ToolContext,
        _: serde_json::Value,
    ) -> Result<String> {
        Ok(String::new())
    }
}

async fn seed_peer_bot(pool: &SqlitePool, id: &str, slug: &str, description: &str) {
    sqlx::query(
        "INSERT INTO bots (id, slug, display_name, description, inbox_enabled, is_main) \
         VALUES (?1, ?2, ?2, ?3, 1, 0)",
    )
    .bind(id)
    .bind(slug)
    .bind(description)
    .execute(pool)
    .await
    .unwrap();
}

fn workspace_tools(names: &[&'static str]) -> SessionToolContext {
    let tools: Vec<Arc<dyn crate::tool_contract::Tool>> = names
        .iter()
        .map(|&name| Arc::new(StubBuiltinTool(name)) as Arc<dyn crate::tool_contract::Tool>)
        .collect();
    SessionToolContext::new(tools).workspace()
}

#[tokio::test]
async fn prepare_places_roster_and_self_rules_before_history_and_context_map_at_tail() {
    const DEV_ID: &str = "00000000-0000-0000-0000-000000000001";
    const QA_ID: &str = "00000000-0000-0000-0000-000000000002";

    let pool = std::sync::Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    seed_peer_bot(&pool, DEV_ID, "dev", "Backend developer").await;
    seed_peer_bot(&pool, QA_ID, "qa", "QA reviewer").await;
    sqlx::query(
        "INSERT INTO bot_self_rules (bot_id, text, updated_at) \
         VALUES (?1, 'Verify line numbers before replying.', '2026-01-01T00:00:00Z')",
    )
    .bind(DEV_ID)
    .execute(pool.as_ref())
    .await
    .unwrap();
    let mut tx = pool.begin().await.unwrap();
    let extractor = rushdino_context::AnchorExtractor::default();
    rushdino_context::sync_agent_message_in(
        &mut tx,
        &rushdino_context::AgentMessageGraphRecord {
            id: "msg-auth-1".into(),
            from_agent: QA_ID.into(),
            to_agent: DEV_ID.into(),
            content: "Fix auth race".into(),
            kind: "handoff".into(),
            reply_to_message_id: None,
            mission_id: None,
            artifact_refs: vec![],
            root_chat_conversation_id: None,
            created_at: "2026-12-27T00:00:00Z".into(),
        },
        &extractor,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    rushdino_context::recompute_degrees(&pool).await.unwrap();
    let bot = AgentTemplate {
        id: DEV_ID.into(),
        slug: "dev".into(),
        is_main: false,
        display_name: Some("Dev".into()),
        team_role: None,
        description: "Backend developer".into(),
        ..crate::agent_manager::default_main_template()
    };
    let tools = workspace_tools(&["message_bot"]);
    let scope = |event: &'static str| TurnEnvelope {
        event,
        policy_key: event,
        chat: "inbox:dev",
        mission: None,
        space: &NO_SPACE,
        receipt: None,
        trigger_text: None,
        trigger_node_id: None,
        audience: Audience::Team,
    };

    let mut turn1_history = vec![Message::new("u1", Role::User, "Turn 1 prompt")];
    let sys1 = TurnContext {
        bot: &bot,
        tools: &tools,
        scope: scope("event-1"),
        source: None,
        selected: &[],
    }
    .prepare(
        &pool,
        PinnedInstructions::new(pool.clone(), 1000),
        &mut turn1_history,
    )
    .await
    .unwrap();

    let roster_id = format!("roster:{DEV_ID}");
    let rules_id = format!("self-rules:{DEV_ID}");
    let ids1: Vec<&str> = turn1_history.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids1,
        [
            roster_id.as_str(),
            rules_id.as_str(),
            "u1",
            "context-map:event-1"
        ]
    );
    assert_eq!(turn1_history[0].is_ephemeral, Some(true));
    assert_eq!(turn1_history[1].is_ephemeral, Some(true));
    assert_eq!(turn1_history[3].is_ephemeral, Some(true));
    assert!(turn1_history[0].content.contains(QA_ID));
    assert!(turn1_history[1]
        .content
        .contains("Verify line numbers before replying."));
    assert!(turn1_history[3].content.contains("Fix auth race"));

    let mut turn2_history = vec![
        Message::new("u1", Role::User, "Turn 1 prompt"),
        Message::new("a1", Role::Assistant, "Turn 1 answer"),
    ];
    let sys2 = TurnContext {
        bot: &bot,
        tools: &tools,
        scope: scope("event-2"),
        source: None,
        selected: &[],
    }
    .prepare(
        &pool,
        PinnedInstructions::new(pool.clone(), 1000),
        &mut turn2_history,
    )
    .await
    .unwrap();

    let ids2: Vec<&str> = turn2_history.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids2,
        [
            roster_id.as_str(),
            rules_id.as_str(),
            "u1",
            "a1",
            "context-map:event-2"
        ]
    );
    // KV-cache prefix stability: system prompt + prefix ephemeral + turn 1 user message match across turns.
    assert_eq!(sys1.content, sys2.content);
    for idx in 0..3 {
        assert_eq!(turn1_history[idx].content, turn2_history[idx].content);
    }
}

#[tokio::test]
async fn prepare_gates_internal_work_sections_by_audience_and_source() {
    const DEV_ID: &str = "00000000-0000-0000-0000-000000000001";
    const QA_ID: &str = "00000000-0000-0000-0000-000000000002";

    let pool = std::sync::Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    seed_peer_bot(&pool, DEV_ID, "dev", "Backend developer").await;
    seed_peer_bot(&pool, QA_ID, "qa", "QA reviewer").await;
    sqlx::query(
        "INSERT INTO bot_self_rules (bot_id, text, updated_at) \
         VALUES (?1, 'Prefer minimal diffs.', '2026-01-01T00:00:00Z')",
    )
    .bind(DEV_ID)
    .execute(pool.as_ref())
    .await
    .unwrap();

    let bot = AgentTemplate {
        id: DEV_ID.into(),
        slug: "dev".into(),
        is_main: false,
        display_name: Some("Dev".into()),
        team_role: None,
        description: "Backend developer".into(),
        skills: Some("rust-review, sql-tuning".into()),
        ..crate::agent_manager::default_main_template()
    };
    let tools = workspace_tools(&["skill_search", "skill_load", "message_bot", "group_chat"]);

    // 1. Internal peer turn (Audience::Team, source: None) receives all internal work sections and omits desktop.work.
    let mut internal_history = Vec::new();
    let internal_sys = TurnContext {
        bot: &bot,
        tools: &tools,
        scope: TurnEnvelope {
            event: "internal-1",
            policy_key: "internal-1",
            chat: "inbox:dev",
            mission: None,
            space: &NO_SPACE,
            receipt: None,
            trigger_text: None,
            trigger_node_id: None,
            audience: Audience::Team,
        },
        source: None,
        selected: &[],
    }
    .prepare(
        &pool,
        PinnedInstructions::new(pool.clone(), 1000),
        &mut internal_history,
    )
    .await
    .unwrap();

    assert!(internal_sys
        .content
        .contains(chat_prompt!(teamwork.coordination).trim()));
    assert!(internal_sys
        .content
        .contains(&format!(chat_prompt!(teamwork.role), "Backend developer")));
    assert!(internal_sys.content.contains("rust-review, sql-tuning"));
    assert!(internal_sys
        .content
        .contains(chat_prompt!(desktop.skill_search).trim()));
    assert!(internal_sys
        .content
        .contains(chat_prompt!(group.guidance).trim()));
    assert!(!internal_sys
        .content
        .contains(chat_prompt!(desktop.work).trim()));
    let roster_id = format!("roster:{DEV_ID}");
    let rules_id = format!("self-rules:{DEV_ID}");
    let internal_ids: Vec<&str> = internal_history.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(internal_ids, [roster_id.as_str(), rules_id.as_str()]);

    // 2. Audience::Outside and source: Some("group") omit all internal work sections, roster, and self-rules.
    for (event, audience, source) in [
        ("outside-1", Audience::Outside, None),
        ("group-1", Audience::Team, Some("group")),
    ] {
        let mut history = Vec::new();
        let sys = TurnContext {
            bot: &bot,
            tools: &tools,
            scope: TurnEnvelope {
                event,
                policy_key: event,
                chat: "channel:1",
                mission: None,
                space: &NO_SPACE,
                receipt: None,
                trigger_text: None,
                trigger_node_id: None,
                audience,
            },
            source,
            selected: &[],
        }
        .prepare(
            &pool,
            PinnedInstructions::new(pool.clone(), 1000),
            &mut history,
        )
        .await
        .unwrap();

        for forbidden in [
            chat_prompt!(teamwork.coordination).trim(),
            chat_prompt!(desktop.skill_search).trim(),
            chat_prompt!(group.guidance).trim(),
            chat_prompt!(desktop.work).trim(),
            "Backend developer",
            "rust-review",
        ] {
            assert!(
                !sys.content.contains(forbidden),
                "unexpected section for {event}: {forbidden}"
            );
        }
        assert!(
            history.is_empty(),
            "unexpected ephemeral context for {event}: {history:?}"
        );
    }
}

#[tokio::test]
async fn direct_desktop_chats_include_live_progress_guidance_without_narrate_ban() {
    let pool = std::sync::Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let tools = workspace_tools(&["skill_search", "skill_load", "message_bot", "group_chat"]);
    let main_bot = crate::agent_manager::default_main_template();
    let peer_bot = AgentTemplate {
        id: "writer-id".into(),
        slug: "writer".into(),
        is_main: false,
        ..crate::agent_manager::default_main_template()
    };

    for (label, bot, audience, source) in [
        ("main", &main_bot, Audience::DesktopMain, Some("desktop")),
        ("peer", &peer_bot, Audience::Team, Some("desktop_peer")),
    ] {
        let mut history = Vec::new();
        let sys = TurnContext {
            bot,
            tools: &tools,
            scope: TurnEnvelope {
                event: label,
                policy_key: label,
                chat: "desktop",
                mission: None,
                space: &NO_SPACE,
                receipt: None,
                trigger_text: None,
                trigger_node_id: None,
                audience,
            },
            source,
            selected: &[],
        }
        .prepare(
            &pool,
            PinnedInstructions::new(pool.clone(), 1000),
            &mut history,
        )
        .await
        .unwrap();

        assert_eq!(
            sys.content
                .matches(chat_prompt!(teamwork.coordination).trim())
                .count(),
            1,
            "{label} must receive the team coordination policy once"
        );
        assert!(
            sys.content.contains(chat_prompt!(desktop.work).trim()),
            "{label} missing desktop.work guidance"
        );
        assert_eq!(
            sys.content.matches("Keep the operator in the loop").count(),
            1,
            "{label} should include live progress guidance once"
        );
        assert!(
            !sys.content.contains("narrate process steps unprompted"),
            "{label} must not forbid progress narration"
        );
    }

    for section in [
        chat_prompt!(core.chat_style),
        chat_prompt!(desktop.work),
        chat_prompt!(desktop.delivery),
        chat_prompt!(teamwork.coordination),
        chat_prompt!(group.guidance),
    ] {
        for forbidden_tool in [
            "send_user",
            "request_user_input",
            "render_ui",
            "message_bot",
        ] {
            assert!(
                !section.contains(forbidden_tool),
                "behavior prompt section should stay clean; found `{forbidden_tool}` in: {section}"
            );
        }
    }
    assert!(chat_prompt!(core.chat_style).contains("diagrams"));
    assert!(chat_prompt!(core.chat_style).contains("middle dots (`·`)"));
    assert!(chat_prompt!(desktop.work).contains("diagram bubble"));

    let mut group_history = Vec::new();
    let group_sys = TurnContext {
        bot: &peer_bot,
        tools: &tools,
        scope: TurnEnvelope {
            event: "group",
            policy_key: "group",
            chat: "group:1",
            mission: None,
            space: &NO_SPACE,
            receipt: None,
            trigger_text: None,
            trigger_node_id: None,
            audience: Audience::Team,
        },
        source: Some("group"),
        selected: &[],
    }
    .prepare(
        &pool,
        PinnedInstructions::new(pool.clone(), 1000),
        &mut group_history,
    )
    .await
    .unwrap();
    assert!(!group_sys
        .content
        .contains(chat_prompt!(desktop.work).trim()));
}

#[tokio::test]
async fn context_map_freezes_snapshot_at_tail_without_mutating_system_prompt() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let mut tx = pool.begin().await.unwrap();
    let extractor = rushdino_context::AnchorExtractor::default();
    rushdino_context::sync_agent_message_in(
        &mut tx,
        &rushdino_context::AgentMessageGraphRecord {
            id: "msg-map-1".into(),
            from_agent: "peer-rev".into(),
            to_agent: "peer-coder".into(),
            content: "Stabilize TurnContext cache prefix in bootstrap.rs".into(),
            kind: "handoff".into(),
            reply_to_message_id: None,
            mission_id: None,
            artifact_refs: vec![],
            root_chat_conversation_id: None,
            created_at: "2026-12-27T00:00:00Z".into(),
        },
        &extractor,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    rushdino_context::recompute_degrees(&pool).await.unwrap();

    let bot = AgentTemplate {
        id: "peer-coder".into(),
        slug: "coder".into(),
        is_main: false,
        display_name: Some("Coder".into()),
        team_role: None,
        description: "Rust engineer".into(),
        system_prompt: "Write clean Rust.".into(),
        ..crate::agent_manager::default_main_template()
    };
    let tools = SessionToolContext::new(Vec::new());
    let scope = TurnEnvelope {
        event: "wake:ev-map-1",
        policy_key: "wake:ev-map-1",
        chat: "inbox:coder",
        mission: None,
        space: &NO_SPACE,
        receipt: None,
        trigger_text: None,
        trigger_node_id: None,
        audience: Audience::Team,
    };

    let mut first_history = vec![Message::new(
        "u1",
        Role::User,
        "Continue work on bootstrap.rs",
    )];
    let first_sys = TurnContext {
        bot: &bot,
        tools: &tools,
        scope: TurnEnvelope {
            event: scope.event,
            policy_key: scope.policy_key,
            chat: scope.chat,
            mission: scope.mission,
            space: &NO_SPACE,
            receipt: scope.receipt,
            trigger_text: scope.trigger_text,
            trigger_node_id: scope.trigger_node_id,
            audience: Audience::Team,
        },
        source: Some("inbox"),
        selected: &[],
    }
    .prepare(
        &pool,
        PinnedInstructions::new(pool.clone(), 1000),
        &mut first_history,
    )
    .await
    .unwrap();

    // Snapshot must be frozen in kg_map_snapshots and injected as ephemeral tail message.
    let snap = rushdino_context::get_snapshot(&pool, "wake:ev-map-1", "peer-coder")
        .await
        .unwrap()
        .expect("context map snapshot persisted");
    assert!(snap
        .manifest
        .node_ids
        .contains(&rushdino_context::msg_node_id("msg-map-1")));
    let first_map = first_history
        .last()
        .filter(|m| m.id == "context-map:wake:ev-map-1")
        .expect("ephemeral context map injected at tail");
    assert_eq!(first_map.is_ephemeral, Some(true));
    assert_eq!(first_map.content, snap.rendered_text);

    // Repeating with the same event reuses the exact frozen snapshot and keeps sys.content identical.
    let mut second_history = vec![
        Message::new("u1", Role::User, "Continue work on bootstrap.rs"),
        Message::new("a1", Role::Assistant, "Checking bootstrap.rs."),
    ];
    let second_sys = TurnContext {
        bot: &bot,
        tools: &tools,
        scope: TurnEnvelope {
            event: scope.event,
            policy_key: scope.policy_key,
            chat: scope.chat,
            mission: scope.mission,
            space: &NO_SPACE,
            receipt: scope.receipt,
            trigger_text: scope.trigger_text,
            trigger_node_id: scope.trigger_node_id,
            audience: Audience::Team,
        },
        source: Some("inbox"),
        selected: &[],
    }
    .prepare(
        &pool,
        PinnedInstructions::new(pool.clone(), 1000),
        &mut second_history,
    )
    .await
    .unwrap();

    assert_eq!(first_sys.content, second_sys.content);
    let second_map = second_history
        .last()
        .filter(|m| m.id == "context-map:wake:ev-map-1")
        .expect("reused ephemeral context map at tail");
    assert_eq!(second_map.is_ephemeral, Some(true));
    assert_eq!(second_map.content, snap.rendered_text);

    // Outside audience skips context map injection/persistence because `context_map` is withheld there.
    let mut outside_history = vec![Message::new("u2", Role::User, "Hello")];
    TurnContext {
        bot: &bot,
        tools: &tools,
        scope: TurnEnvelope {
            event: "wake:ev-outside-1",
            policy_key: "wake:ev-outside-1",
            chat: "telegram:123",
            mission: None,
            space: &NO_SPACE,
            receipt: None,
            trigger_text: None,
            trigger_node_id: None,
            audience: Audience::Outside,
        },
        source: Some("telegram"),
        selected: &[],
    }
    .prepare(
        &pool,
        PinnedInstructions::new(pool.clone(), 1000),
        &mut outside_history,
    )
    .await
    .unwrap();
    let outside_snap = rushdino_context::get_snapshot(&pool, "wake:ev-outside-1", "peer-coder")
        .await
        .unwrap();
    assert!(
        outside_snap.is_none(),
        "outside turns must not persist or inject context maps"
    );
    assert!(
        !outside_history
            .iter()
            .any(|m| m.id.starts_with("context-map:")),
        "outside turns must not inject context-map message"
    );
    let _ = &bot;
}

#[tokio::test]
async fn fresh_wake_uses_scope_trigger_and_keeps_roster_status_out_of_prefix() {
    const DEV_ID: &str = "00000000-0000-0000-0000-000000000011";
    const QA_ID: &str = "00000000-0000-0000-0000-000000000012";

    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    seed_peer_bot(&pool, DEV_ID, "dev", "Backend developer").await;
    seed_peer_bot(&pool, QA_ID, "qa", "QA reviewer").await;
    sqlx::query(
        "INSERT INTO auto_pause (item_kind, item_id, paused_reason, paused_at, updated_at) \
         VALUES ('agent', ?1, 'auto_paused_failures', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .bind(QA_ID)
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO bot_notes (bot_id, version, text, source, created_at) \
         VALUES (?1, 1, 'Check migrations before pushing.', 'self', '2026-01-01T00:00:00Z')",
    )
    .bind(DEV_ID)
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO derived_records \
         (id, kind, subject, attribute, claim_scope, memory_scope, polarity, text, status, created_at, updated_at) \
         VALUES ('mem-wake-1', 'memory', 'deploy', 'window', 'global', 'general', 'positive', 'Deploy freezes start Friday.', 'active', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    {
        let mut conn = pool.acquire().await.unwrap();
        rushdino_context::sync_derived_record_by_id_in(&mut conn, "mem-wake-1", None)
            .await
            .unwrap();
    }

    let bot = AgentTemplate {
        id: DEV_ID.into(),
        slug: "dev".into(),
        is_main: false,
        display_name: Some("Dev".into()),
        team_role: None,
        description: "Backend developer".into(),
        ..crate::agent_manager::default_main_template()
    };
    let tools = workspace_tools(&["message_bot"]);
    let mut empty_history = Vec::new();
    TurnContext {
        bot: &bot,
        tools: &tools,
        scope: TurnEnvelope {
            event: "inbox:fresh-1",
            policy_key: "inbox:fresh-1",
            chat: "inbox:dev",
            mission: None,
            space: &NO_SPACE,
            receipt: None,
            trigger_text: Some("Check deploy window before release"),
            trigger_node_id: Some("msg:fresh-1"),
            audience: Audience::Team,
        },
        source: None,
        selected: &[],
    }
    .prepare(
        &pool,
        PinnedInstructions::new(pool.clone(), 1000),
        &mut empty_history,
    )
    .await
    .unwrap();

    // Prefix roster must omit volatile `status` field.
    let roster = empty_history
        .iter()
        .find(|m| m.id == format!("roster:{DEV_ID}"))
        .expect("prefix roster");
    assert!(!roster.content.contains("\"status\""), "{}", roster.content);

    // Paused peer and seat-notes hint appear as tail ephemerals.
    let paused = empty_history
        .iter()
        .find(|m| m.id == format!("roster-paused:{DEV_ID}"))
        .expect("paused tail hint");
    assert!(paused.content.contains("@qa"), "{}", paused.content);
    assert!(empty_history
        .iter()
        .any(|m| m.id == format!("seat-notes-hint:{DEV_ID}")));

    // Context map seeded from scope.trigger_text even with empty prior_history.
    let snap = rushdino_context::get_snapshot(&pool, "inbox:fresh-1", DEV_ID)
        .await
        .unwrap()
        .expect("context map snapshot");
    assert!(
        snap.manifest.node_ids.contains(&"mem:mem-wake-1".into()),
        "expected realtime-synced memory node in fresh map: {:?}",
        snap.manifest.node_ids
    );
}

#[tokio::test]
async fn channel_relay_receives_channel_memory_without_receipt() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    sqlx::query(
        "INSERT INTO channels (id, platform, external_chat_id, kind, state, conversation_id, headline) \
         VALUES ('vip', 'telegram', '-99', 'group', 'active', 'channel-vip', 'VIP launch thread')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO channel_memory_items (id, channel_id, kind, text, created_at, updated_at) \
         VALUES ('cm-1', 'vip', 'decided', 'Ship beta on Tuesday', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();

    let bot = AgentTemplate {
        id: "peer-helper".into(),
        slug: "helper".into(),
        is_main: false,
        display_name: Some("Helper".into()),
        team_role: None,
        description: "Support peer".into(),
        ..crate::agent_manager::default_main_template()
    };
    let tools = SessionToolContext::new(Vec::new());
    let mut history = Vec::new();
    TurnContext {
        bot: &bot,
        tools: &tools,
        scope: TurnEnvelope {
            event: "inbox:relay-1",
            policy_key: "inbox:relay-1",
            chat: "inbox-helper@channel-vip",
            mission: None,
            space: &NO_SPACE,
            receipt: None,
            trigger_text: Some("Check launch date"),
            trigger_node_id: Some("msg:relay-1"),
            audience: Audience::Outside,
        },
        source: None,
        selected: &[],
    }
    .prepare(
        &pool,
        PinnedInstructions::new(pool.clone(), 1000),
        &mut history,
    )
    .await
    .unwrap();

    let mem = history
        .iter()
        .find(|m| m.id == crate::channel_memory::MEMORY_ID)
        .expect("channel relay must receive channel memory");
    assert_eq!(mem.is_ephemeral, Some(true));
    assert!(mem.content.contains("VIP launch thread"), "{}", mem.content);
    assert!(
        mem.content.contains("Ship beta on Tuesday"),
        "{}",
        mem.content
    );
    assert!(
        !history.iter().any(|m| m.id.starts_with("context-map:")),
        "outside channel turns must not inject context-map when context_map tool is withheld"
    );
}
