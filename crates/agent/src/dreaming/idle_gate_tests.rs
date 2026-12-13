use std::sync::Arc;

use chrono::{Duration, Utc};
use rushdino_common::config::DreamingConfig;
use rushdino_providers::{CompletionsProvider, Provider};

use super::{bot_ready_for_silent_commit, flush_staged_for_idle_bots, STAGED_GATE_REASON};
use crate::{
    dreaming::{
        consolidate::{infer_memory_scope, Consolidator, Plan},
        measure::Measurer,
        records::{pending_edits, DerivedRecord, DreamChange},
    },
    observations::{Evidence, Observation, ObservationKind, Provenance},
};

fn guidance_record(id: &str, target: &str, memory_scope: &str, text: &str) -> DerivedRecord {
    DerivedRecord {
        id: id.to_owned(),
        kind: "guidance".to_owned(),
        subject: "team".to_owned(),
        attribute: format!("attr-{id}"),
        claim_scope: "global".to_owned(),
        memory_scope: memory_scope.to_owned(),
        polarity: "positive".to_owned(),
        conditions: format!("when testing {id}"),
        target: Some(target.to_owned()),
        issue: Some(format!("issue-{id}")),
        tier: "short_term".to_owned(),
        text: text.to_owned(),
        qualifiers: Vec::new(),
        evidence: Vec::new(),
        status: "proposed".to_owned(),
        version: 0,
        created_at: "2026-12-03T00:00:00Z".to_owned(),
        updated_at: "2026-12-03T00:00:00Z".to_owned(),
    }
}

fn proposed_add_change(id: &str, record_id: &str) -> DreamChange {
    let mut change = DreamChange::new("dream", "add", "proposed");
    change.id = id.to_owned();
    change.record_id = Some(record_id.to_owned());
    change.base_version = Some(0);
    change
}

#[tokio::test]
async fn active_run_or_pending_inbox_blocks_silent_commit() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    sqlx::query(
        "INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'running', '2026-12-03T00:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query("INSERT INTO bots (id, slug, display_name) VALUES ('dddddddd-dddd-4ddd-8ddd-dddddddddddd', 'writer', 'Writer')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    // Writer has a pending inbox message (or active run); main is completely idle.
    sqlx::query(
        "INSERT INTO agent_messages (id, from_agent, to_agent, content, state, created_at) \
         VALUES ('msg-1', 'main', 'dddddddd-dddd-4ddd-8ddd-dddddddddddd', 'write draft', 'pending', '2026-12-03T00:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();

    let provider = Provider::OpenRouter(CompletionsProvider::new(
        "http://127.0.0.1:9".to_owned(),
        "noop".to_owned(),
        None,
        Some("openrouter".to_owned()),
    ));
    let choice = crate::background_model::BackgroundChoice {
        provider: Arc::new(provider),
        provider_name: "openrouter".into(),
        profile_id: None,
        model: "noop".into(),
    };
    let judge = crate::dreaming::judge::DreamJudge::new(None, None, &choice.provider, "noop");
    let main = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    let routes = crate::dreaming::routing::DreamRoutes::single_for_test(&main, &choice, judge);
    let consolidator = Consolidator {
        pool: &pool,
        routes: &routes,
        scope_bot: &main,
        base_prompt: "",
        dream_id: "dream",
        max_operations: 10,
        token_budget: 10_000,
        pin_max_chars: 200,
        idle_commit_cooldown_minutes: 15,
        calibration_tripped: false,
    };

    let mut plan = Plan::default();
    plan.records.push(guidance_record(
        "rec-main",
        "main",
        "general",
        "When replying, stay concise.",
    ));
    plan.records.push(guidance_record(
        "rec-dddddddd-dddd-4ddd-8ddd-dddddddddddd",
        "agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd",
        "bot:dddddddd-dddd-4ddd-8ddd-dddddddddddd",
        "When drafting, include tests.",
    ));
    let mut team = guidance_record(
        "rec-team",
        "team",
        "general",
        "When replying, use plain language.",
    );
    for bot in [main.as_str(), "dddddddd-dddd-4ddd-8ddd-dddddddddddd"] {
        let observation = format!("correction-{bot}");
        sqlx::query(
            "INSERT INTO observations (id, source_id, provenance, kind, content, evidence_json, created_at) \
             VALUES (?1, ?1, 'user', 'correction', 'Use plain language', json_object('agentId',?2), 'now')",
        )
        .bind(&observation)
        .bind(bot)
        .execute(pool.as_ref())
        .await
        .unwrap();
        team.evidence.push(observation);
    }
    plan.records.push(team);
    for (episode, applies) in [
        ("Reply to this message", true),
        ("Translate verbatim", false),
    ] {
        plan.cases.push((
            "rec-team".into(),
            "chg-team".into(),
            episode.into(),
            applies,
            main.clone(),
            "noop".into(),
        ));
    }
    plan.changes
        .push(proposed_add_change("chg-team", "rec-team"));
    plan.changes
        .push(proposed_add_change("chg-main", "rec-main"));
    plan.changes.push(proposed_add_change(
        "chg-dddddddd-dddd-4ddd-8ddd-dddddddddddd",
        "rec-dddddddd-dddd-4ddd-8ddd-dddddddddddd",
    ));
    plan.operations = 3;

    consolidator.commit(plan, None, 0).await.unwrap();

    let main_status: (String, String) = sqlx::query_as(
        "SELECT c.status, r.status FROM dream_changes c JOIN derived_records r ON r.id=c.record_id WHERE c.id='chg-main'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(
        (main_status.0.as_str(), main_status.1.as_str()),
        ("applied", "active")
    );

    // Shared rules affect future frozen prompts, so a busy peer does not delay them.
    let team_status: String =
        sqlx::query_scalar("SELECT status FROM dream_changes WHERE id='chg-team'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(team_status, "applied");

    let writer_status: (String, Option<String>, Option<String>, String) = sqlx::query_as(
        "SELECT c.status, c.gate, c.gate_reason, r.status \
         FROM dream_changes c JOIN derived_records r ON r.id=c.record_id WHERE c.id='chg-dddddddd-dddd-4ddd-8ddd-dddddddddddd'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(writer_status.0, "proposed");
    assert_eq!(writer_status.1.as_deref(), Some("auto"));
    assert_eq!(writer_status.2.as_deref(), Some(STAGED_GATE_REASON));
    assert_eq!(writer_status.3, "proposed");

    // Staged edits show up in pending_edits so a follow-up dream does not re-propose them.
    let pending = pending_edits(pool.as_ref()).await.unwrap();
    assert!(
        pending.contains(&(
            "add".to_owned(),
            vec![(
                "rec-dddddddd-dddd-4ddd-8ddd-dddddddddddd".to_owned(),
                Some(0)
            )]
        )),
        "{pending:?}"
    );
}

#[tokio::test]
async fn hot_cache_cooldown_defers_commit_until_bot_sleeps() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    let now = Utc::now();
    let recent = (now - Duration::minutes(5)).to_rfc3339();

    sqlx::query(
        "INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'completed', ?1)",
    )
    .bind(&recent)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO bots (id, slug, display_name) VALUES ('dddddddd-dddd-4ddd-8ddd-dddddddddddd', 'writer', 'Writer')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, conversation_id, title, provider, model, created_at, completed_at, updated_at) \
         VALUES ('run-1', 'inbox', 'completed', 'inbox-dddddddd-dddd-4ddd-8ddd-dddddddddddd', 'Draft', 'test', 'test-model', ?1, ?1, ?1)",
    )
    .bind(&recent)
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, memory_scope, polarity, target, text, status, version, created_at, updated_at) \
         VALUES ('rec-w', 'guidance', 'team', 'style', 'global', 'bot:dddddddd-dddd-4ddd-8ddd-dddddddddddd', 'positive', 'agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd', 'When drafting, cite sources.', 'proposed', 0, ?1, ?1)",
    )
    .bind(&recent)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO dream_changes (id, dream_id, operation, record_id, base_version, status, gate, gate_reason, created_at) \
         VALUES ('chg-w', 'dream', 'add', 'rec-w', 0, 'proposed', 'auto', ?1, ?2)",
    )
    .bind(STAGED_GATE_REASON)
    .bind(&recent)
    .execute(&pool)
    .await
    .unwrap();

    // Within 15-minute hot-cache cooldown: remains staged.
    assert!(!bot_ready_for_silent_commit(
        &pool,
        "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
        Duration::minutes(15),
        now
    )
    .await
    .unwrap());
    assert_eq!(
        flush_staged_for_idle_bots(&pool, Duration::minutes(15), now)
            .await
            .unwrap(),
        0
    );

    // Past cooldown: commits silently with zero wake-ups (no agent_messages or new runtime_runs).
    let later = now + Duration::minutes(20);
    assert_eq!(
        flush_staged_for_idle_bots(&pool, Duration::minutes(15), later)
            .await
            .unwrap(),
        1
    );

    let (chg_status, rec_status): (String, String) = sqlx::query_as(
        "SELECT c.status, r.status FROM dream_changes c JOIN derived_records r ON r.id=c.record_id WHERE c.id='chg-w'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (chg_status.as_str(), rec_status.as_str()),
        ("applied", "active")
    );

    let inbox_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agent_messages")
        .fetch_one(&pool)
        .await
        .unwrap();
    let run_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_runs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(inbox_count, 0);
    assert_eq!(run_count, 1);
}

#[tokio::test]
async fn per_bot_guidance_reaches_only_target_bot_and_respects_per_target_budget() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'completed', '2026-12-03T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (id, target, text, evidence, created_at) in [
        (
            "m-strong",
            "main",
            "When replying to user, verify paths.",
            "[\"o1\",\"o2\"]",
            "2026-12-03T00:00:01Z",
        ),
        (
            "m-weak",
            "main",
            "When replying to user, keep replies short.",
            "[\"o3\"]",
            "2026-12-03T00:00:02Z",
        ),
        (
            "w-strong",
            "agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd",
            "When drafting code, include unit tests.",
            "[\"o4\",\"o5\"]",
            "2026-12-03T00:00:03Z",
        ),
        (
            "w-weak",
            "agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd",
            "When drafting docs, add a short summary.",
            "[\"o6\"]",
            "2026-12-03T00:00:04Z",
        ),
        (
            "r-only",
            "agent:reviewer",
            "When reviewing PRs, inspect diffs first.",
            "[\"o7\",\"o8\"]",
            "2026-12-03T00:00:05Z",
        ),
    ] {
        sqlx::query(
            "INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, memory_scope, polarity, target, text, evidence_json, status, version, created_at, updated_at) \
             VALUES (?1, 'guidance', 'team', ?1, 'global', 'general', 'positive', ?2, ?3, ?4, 'active', 1, ?5, ?5)",
        )
        .bind(id)
        .bind(target)
        .bind(text)
        .bind(evidence)
        .bind(created_at)
        .execute(&pool)
        .await
        .unwrap();
    }

    // Budget of 50 chars per target retires only the weaker item of `main` and of `agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd`
    // independently, keeping both strong items active.
    let settings = DreamingConfig {
        guidance_budget_chars: 50,
        ..DreamingConfig::default()
    };
    let provider = Provider::OpenRouter(CompletionsProvider::new(
        "http://127.0.0.1:9".to_owned(),
        "noop".to_owned(),
        None,
        Some("openrouter".to_owned()),
    ));
    let choice = crate::background_model::BackgroundChoice {
        provider: Arc::new(provider),
        provider_name: "openrouter".into(),
        profile_id: None,
        model: "noop".into(),
    };
    let judge =
        crate::dreaming::judge::DreamJudge::new(None, None, &choice.provider, &choice.model);
    let routes = crate::dreaming::routing::DreamRoutes::single_for_test("main", &choice, judge);
    let measurer = Measurer {
        pool: &pool,
        routes: &routes,
        dream_id: "dream",
        settings: &settings,
    };
    measurer.verdicts().await.unwrap();

    let statuses: Vec<(String, String)> =
        sqlx::query_as("SELECT id, status FROM derived_records ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let map: std::collections::HashMap<_, _> = statuses.into_iter().collect();
    assert_eq!(map["m-strong"], "active");
    assert_eq!(map["m-weak"], "retired");
    assert_eq!(map["w-strong"], "active");
    assert_eq!(map["w-weak"], "retired");
    assert_eq!(map["r-only"], "active");
}

#[tokio::test]
async fn memory_scope_inferred_from_project_and_bot_evidence() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO mission_folders (mission_id, folder, space_id) VALUES ('m-alpha', '/tmp/alpha', 'proj-alpha')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO agent_messages (id, from_agent, to_agent, content, mission_id, root_chat_conversation_id, created_at) \
         VALUES ('am-1', 'main', 'coder', 'fix build', 'm-alpha', 'desktop', '2026-12-03T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let obs = |conv: Option<&str>, agent: Option<&str>| Observation {
        id: "o1".to_owned(),
        sequence: 1,
        source_id: "s1".to_owned(),
        provenance: Provenance::User,
        kind: ObservationKind::Feedback,
        signal: None,
        content: "example".to_owned(),
        evidence: Evidence {
            conversation_id: conv.map(str::to_owned),
            agent_id: agent.map(str::to_owned),
            ..Evidence::default()
        },
        created_at: "2026-12-03T00:00:00Z".to_owned(),
    };

    // Case A: Guidance targeting peer bot -> bot:<id>.
    assert_eq!(
        infer_memory_scope(
            &pool,
            "guidance",
            Some("agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd"),
            &[]
        )
        .await
        .unwrap(),
        "bot:dddddddd-dddd-4ddd-8ddd-dddddddddddd"
    );

    // Case B: Memory supported only by project-pinned conversation -> project:<id>.
    let proj_obs = obs(Some("inbox-coder@desktop"), Some("coder"));
    assert_eq!(
        infer_memory_scope(&pool, "memory", None, &[&proj_obs])
            .await
            .unwrap(),
        "project:proj-alpha"
    );

    // Case C: Memory supported only by one peer bot with no project -> bot:<id>.
    let bot_obs = obs(Some("inbox-dddddddd-dddd-4ddd-8ddd-dddddddddddd"), None);
    assert_eq!(
        infer_memory_scope(&pool, "memory", None, &[&bot_obs])
            .await
            .unwrap(),
        "bot:dddddddd-dddd-4ddd-8ddd-dddddddddddd"
    );

    // Case D: Mixed conversations -> general.
    let mixed_a = obs(Some("inbox-dddddddd-dddd-4ddd-8ddd-dddddddddddd"), None);
    let mixed_b = obs(Some("desktop"), None);
    assert_eq!(
        infer_memory_scope(&pool, "memory", None, &[&mixed_a, &mixed_b])
            .await
            .unwrap(),
        "general"
    );
}
