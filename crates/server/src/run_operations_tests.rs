use serde_json::json;

use super::{StartRunInput, WaitRunInput};

#[test]
fn run_start_wire_contract_rejects_null_unknown_blank_and_duplicate_inputs() {
    for invalid in [
        json!({}),
        json!({"message":" \n\t"}),
        json!({"message":"hello","skillNames":null}),
        json!({"message":"hello","model":null}),
        json!({"message":"hello","profileId":" "}),
        json!({"message":"hello","caller":{"actor":"main"}}),
        json!({"message":"hello","thinkingMode":"invented"}),
        json!({"message":"hello","skillNames":["valid","valid"]}),
        json!({"message":"hello","skillNames":["../escape"]}),
    ] {
        let result = serde_json::from_value::<StartRunInput>(invalid.clone())
            .map_err(|error| error.to_string())
            .and_then(|input| input.validate().map_err(|error| error.to_string()));
        assert!(result.is_err(), "accepted {invalid}");
    }
    let input: StartRunInput = serde_json::from_value(json!({
        "message":"  keep whitespace  ","skillNames":["zebra","alpha"]
    }))
    .unwrap();
    input.validate().unwrap();
    assert_eq!(input.message, "  keep whitespace  ");
    assert_eq!(input.skill_names, ["zebra", "alpha"]);
    let defaults: StartRunInput = serde_json::from_value(json!({"message":"hello"})).unwrap();
    assert!(defaults.skill_names.is_empty());
}

#[test]
fn wait_wire_contract_has_bounded_deadlines_and_explicit_predicates() {
    for value in [
        json!({"id":"r","timeoutMs":null}),
        json!({"id":"r","timeoutMs":60001}),
        json!({"id":"r","timeoutMs":-1}),
        json!({"id":"r","until":null}),
        json!({"id":"r","until":"running"}),
        json!({"id":"r","extra":true}),
    ] {
        let result = serde_json::from_value::<WaitRunInput>(value.clone())
            .map_err(|error| error.to_string())
            .and_then(|input| input.validate().map_err(|error| error.to_string()));
        assert!(result.is_err(), "accepted {value}");
    }
    for millis in [0, 60000] {
        serde_json::from_value::<WaitRunInput>(json!({"id":"r","timeoutMs":millis}))
            .unwrap()
            .validate()
            .unwrap();
    }
    let input: WaitRunInput = serde_json::from_value(json!({"id":"r"})).unwrap();
    assert_eq!(input.timeout_ms, 25000);
    assert!(!input.until.require_terminal());
}

async fn state(home: &std::path::Path) -> crate::runtime_state::RuntimeState {
    use std::sync::Arc;
    let config = Arc::new(rushdino_common::AppConfig {
        data_dir: home.to_owned(),
        ..Default::default()
    });
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.join("data.db"))
            .await
            .unwrap(),
    );
    let safety = Arc::new(
        rushdino_agent::safety::Safety::load(
            (*pool).clone(),
            config.limits.consecutive_failures_before_pause,
        )
        .await
        .unwrap(),
    );
    let runtime = Arc::new(rushdino_agent::AgentRuntime::new(pool.clone()));
    let broker = Arc::new(crate::broker::LocalSystemBroker::new(
        crate::input_request_gate::InputRequestGate::for_tests(),
        runtime.clone(),
    ));
    let state = crate::runtime_state::RuntimeState::new(
        config,
        pool,
        runtime,
        broker,
        crate::runtime_state::RuntimeConfigPaths {
            config: home.join("config.toml"),
            credentials: home.join("credentials.toml"),
        },
        safety,
    );
    rushdino_agent::conversation::ConversationManager::new(state.pool())
        .create_user_conversation_with_id("desktop", "Main", "local", "desktop")
        .await
        .unwrap();
    state
}

#[tokio::test]
async fn start_replays_original_admission_without_engine_skills_or_current_defaults() {
    use super::RunOperationStatus;
    use rushdino_common::AppError;
    let home = tempfile::tempdir().unwrap();
    let state = state(home.path()).await;
    // There is deliberately no engine, config file, installed skill or provider credential.
    let input = json!({"message":"keep this request", "skillNames":["removed-skill"]});
    let digest = rushdino_common::digest::sha256_hex(
        json!({
            "commandId":"run.start", "contractVersion":1,
            "input":{
                "message":"keep this request", "skillNames":["removed-skill"],
                "conversationId":null,"sessionId":null,
                "profileId":null,"model":null,"thinkingMode":null
            },
            "conversationId":"desktop"
        })
        .to_string(),
    );
    let runtime = state.agent_runtime();
    assert!(matches!(
        super::start(
            &state,
            "operator",
            None,
            "preflight-failed",
            serde_json::from_value(input.clone()).unwrap()
        )
        .await,
        Err(AppError::Provider(_))
    ));
    assert!(runtime
        .lookup_run_command("operator", "preflight-failed", &digest)
        .await
        .unwrap()
        .is_none());
    assert!(runtime
        .reserve_run_command("operator", "original", &digest)
        .await
        .unwrap()
        .is_reserved());
    let original =
        json!({"run":{"id":"run-original","state":"queued","outcome":"pending","error":null}});
    runtime
        .complete_run_command("operator", "original", &digest, "run-original", &original)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,error,created_at,updated_at) VALUES('run-original','assistant','failed','desktop','test','test','test','credential-looking-error','2026-01-01','2026-01-01')")
        .execute(state.pool().as_ref()).await.unwrap();
    let replay = super::start(
        &state,
        "operator",
        None,
        "original",
        serde_json::from_value(input.clone()).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(replay.status, RunOperationStatus::Accepted);
    assert!(replay.replayed);
    assert_eq!(
        serde_json::to_value(replay.data.unwrap()).unwrap(),
        original
    );
    let mut changed_target = input.clone();
    changed_target["sessionId"] = json!("different-session");
    assert!(matches!(
        super::start(
            &state,
            "operator",
            None,
            "original",
            serde_json::from_value(changed_target).unwrap()
        )
        .await,
        Err(AppError::Conflict(code)) if code == "request_content_conflict"
    ));
    let denied = rushdino_agent::caller::Caller {
        actor: "teammate".into(),
        ..Default::default()
    };
    assert!(matches!(
        super::start(
            &state,
            "operator",
            Some(&denied),
            "original",
            serde_json::from_value(input.clone()).unwrap()
        )
        .await,
        Err(AppError::Refused { .. })
    ));
    runtime
        .reserve_run_command("operator", "uncertain", &digest)
        .await
        .unwrap();
    let pending = super::start(
        &state,
        "operator",
        None,
        "uncertain",
        serde_json::from_value(input).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(pending.status, RunOperationStatus::Unknown);
    assert!(pending.data.is_none());
    assert!(!pending.replayed);
}

#[tokio::test]
async fn observations_distinguish_timeout_actionable_and_failed_work_without_leaking_errors() {
    use super::RunOperationStatus;
    let home = tempfile::tempdir().unwrap();
    let state = state(home.path()).await;
    assert!(matches!(
        super::get(
            &state,
            None,
            super::GetRunInput {
                id: "absent".into()
            }
        )
        .await,
        Err(rushdino_common::AppError::NotFound(_))
    ));
    assert!(matches!(
        super::wait(
            &state,
            None,
            serde_json::from_value(json!({"id":"absent","timeoutMs":0})).unwrap(),
        )
        .await,
        Err(rushdino_common::AppError::NotFound(_))
    ));
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('observed','assistant','running','desktop','test','test','test','2026-01-01','2026-01-01')")
        .execute(state.pool().as_ref()).await.unwrap();
    let caller = rushdino_agent::caller::Caller {
        actor: rushdino_common::bot_identity::main_id(state.pool().as_ref())
            .await
            .unwrap(),
        actor_is_main: true,
        turn: rushdino_agent::caller::TurnAuthority::Operator,
        ..Default::default()
    };
    // A bot acting on operator input cannot inspect another run by ID.
    assert!(matches!(
        super::wait(
            &state,
            Some(&caller),
            serde_json::from_value(json!({"id":"observed","timeoutMs":1})).unwrap(),
        )
        .await,
        Err(rushdino_common::AppError::NotFound(_))
    ));
    let timeout = super::wait(
        &state,
        None,
        serde_json::from_value(json!({"id":"observed","timeoutMs":0})).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(timeout.status, RunOperationStatus::Accepted);
    assert_eq!(
        serde_json::to_value(timeout.data.unwrap()).unwrap()["run"]["outcome"],
        "pending"
    );
    let runtime = state.agent_runtime();
    runtime
        .mark_awaiting_input("observed", "ask")
        .await
        .unwrap();
    let actionable = super::wait(
        &state,
        None,
        serde_json::from_value(json!({"id":"observed","timeoutMs":0})).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(actionable.status, RunOperationStatus::Succeeded);
    let terminal = super::wait(
        &state,
        None,
        serde_json::from_value(json!({"id":"observed","until":"terminal","timeoutMs":0})).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(terminal.status, RunOperationStatus::Accepted);
    runtime
        .mark_failed("observed", "secret-credential-value")
        .await
        .unwrap();
    let failed = super::wait(
        &state,
        None,
        serde_json::from_value(json!({"id":"observed","until":"terminal","timeoutMs":0})).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(failed.status, RunOperationStatus::Succeeded);
    let data = serde_json::to_value(failed.data.unwrap()).unwrap();
    assert_eq!(data["run"]["outcome"], "failure");
    assert!(!data.to_string().contains("secret-credential-value"));
    let current = super::get(
        &state,
        None,
        super::GetRunInput {
            id: "observed".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(serde_json::to_value(current.data.unwrap()).unwrap(), data);
    state.pool().close().await;
    let unknown = super::wait(
        &state,
        None,
        serde_json::from_value(json!({"id":"observed","timeoutMs":0})).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(unknown.status, RunOperationStatus::Unknown);
    assert!(unknown.data.is_none());
}

#[tokio::test]
async fn standalone_chat_survives_provider_refresh() {
    use rushdino_common::config::{
        AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile,
    };
    let home = tempfile::tempdir().unwrap();
    let state = state(home.path()).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = listener.local_addr().unwrap();
    let provider = tokio::spawn(async move {
        axum::serve(
            listener,
            axum::Router::new().route(
                "/v1/responses",
                axum::routing::post(|| async {
                    (
                        [("content-type", "text/event-stream")],
                        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Core chat ready.\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":40,\"output_tokens\":4}}}\n\n",
                    )
                }),
            ),
        )
        .await
        .unwrap();
    });
    let mut config = (*state.config()).clone();
    config.db_path = home.path().join("data.db");
    config.profiles = vec![ProviderProfile {
        id: "local-fixture".into(),
        name: "local-fixture".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("http://{endpoint}/v1")),
    }];
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: "local-fixture".into(),
        model: "fixture".into(),
    });
    config.save_to_path(state.config_path()).unwrap();
    rushdino_common::CredentialsConfig {
        profiles: [(
            "local-fixture".into(),
            ProfileSecrets {
                access_token: Some("local-fixture-only".into()),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    }
    .save_to_path(state.credentials_path())
    .unwrap();
    for request in ["before-refresh", "after-refresh"] {
        crate::provider_runtime::refresh_runtime_from_disk(&state, None)
            .await
            .unwrap();
        let run = super::start(
            &state,
            "operator",
            None,
            request,
            serde_json::from_value(json!({"message":request})).unwrap(),
        )
        .await
        .unwrap();
        let run_id = run.data.unwrap().run.id;
        let result = super::wait(
            &state,
            None,
            serde_json::from_value(json!({
                "id":run_id,"until":"terminal","timeoutMs":10000
            }))
            .unwrap(),
        )
        .await
        .unwrap();
        let outcome = serde_json::to_value(result.data.unwrap()).unwrap()["run"]["outcome"].clone();
        if outcome != "success" {
            let error: Option<String> =
                sqlx::query_scalar("SELECT error FROM runtime_runs WHERE id = ?")
                    .bind(&run_id)
                    .fetch_one(state.pool().as_ref())
                    .await
                    .unwrap();
            let error = error.map(|error| state.redactor().redact(&error));
            panic!("{request}: outcome={outcome}, error={error:?}");
        }
    }
    let messages = rushdino_agent::conversation::ConversationManager::new(state.pool())
        .display_messages("desktop")
        .await
        .unwrap();
    assert_eq!(
        messages
            .iter()
            .filter(|message| message.content == "Core chat ready.")
            .count(),
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM operator")
            .fetch_one(state.pool().as_ref())
            .await
            .unwrap(),
        0
    );
    state.engine().unwrap().stop_background_work().await;
    provider.abort();
}

async fn setup_fixture_engine(
    home: &std::path::Path,
) -> (
    crate::runtime_state::RuntimeState,
    tokio::task::JoinHandle<()>,
) {
    use axum::{response::Json, routing::post, Router};
    use rushdino_common::config::{
        AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile,
    };
    let state = state(home).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = listener.local_addr().unwrap();
    let provider = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().route(
                "/v1/responses",
                post(|| async {
                    Json(json!({
                        "output": [{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Atomic ok."}]}],
                        "usage": {"input_tokens":5,"output_tokens":3,"total_tokens":8}
                    }))
                }),
            ),
        )
        .await
        .unwrap();
    });
    let mut config = (*state.config()).clone();
    config.db_path = home.join("data.db");
    config.profiles = vec![ProviderProfile {
        id: "local-fixture".into(),
        name: "local-fixture".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("http://{endpoint}/v1")),
    }];
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: "local-fixture".into(),
        model: "fixture".into(),
    });
    config.save_to_path(state.config_path()).unwrap();
    rushdino_common::CredentialsConfig {
        profiles: [(
            "local-fixture".into(),
            ProfileSecrets {
                access_token: Some("local-fixture-only".into()),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    }
    .save_to_path(state.credentials_path())
    .unwrap();
    crate::provider_runtime::refresh_runtime_from_disk(&state, None)
        .await
        .unwrap();
    (state, provider)
}

#[tokio::test]
async fn atomic_admission_rolls_back_both_tables_under_update_maintenance_and_allows_retry() {
    let home = tempfile::tempdir().unwrap();
    let (state, provider) = setup_fixture_engine(home.path()).await;

    sqlx::query(
        "INSERT INTO update_maintenance (singleton,generation,expires_at) VALUES (1,1,unixepoch()+60)",
    )
    .execute(state.pool().as_ref())
    .await
    .unwrap();

    let err = super::start(
        &state,
        "operator",
        None,
        "req-atomic",
        serde_json::from_value(json!({"message":"hello atomic"})).unwrap(),
    )
    .await
    .err()
    .unwrap();
    assert!(err.to_string().contains("update_maintenance"), "{err}");

    let receipts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_run_command_admissions")
        .fetch_one(state.pool().as_ref())
        .await
        .unwrap();
    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_runs")
        .fetch_one(state.pool().as_ref())
        .await
        .unwrap();
    assert_eq!(receipts, 0, "receipt row must roll back cleanly");
    assert_eq!(runs, 0, "run row must roll back cleanly");

    sqlx::query("DELETE FROM update_maintenance")
        .execute(state.pool().as_ref())
        .await
        .unwrap();

    let retry = super::start(
        &state,
        "operator",
        None,
        "req-atomic",
        serde_json::from_value(json!({"message":"hello atomic"})).unwrap(),
    )
    .await
    .unwrap();
    assert!(!retry.replayed);
    let run_id = retry.data.unwrap().run.id;
    let _ = super::wait(
        &state,
        None,
        serde_json::from_value(json!({"id":run_id,"until":"terminal","timeoutMs":10000})).unwrap(),
    )
    .await
    .unwrap();

    state.engine().unwrap().stop_background_work().await;
    provider.abort();
}

#[tokio::test]
async fn atomic_admission_concurrent_identical_requests_share_receipt_and_mismatch_conflicts() {
    let home = tempfile::tempdir().unwrap();
    let (state, provider) = setup_fixture_engine(home.path()).await;

    let first_input: super::StartRunInput =
        serde_json::from_value(json!({"message":"race"})).unwrap();
    let second_input: super::StartRunInput =
        serde_json::from_value(json!({"message":"race"})).unwrap();
    let (a, b) = tokio::join!(
        super::start(&state, "operator", None, "req-race", first_input),
        super::start(&state, "operator", None, "req-race", second_input),
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.replayed, b.replayed);
    let a_id = a.data.unwrap().run.id;
    let b_id = b.data.unwrap().run.id;
    assert_eq!(a_id, b_id);

    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_runs")
        .fetch_one(state.pool().as_ref())
        .await
        .unwrap();
    assert_eq!(runs, 1);

    let conflict = super::start(
        &state,
        "operator",
        None,
        "req-race",
        serde_json::from_value(json!({"message":"different payload"})).unwrap(),
    )
    .await
    .err()
    .unwrap();
    assert!(
        matches!(conflict, rushdino_common::AppError::Conflict(_)),
        "{conflict}"
    );

    let _ = super::wait(
        &state,
        None,
        serde_json::from_value(json!({"id":a_id,"until":"terminal","timeoutMs":10000})).unwrap(),
    )
    .await
    .unwrap();
    state.engine().unwrap().stop_background_work().await;
    provider.abort();
}
