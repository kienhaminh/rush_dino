use rushdino_common::models::DESKTOP_CONVERSATION_ID;

use super::accepts_new_work;

#[tokio::test]
async fn assistant_usage_metrics_record_the_execution_provider_and_model() {
    use rushdino_providers::types::{ChatResponse, Usage};

    let (_runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    let metrics = crate::usage_metrics_store::UsageMetricsStore::new(pool.clone());
    sqlx::query(
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES ('assistant-conversation', 'Assistant test', 'test', datetime('now'), datetime('now'))",
    )
    .execute(pool.as_ref())
    .await
    .expect("conversation row");
    let response = ChatResponse {
        content: "done".to_owned(),
        tool_calls: Vec::new(),
        rich_content: None,
        usage: Some(Usage {
            prompt_tokens: 13,
            completion_tokens: 5,
            total_tokens: 18,
            ..Usage::default()
        }),
        finish_reason: "stop".to_owned(),
        total_ms: Some(120),
        ttft_ms: Some(35),
        thinking: None,
        anthropic_content: None,
    };
    let execution_identity = crate::tracing::ModelIdentity {
        provider: "openai-codex".to_owned(),
        model: "gpt-6.1-terra".to_owned(),
        auth_method: "oauth".to_owned(),
    };

    crate::engine::persist_usage_metric_from_execution(
        &metrics,
        "assistant-conversation",
        &response,
        &execution_identity,
    )
    .await;

    let row = sqlx::query(
        "SELECT provider, model, auth_method, prompt_tokens, completion_tokens, total_tokens, ttft_ms, total_ms \
         FROM usage_metrics WHERE conversation_id = ?1",
    )
    .bind("assistant-conversation")
    .fetch_one(pool.as_ref())
    .await
    .expect("usage row");
    use sqlx::Row;
    assert_eq!(row.get::<String, _>("provider"), "openai-codex");
    assert_eq!(row.get::<String, _>("model"), "gpt-6.1-terra");
    assert_eq!(row.get::<String, _>("auth_method"), "oauth");
    assert_eq!(row.get::<i64, _>("prompt_tokens"), 13);
    assert_eq!(row.get::<i64, _>("completion_tokens"), 5);
    assert_eq!(row.get::<i64, _>("total_tokens"), 18);
    assert_eq!(row.get::<i64, _>("ttft_ms"), 35);
    assert_eq!(row.get::<i64, _>("total_ms"), 120);
}

#[test]
fn main_and_background_sessions_keep_their_rules() {
    assert!(accepts_new_work("desktop", DESKTOP_CONVERSATION_ID, "main"));
    assert!(!accepts_new_work("desktop", "old-desktop", "main"));
    for actor in ["dino", "vy"] {
        assert!(accepts_new_work(
            "desktop_peer",
            &format!("desktop-peer:{actor}"),
            actor
        ));
        assert!(accepts_new_work(
            "telegram_dm",
            &format!("telegram-dm:{actor}:12:34"),
            actor
        ));
        assert!(!accepts_new_work(
            "desktop_peer",
            "desktop-peer:other",
            actor
        ));
        assert!(!accepts_new_work(
            "telegram_dm",
            "telegram-dm:other:12:34",
            actor
        ));
    }
    assert!(!accepts_new_work("background", "bg-1", "main"));
}

#[tokio::test]
async fn runtime_events_persist_tool_outcomes_without_a_transport_sink() {
    use std::sync::Arc;

    use tokio::sync::mpsc;

    use crate::{react_loop::StreamingEvent, runtime::AgentRuntime};

    let runtime = Arc::new(AgentRuntime::in_memory().await.0);
    let (run, _) = runtime
        .submit_assistant_run("session", "conversation", "Test", "test", "test", "test")
        .await
        .expect("submit run");
    let (tx, rx) = mpsc::channel(16);
    for (tool, is_error) in [("read", false), ("shell", true)] {
        tx.send(StreamingEvent::ToolStart {
            tool_call_id: tool.to_owned(),
            tool_name: tool.to_owned(),
            args: serde_json::json!({}),
        })
        .await
        .expect("queue tool start");
        tx.send(StreamingEvent::ToolEnd {
            tool_call_id: tool.to_owned(),
            tool_name: tool.to_owned(),
            result: "tool result".to_owned(),
            is_error,
        })
        .await
        .expect("queue tool end");
    }
    drop(tx);

    super::forward_runtime_events(runtime.clone(), run.id.clone(), rx).await;

    let detail = runtime
        .get_run_detail(&run.id, 20)
        .await
        .expect("run detail");
    assert!(detail.snapshot.active_tool.is_none());
    let tools: Vec<_> = detail
        .events
        .iter()
        .filter_map(|event| {
            event
                .tool_name
                .as_deref()
                .map(|tool| (event.event_type.as_str(), tool))
        })
        .collect();
    for expected in [
        ("tool_started", "read"),
        ("tool_finished", "read"),
        ("tool_started", "shell"),
        ("tool_failed", "shell"),
    ] {
        assert!(tools.contains(&expected), "missing {expected:?}: {tools:?}");
    }
}

#[tokio::test]
async fn forward_runtime_events_publishes_ephemeral_deltas_and_resets_without_sqlite() {
    use std::sync::Arc;
    use tokio::sync::mpsc;

    use crate::{
        engine::live_stream::LiveStreamBus, react_loop::StreamingEvent, runtime::AgentRuntime,
    };

    let runtime = Arc::new(AgentRuntime::in_memory().await.0);
    let bus = Arc::new(LiveStreamBus::new());
    let (mut rx_bus, _) = bus.subscribe("conv-live");
    let (tx, rx) = mpsc::channel(16);

    tx.send(StreamingEvent::ThinkingDelta {
        thinking: "thinking...".to_owned(),
    })
    .await
    .unwrap();
    tx.send(StreamingEvent::TextDelta {
        text: "partial answer".to_owned(),
    })
    .await
    .unwrap();
    tx.send(StreamingEvent::DraftReset).await.unwrap();
    tx.send(StreamingEvent::TextDelta {
        text: "final answer".to_owned(),
    })
    .await
    .unwrap();
    drop(tx);

    super::forward_runtime_events_with_live_stream(
        runtime,
        "run-1".to_owned(),
        Some("conv-live".to_owned()),
        Some(bus.clone()),
        rx,
    )
    .await;

    let d1 = rx_bus.try_recv().unwrap();
    assert_eq!(d1.thinking_delta, "thinking...");
    assert!(!d1.reset);
    let d2 = rx_bus.try_recv().unwrap();
    assert_eq!(d2.text_delta, "partial answer");
    let d3 = rx_bus.try_recv().unwrap();
    assert!(d3.reset);
    let d4 = rx_bus.try_recv().unwrap();
    assert_eq!(d4.text_delta, "final answer");
}

mod recovery {
    use tokio::sync::oneshot;

    use super::super::PendingAssistantRuns;
    use crate::engine::{AssistantRunJob, AssistantRunOutput};
    use crate::runtime::{AgentRuntime, AssistantRunParams, RunOriginMetadata, RunState};

    type Reply = oneshot::Receiver<Result<AssistantRunOutput, String>>;

    async fn insert(runtime: &AgentRuntime, run_id: &str) {
        runtime
            .insert_assistant_run(
                run_id,
                AssistantRunParams {
                    session_id: "conv-1",
                    conversation_id: "conv-1",
                    title: run_id,
                    input_text: run_id,
                    provider: "openai",
                    model: "gpt-5",
                    fallback_profile_id: None,
                    origin: RunOriginMetadata::default(),
                    parent_session_id: None,
                    parent_run_id: None,
                    selected_skills: &[],
                },
            )
            .await
            .expect("insert run");
    }

    fn job(run_id: &str) -> (AssistantRunJob, Reply) {
        let (tx, rx) = oneshot::channel();
        let job = AssistantRunJob {
            bot_id: "main".into(),
            run_id: run_id.to_owned(),
            session_id: "conv-1".to_owned(),
            conversation_id: "conv-1".to_owned(),
            user_input: run_id.to_owned(),
            origin: super::super::AdmissionOrigin::DirectOperator,
            provider_override: None,
            provider_name: "openai".to_owned(),
            model: "gpt-5".to_owned(),
            thinking_level_override: None,
            mission_id: None,
            ephemeral_context: Vec::new(),
            recovery_attempt: 0,
            completion_tx: Some(tx),
        };
        (job, rx)
    }

    /// Inserts `run_id` and admits it with a held job.
    async fn admit(
        runtime: &AgentRuntime,
        pending: &PendingAssistantRuns,
        run_id: &str,
    ) -> (bool, Reply) {
        insert(runtime, run_id).await;
        let (job, rx) = job(run_id);
        let (_, start_now) = pending.admit(runtime, job).await.expect("admit");
        (start_now, rx)
    }

    /// Refuses every write that would start a run, leaving others through.
    async fn refuse_starts(pool: &sqlx::SqlitePool) {
        sqlx::query(
            "CREATE TRIGGER refuse_start BEFORE UPDATE ON runtime_runs \
             WHEN NEW.state = 'running' BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .execute(pool)
        .await
        .expect("create trigger");
    }

    #[tokio::test]
    async fn admission_failures_leave_no_job_and_set_terminal_state() {
        enum Case {
            RefusedLane,
            OneReadFailure,
            PersistentReadFailure,
            AbortWithReadFailure,
            DeletedRow,
        }

        for (case, id, expected_state) in [
            (Case::RefusedLane, "refused", Some(RunState::Failed)),
            (Case::OneReadFailure, "unread-once", Some(RunState::Failed)),
            (
                Case::PersistentReadFailure,
                "unread-all",
                Some(RunState::Failed),
            ),
            (
                Case::AbortWithReadFailure,
                "aborting",
                Some(RunState::Aborted),
            ),
            (Case::DeletedRow, "deleted", None),
        ] {
            let (runtime, pool) = AgentRuntime::in_memory().await;
            let pending = PendingAssistantRuns::default();
            if expected_state.is_some() {
                insert(&runtime, id).await;
            }
            match case {
                Case::RefusedLane => refuse_starts(&pool).await,
                Case::OneReadFailure => runtime.fail_next_reads(1),
                Case::PersistentReadFailure => runtime.fail_next_reads(3),
                Case::AbortWithReadFailure => {
                    sqlx::query("UPDATE runtime_runs SET abort_requested=1 WHERE id=?1")
                        .bind(id)
                        .execute(pool.as_ref())
                        .await
                        .expect("request abort");
                    runtime.fail_next_reads(1);
                }
                Case::DeletedRow => {}
            }

            let (held, _rx) = job(id);
            assert!(pending.admit(&runtime, held).await.is_err(), "{id}");
            assert!(pending.take(id).await.is_none(), "{id}");
            if let Some(state) = expected_state {
                runtime.fail_next_reads(0);
                let run = runtime.get_run(id).await.expect("run");
                assert_eq!(run.state, state, "{id}");
                if matches!(case, Case::PersistentReadFailure) {
                    assert_eq!(
                        run.error.as_deref(),
                        Some("The run could not enter its conversation lane.")
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn a_reset_answers_the_waiter_of_the_run_it_took_out_of_the_queue() {
        let runtime = AgentRuntime::in_memory().await.0;
        let pending = PendingAssistantRuns::default();
        let (started, _active) = admit(&runtime, &pending, "active").await;
        assert!(started);
        pending.take("active").await.expect("the worker takes it");
        let (started, queued) = admit(&runtime, &pending, "queued").await;
        assert!(!started);

        let cleared = runtime.delete_session_runs("conv-1").await.expect("reset");
        pending.clear(&cleared).await;
        let answer = queued.await.expect("the waiter is answered");
        assert_eq!(
            answer.err().as_deref(),
            Some("run cleared by a session reset")
        );

        // The active run's worker moves the lane on, and the chat takes work.
        runtime
            .finish_assistant_run("active")
            .await
            .expect("finish the active run");
        let (started, _) = admit(&runtime, &pending, "after").await;
        assert!(started);
    }

    /// A rebuilt engine shares the old one's lanes: the engine that ends the active run
    /// finds the run the new engine queued behind it, and gives it back to that engine.
    #[tokio::test]
    async fn a_run_queued_on_a_rebuilt_engine_is_found_when_the_old_engine_moves_the_lane() {
        let home = tempfile::tempdir().unwrap();
        let pool = std::sync::Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let runtime = std::sync::Arc::new(AgentRuntime::new(pool.clone()));
        let old = super::authority::engine_on(home.path(), pool.clone(), runtime.clone()).await;
        let new = super::authority::engine_on(home.path(), pool, runtime.clone()).await;

        insert(&runtime, "active").await;
        let (active, _active_reply) = job("active");
        old.pending_assistant_runs
            .hold(active, Some(old.clone()))
            .await;
        let (_, started) = runtime
            .start_admitted_run("active", "conv-1")
            .await
            .expect("admit the active run");
        assert!(started);
        old.pending_assistant_runs
            .take("active")
            .await
            .expect("the old engine's worker takes it");

        insert(&runtime, "queued").await;
        let (queued, _queued_reply) = job("queued");
        new.pending_assistant_runs
            .hold(queued, Some(new.clone()))
            .await;
        let (_, started) = runtime
            .start_admitted_run("queued", "conv-1")
            .await
            .expect("queue behind the active run");
        assert!(!started);

        runtime
            .mark_completed("active", "done")
            .await
            .expect("complete");
        let moved_to = runtime
            .finish_assistant_run("active")
            .await
            .expect("finish");
        let held = old
            .pending_assistant_runs
            .next_job(&runtime, moved_to)
            .await
            .expect("the old engine finds the run the new engine queued");
        assert_eq!(held.job.run_id, "queued");
        assert!(std::sync::Arc::ptr_eq(
            held.engine.as_ref().expect("its engine"),
            &new
        ));
        let queued = runtime.get_run("queued").await.expect("queued run");
        assert_eq!(queued.state, RunState::Running);
    }

    #[tokio::test]
    async fn the_lane_fails_and_passes_a_run_without_a_job() {
        let runtime = AgentRuntime::in_memory().await.0;
        let pending = PendingAssistantRuns::default();
        admit(&runtime, &pending, "active").await;
        pending.take("active").await.expect("the worker takes it");
        insert(&runtime, "orphan").await;
        runtime
            .start_admitted_run("orphan", "conv-1")
            .await
            .expect("queue a run with no job");
        admit(&runtime, &pending, "next").await;

        runtime
            .mark_completed("active", "done")
            .await
            .expect("complete");
        let moved_to = runtime
            .finish_assistant_run("active")
            .await
            .expect("finish");
        let next = pending
            .next_job(&runtime, moved_to)
            .await
            .expect("a job to run");
        assert_eq!(next.job.run_id, "next");
        let orphan = runtime.get_run("orphan").await.expect("orphan run");
        assert_eq!(orphan.state, RunState::Failed);
    }
}

mod authority {
    use std::sync::Arc;

    use async_trait::async_trait;
    use rushdino_common::config::{AuthMethod, CapabilitiesConfig, TracingConfig};
    use rushdino_providers::{CompletionsProvider, Provider};

    use super::super::{prepare::resolve_turn, AdmissionOrigin};
    use crate::{
        background_processes::BackgroundProcesses,
        background_scope::BackgroundKind,
        caller::TurnAuthority,
        engine::{deps::EngineBuildInput, AgentConfig, AgentEngine},
        pinned_instructions::{NewPin, PinScope, PinnedInstructions, TrustedPinSource},
        runtime::{AgentRuntime, AssistantRunParams, RunOriginMetadata},
        system_broker::{
            ImageGenerator, InputRequest, InputRequestResult, ShellExecRequest, ShellExecResult,
            ShellExecutor, UserInputBroker,
        },
    };

    struct TestBroker;

    #[async_trait]
    impl ShellExecutor for TestBroker {
        async fn execute_shell(
            &self,
            _request: ShellExecRequest,
        ) -> rushdino_common::Result<ShellExecResult> {
            Err(rushdino_common::AppError::Agent("unused".into()))
        }
    }

    #[async_trait]
    impl UserInputBroker for TestBroker {
        async fn request_user_input(
            &self,
            _request: InputRequest,
        ) -> rushdino_common::Result<InputRequestResult> {
            Err(rushdino_common::AppError::Agent("unused".into()))
        }
    }

    impl ImageGenerator for TestBroker {}

    async fn test_engine(home: &std::path::Path) -> Arc<AgentEngine> {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let runtime = Arc::new(AgentRuntime::new(pool.clone()));
        engine_on(home, pool, runtime).await
    }

    /// An engine over `runtime`, as the server builds one each time settings change.
    pub(super) async fn engine_on(
        home: &std::path::Path,
        pool: Arc<sqlx::SqlitePool>,
        runtime: Arc<AgentRuntime>,
    ) -> Arc<AgentEngine> {
        rushdino_common::init::ensure_rushdino_dir_at(home).unwrap();
        let provider = Arc::new(Provider::OpenRouter(CompletionsProvider::new(
            "http://127.0.0.1:0".to_owned(),
            "mock-model".to_owned(),
            Some("key".to_owned()),
            Some("openrouter".to_owned()),
        )));
        let engine = AgentEngine::new(
            EngineBuildInput {
                skills: crate::SkillManager::new(home.join("skills")),
                provider,
                pool,
                home_dir: home.to_path_buf(),
                tinyfish_api_key: None,
                tinyfish_search_endpoint: "https://example.invalid".to_owned(),
                allowed_external_hosts: Vec::new(),
                gemini_api_key: None,
                config: AgentConfig::default(),
                thinking_level_override: None,
                runtime,
                system_broker: Arc::new(TestBroker),
                jev: None,
                tracing_config: TracingConfig::default(),
                trace_secrets: Vec::new(),
                shared_redactor: None,
                safety: crate::safety::test_safety().await,
                capabilities: CapabilitiesConfig::default(),
                background: None,
                background_processes: BackgroundProcesses::new(home.join("bg")),
                tool_contributors: Vec::new(),
                attachment_hydrator: None,
                image_artifact_sink: None,
            },
            "openrouter".to_owned(),
            AuthMethod::ApiKey,
        )
        .unwrap();
        engine.hydrate_bots().await.unwrap();
        Arc::new(engine)
    }

    #[test]
    fn resolve_turn_denies_operator_to_untrusted_and_channel_sources() {
        for source in ["desktop", "desktop_peer"] {
            assert_eq!(
                resolve_turn(AdmissionOrigin::DirectOperator, None, Some(source)),
                TurnAuthority::Operator
            );
            assert_eq!(
                resolve_turn(AdmissionOrigin::Untrusted, None, Some(source)),
                TurnAuthority::Agent
            );
        }
        let dm = Some(rushdino_common::models::TELEGRAM_DM_SOURCE);
        assert_eq!(
            resolve_turn(AdmissionOrigin::DirectOperator, None, dm),
            TurnAuthority::Operator
        );
        assert_eq!(
            resolve_turn(AdmissionOrigin::Untrusted, None, dm),
            TurnAuthority::Agent
        );
        assert_eq!(
            resolve_turn(AdmissionOrigin::DirectOperator, None, Some("desktop")),
            TurnAuthority::Operator
        );
        assert_eq!(
            resolve_turn(AdmissionOrigin::DirectOperator, None, Some("session")),
            TurnAuthority::Operator
        );
        assert_eq!(
            resolve_turn(AdmissionOrigin::DirectOperator, None, Some("channel")),
            TurnAuthority::Agent
        );
        assert_eq!(
            resolve_turn(AdmissionOrigin::DirectOperator, None, Some("agent")),
            TurnAuthority::Agent
        );
        assert_eq!(
            resolve_turn(AdmissionOrigin::DirectOperator, None, None),
            TurnAuthority::Agent
        );
        assert_eq!(
            resolve_turn(AdmissionOrigin::Untrusted, None, Some("desktop")),
            TurnAuthority::Agent
        );
        assert_eq!(
            resolve_turn(AdmissionOrigin::Untrusted, None, Some("session")),
            TurnAuthority::Agent
        );
        assert_eq!(
            resolve_turn(AdmissionOrigin::Untrusted, None, Some("channel")),
            TurnAuthority::Agent
        );
        assert_eq!(
            resolve_turn(
                AdmissionOrigin::DirectOperator,
                Some(BackgroundKind::MachineReview),
                Some("desktop")
            ),
            TurnAuthority::Background
        );
        assert_eq!(
            resolve_turn(AdmissionOrigin::Untrusted, None, Some("background")),
            TurnAuthority::Background
        );
    }

    #[tokio::test]
    async fn untrusted_turns_never_receive_operator_authority_or_channel_pins() {
        let home = tempfile::tempdir().unwrap();
        let engine = test_engine(home.path()).await;
        engine
            .conversation
            .create_user_conversation_with_id("desktop", "Desktop", "local", "desktop")
            .await
            .unwrap();
        engine
            .conversation
            .create_user_conversation_with_id("channel-tg1", "Channel: TG", "local", "channel")
            .await
            .unwrap();
        PinnedInstructions::new(engine.pool.clone(), 2000)
            .create(NewPin {
                always_apply: Some(true),
                text: "SECRET_OFFICE_PIN_NEVER_FOR_CHANNELS".to_owned(),
                attribute: "style".to_owned(),
                ..Default::default()
            })
            .await
            .unwrap();

        let main_id = rushdino_common::bot_identity::main_id(engine.pool.as_ref())
            .await
            .unwrap();
        PinnedInstructions::new(engine.pool.clone(), 2000)
            .create_scoped(
                NewPin {
                    always_apply: Some(true),
                    text: "PERSONAL_MAIN_INSTRUCTION".into(),
                    ..Default::default()
                },
                TrustedPinSource {
                    bot_id: main_id.clone(),
                    message_id: "operator-message".into(),
                    conversation_id: "desktop".into(),
                },
                PinScope::Personal(main_id),
            )
            .await
            .unwrap();

        for (run_id, conv_id, origin, expected_turn, expect_pin) in [
            (
                "r-op-desktop",
                "desktop",
                AdmissionOrigin::DirectOperator,
                TurnAuthority::Operator,
                true,
            ),
            (
                "r-teammate-wake",
                "desktop",
                AdmissionOrigin::Untrusted,
                TurnAuthority::Agent,
                true,
            ),
            (
                "r-channel-untrusted",
                "channel-tg1",
                AdmissionOrigin::Untrusted,
                TurnAuthority::Agent,
                false,
            ),
            (
                "r-channel-direct",
                "channel-tg1",
                AdmissionOrigin::DirectOperator,
                TurnAuthority::Agent,
                false,
            ),
        ] {
            engine
                .runtime
                .insert_assistant_run(
                    run_id,
                    AssistantRunParams {
                        session_id: conv_id,
                        conversation_id: conv_id,
                        title: run_id,
                        input_text: "hello",
                        provider: "openrouter",
                        model: "mock-model",
                        fallback_profile_id: None,
                        origin: RunOriginMetadata::default(),
                        parent_session_id: None,
                        parent_run_id: None,
                        selected_skills: &[],
                    },
                )
                .await
                .unwrap();
            let prepared = engine
                .prepare_assistant_turn(
                    &engine.agent_manager.get_main(),
                    run_id,
                    conv_id,
                    "hello",
                    origin,
                    "openrouter",
                    "mock-model",
                    &[],
                    &[],
                    false,
                    None,
                )
                .await
                .unwrap();
            assert_eq!(prepared.turn, expected_turn, "{run_id}");
            let sys = &prepared.messages[0].content;
            assert_eq!(
                sys.contains("PERSONAL_MAIN_INSTRUCTION"),
                expected_turn == TurnAuthority::Operator,
                "{run_id}"
            );
            assert_eq!(
                sys.contains("SECRET_OFFICE_PIN_NEVER_FOR_CHANNELS"),
                expect_pin,
                "{run_id}"
            );
        }
    }
}
