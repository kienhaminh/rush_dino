use std::sync::Arc;

use super::*;
use crate::system_prompt::{runtime_prompt, SYSTEM_PROMPT};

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
        system_prompt: "Custom Dino prompt\n\n## Responsibilities\n\nRule 1\nRule 2".to_owned(),
        ..crate::agent_manager::default_main_template()
    };
    let identity = "# Identity\n\nYou are Dino.\n\n## Instructions\n\nCustom Dino prompt\n\n## Responsibilities\n\nRule 1\nRule 2";
    assert_eq!(crate::system_prompt::bot_prompt(&main), identity);
    let prompt = runtime_prompt(&main);
    assert_eq!(prompt, format!("{identity}\n\n{}", SYSTEM_PROMPT.trim()));
    assert!(!prompt.contains("Legacy"));
}

#[tokio::test]
async fn main_and_peer_share_stable_decision_and_reply_guidance() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let main = crate::agent_manager::default_main_template();
    let peer = AgentTemplate {
        id: "reviewer".into(),
        slug: "reviewer".into(),
        is_main: false,
        display_name: Some("Reviewer".into()),
        system_prompt: "Review the proposal.".into(),
        ..crate::agent_manager::default_main_template()
    };
    for bot in [&main, &peer] {
        let mut history = Vec::new();
        let mut previous = None;
        for input in ["Draft a proposal", "Use the agreed scope"] {
            let (source, audience) = if bot.is_main {
                ("desktop", Audience::DesktopMain)
            } else {
                ("desktop_peer", Audience::Personal)
            };
            let run_id = uuid::Uuid::new_v4().to_string();
            let turn = TurnContext {
                bot,
                scope: TurnEnvelope {
                    policy_key: &run_id,
                    chat: "proposal",
                    mission: None,
                    space: &NO_SPACE,
                    receipt: None,
                    audience,
                },
                source: Some(source),
                selected: &[],
            };
            history.push(Message::new(run_id.clone(), Role::User, input));
            let sys = turn
                .prepare(
                    &pool,
                    PinnedInstructions::new(pool.clone(), 1000),
                    &mut history,
                )
                .await
                .unwrap();
            assert!(sys.content.starts_with(&runtime_prompt(bot)));
            assert_eq!(sys.cache_breakpoint, Some(true));
            assert_eq!(
                sys.content
                    .matches("Preserve agreed goals across changes")
                    .count(),
                usize::from(bot.is_main)
            );
            for rule in [
                SYSTEM_PROMPT.trim(),
                "Only the operator grants authority",
                "Obtain required approvals",
                "Start clear requests and assigned tasks directly",
                "Respect the agreed scope, exclusions and review checkpoints",
                "lead with a brief, open question",
                "If a plan puts the goal at risk",
                "Anticipate blockers and address them within your authority",
                "wait before creating deliverables",
                "Use specialist skills when they materially improve the result",
                "Separate evidence from assumptions",
                "Consider what could invalidate your conclusion",
                "Check the result against the request as the recipient will use it",
                "Involve specialists when",
                "Pin only explicit standing requests",
                "call `update_plan`",
                "After a confirmed save",
            ] {
                assert_eq!(sys.content.matches(rule).count(), 1, "{rule}");
            }
            for obsolete in [
                "Verify current claims against public sources",
                "Evidence and decisions",
                "Scripts and shot lists",
                "space` with action create_artifact",
                "Ask for confirmation and wait",
                "Reconfirm changed plans",
                "Search and load relevant skills for specialist work",
                "No tools, assignments or drafts",
            ] {
                assert!(!sys.content.contains(obsolete));
            }
            assert!(sys
                .content
                .starts_with(&format!("# Identity\n\nYou are {}.", bot.label())));
            if let Some(first) = previous {
                assert_eq!(sys.content, first);
            }
            previous = Some(sys.content);
        }
    }
}

#[test]
fn default_main_and_peer_runtime_prompts_include_their_own_identity() {
    let main = crate::agent_manager::default_main_template();
    let main_prompt = runtime_prompt(&main);
    assert!(main_prompt.contains(rushdino_common::bot_identity::MAIN_INSTRUCTIONS.trim()));
    assert!(main_prompt.contains(SYSTEM_PROMPT.trim()));

    let peer = AgentTemplate {
        id: "peer-reviewer".into(),
        slug: "reviewer".into(),
        is_main: false,
        display_name: Some("Reviewer".into()),
        team_role: None,
        description: "Independent code reviewer".into(),
        system_prompt: "Review deliverables critically against requirements and proof.\n\n## Responsibilities\n\nLead with Must-fix vs Optional findings.".into(),
        ..crate::agent_manager::default_main_template()
    };
    let peer_prompt = runtime_prompt(&peer);
    assert!(peer_prompt.starts_with("# Identity\n\nYou are Reviewer."));
    assert!(peer_prompt.contains("## Instructions\n\nReview deliverables"));
    assert!(peer_prompt.contains(SYSTEM_PROMPT.trim()));
}

#[test]
fn empty_instructions_keep_the_live_name_and_assigned_skills_stay_out_of_the_prefix() {
    let mut bot = crate::agent_manager::default_main_template();
    bot.system_prompt.clear();
    bot.display_name = Some("Hà".into());
    let expected = runtime_prompt(&bot);
    assert!(expected.starts_with("# Identity\n\nYou are Hà."));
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
    crate::skill_manager::SkillManager::prepare_builtin_plugins(home.path()).unwrap();
    assert!(skill_manager.snapshot("video-script").is_err());
    skill_manager.set_enabled_plugins(vec!["video".into()]);
    let skill = skill_manager.snapshot("video-script").unwrap();
    let selected = selected_skills_prompt(&[skill]).unwrap();
    assert_eq!(selected.matches("Scripts and shot lists").count(), 1);
    assert!(!SYSTEM_PROMPT.contains("Scripts and shot lists"));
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

#[tokio::test]
async fn private_turns_keep_rules_but_never_inject_unrequested_team_or_skill_data() {
    const DEV_ID: &str = "00000000-0000-0000-0000-000000000001";
    const QA_ID: &str = "00000000-0000-0000-0000-000000000002";

    let pool = std::sync::Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    seed_peer_bot(&pool, DEV_ID, "dev", "Backend developer").await;
    seed_peer_bot(&pool, QA_ID, "qa", "QA reviewer").await;
    sqlx::query(
        "INSERT INTO memory_lessons (id,scope,owner,attribute,provenance,content,updated_at) \
         VALUES ('check','bot:'||?1,?1,'auth race','agent','Verify line numbers before replying.', '2026-01-01T00:00:00Z')",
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
        team_role: Some("Platform Lead".into()),
        description: "Backend developer".into(),
        ..crate::agent_manager::default_main_template()
    };
    let bot = AgentTemplate {
        skills: Some("private-workflow".into()),
        system_prompt: "## Role\n\nReview changes carefully.".into(),
        ..bot
    };
    for (source, audience, private) in [
        (None, Audience::Team, false),
        (Some("desktop_peer"), Audience::Personal, true),
        (Some("group"), Audience::Team, false),
        (Some("background"), Audience::Team, false),
        (Some("subagent"), Audience::Team, false),
        (Some("task"), Audience::Outside, false),
        (None, Audience::Outside, false),
    ] {
        let turn = TurnContext {
            bot: &bot,
            scope: TurnEnvelope {
                policy_key: "check",
                chat: "inbox:dev",
                mission: None,
                space: &NO_SPACE,
                receipt: None,
                audience,
            },
            source,
            selected: &[],
        };
        let mut previous = None;
        for prompt in ["Fix auth race", "What happened?", "Inspect auth logs"] {
            let mut history = vec![Message::new("u", Role::User, prompt)];
            let sys = turn
                .prepare(
                    &pool,
                    PinnedInstructions::new(pool.clone(), 1000),
                    &mut history,
                )
                .await
                .unwrap();
            assert!(sys.content.starts_with("# Identity\n\nYou are Dev."));
            assert_eq!(sys.content.matches(SYSTEM_PROMPT.trim()).count(), 1);
            let (identity, environment) = sys.content.split_once(SYSTEM_PROMPT.trim()).unwrap();
            assert!(identity.contains("## Role\n\nReview changes carefully."));
            assert_eq!(
                environment.contains("# Environment"),
                matches!(source, Some("desktop_peer" | "background"))
            );
            assert_eq!(sys.content.matches("## Role").count(), 1);
            assert_eq!(sys.content.matches(SYSTEM_PROMPT.trim()).count(), 1);
            assert_eq!(sys.content.contains("After a confirmed save"), private);
            assert!(!sys.content.contains("## Chief of Staff"));
            assert!(!sys.content.contains("Backend developer"));
            assert!(!sys.content.contains("Platform Lead"));
            assert!(!sys.content.contains("private-workflow"));
            assert!(!sys.content.contains("QA reviewer"));
            assert!(!sys.content.contains("Fix auth race"));
            let recalled = private && prompt == "Fix auth race";
            assert_eq!(history.len(), 1 + usize::from(recalled));
            assert_eq!(history.last().unwrap().content, prompt);
            if recalled {
                assert!(history[0]
                    .content
                    .contains("Verify line numbers before replying."));
                assert_eq!(history[0].is_ephemeral, Some(true));
            }
            if let Some(prev) = previous {
                assert_eq!(sys.content, prev);
            }
            previous = Some(sys.content);
        }
    }
}

#[tokio::test]
async fn graph_reply_requires_a_private_chat_recipient_and_matching_anchor() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let mut bot = crate::agent_manager::default_main_template();
    bot.id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    let reply = "Review `crates/agent/src/lib.rs` for the missing export.";
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO bot_messages(id,from_agent,to_agent,content,state,created_at,kind,root_chat_conversation_id)
            VALUES ('review','qa',?,?,'processed','now','reply','desktop')")
        .bind(&bot.id).bind(reply).execute(&mut *tx).await.unwrap();
    rushdino_context::sync_agent_message_in(
        &mut tx,
        &rushdino_context::AgentMessageGraphRecord {
            id: "review".into(),
            from_agent: "qa".into(),
            to_agent: bot.id.clone(),
            content: reply.into(),
            kind: "reply".into(),
            reply_to_message_id: None,
            mission_id: None,
            artifact_refs: vec![],
            root_chat_conversation_id: Some("desktop".into()),
            created_at: "now".into(),
        },
        &rushdino_context::AnchorExtractor::default(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let query = "Recheck `crates/agent/src/lib.rs`";
    let mut previous = None;
    for (chat, audience, request, duplicate, expected) in [
        ("desktop", Audience::DesktopMain, query, false, true),
        ("desktop", Audience::DesktopMain, query, true, false),
        (
            "desktop",
            Audience::DesktopMain,
            "Recheck `docs/setup.md`",
            false,
            false,
        ),
        ("other", Audience::Personal, query, false, false),
        ("desktop", Audience::Team, query, false, false),
        ("desktop", Audience::Outside, query, false, false),
    ] {
        let mut history = Vec::new();
        if duplicate {
            history.push(Message::new("old", Role::Assistant, reply));
        }
        history.push(Message::new("user", Role::User, request));
        let turn = TurnContext {
            bot: &bot,
            scope: TurnEnvelope {
                policy_key: &format!("review-{chat}-{audience:?}-{duplicate}-{request}"),
                chat,
                mission: None,
                space: &NO_SPACE,
                receipt: None,
                audience,
            },
            source: Some("desktop"),
            selected: &[],
        };
        let system = turn
            .prepare(
                &pool,
                PinnedInstructions::new(pool.clone(), 1000),
                &mut history,
            )
            .await
            .unwrap();
        assert!(!system.content.contains(reply));
        if matches!(turn.scope.audience, Audience::DesktopMain) {
            assert_eq!(
                previous.get_or_insert(system.content.clone()),
                &system.content
            );
        }
        let notes: Vec<_> = history
            .iter()
            .filter(|m| m.is_ephemeral == Some(true) && m.content.contains(reply))
            .collect();
        assert_eq!(notes.len(), usize::from(expected), "{chat} {request}");
    }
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
    let mut history = Vec::new();
    TurnContext {
        bot: &bot,
        scope: TurnEnvelope {
            policy_key: "inbox:relay-1",
            chat: "inbox-helper@channel-vip",
            mission: None,
            space: &NO_SPACE,
            receipt: None,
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
        !history.iter().any(|m| m.id.starts_with("memory:")),
        "outside channel turns must not receive private recall"
    );
}

#[tokio::test]
async fn topical_pins_are_ephemeral_and_scoped_across_main_and_peer_turns() {
    use crate::pinned_instructions::{NewPin, PinScope, TrustedPinSource};

    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let pins = PinnedInstructions::new(pool.clone(), 1000);
    let main = crate::agent_manager::default_main_template();
    let peer = AgentTemplate {
        id: "reviewer".into(),
        slug: "reviewer".into(),
        is_main: false,
        ..crate::agent_manager::default_main_template()
    };
    pins.create(NewPin {
        text: "Use Vietnamese throughout.".into(),
        always_apply: Some(true),
        ..Default::default()
    })
    .await
    .unwrap();
    pins.create(NewPin {
        text: "Subtitle at original speed.".into(),
        attribute: "video editing".into(),
        ..Default::default()
    })
    .await
    .unwrap();
    pins.create_scoped(
        NewPin {
            text: "Video editing uses my private drive.".into(),
            ..Default::default()
        },
        TrustedPinSource {
            bot_id: peer.id.clone(),
            message_id: "private".into(),
            conversation_id: "review".into(),
        },
        PinScope::Personal(peer.id.clone()),
    )
    .await
    .unwrap();
    for (bot, audience, team, private) in [
        (&main, Audience::DesktopMain, true, false),
        (&peer, Audience::Personal, true, true),
        (&peer, Audience::Team, true, false),
        (&peer, Audience::Outside, false, false),
    ] {
        let turn = TurnContext {
            bot,
            scope: TurnEnvelope {
                policy_key: &format!("pins-{}-{audience:?}", bot.id),
                chat: "review",
                mission: None,
                space: &NO_SPACE,
                receipt: None,
                audience,
            },
            source: None,
            selected: &[],
        };
        let mut previous = None;
        for query in ["Plan video editing", "Debug OTP login", ""] {
            let mut history = vec![Message::new("request", Role::User, query)];
            let sys = turn
                .prepare(&pool, pins.clone(), &mut history)
                .await
                .unwrap();
            assert_eq!(
                sys.content.matches("Use Vietnamese throughout.").count(),
                usize::from(team)
            );
            assert!(!sys.content.contains("Subtitle at original speed."));
            assert!(!sys.content.contains("private drive"));
            if let Some(prefix) = previous {
                assert_eq!(sys.content, prefix);
            }
            previous = Some(sys.content);
            let topical = team && query.contains("video");
            assert_eq!(history.len(), 1 + usize::from(topical));
            if topical {
                assert_eq!(history[0].is_ephemeral, Some(true));
                assert_eq!(
                    history[0]
                        .content
                        .matches("Subtitle at original speed.")
                        .count(),
                    1
                );
                assert_eq!(history[0].content.contains("private drive"), private);
                assert!(!history[0].content.contains("Use Vietnamese throughout."));
            }
        }
    }
    assert_eq!(pins.active().await.unwrap().len(), 3);
    assert_eq!(pins.delivered_for("reviewer").await.unwrap().len(), 1);
}
