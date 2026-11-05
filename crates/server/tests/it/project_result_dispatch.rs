//! Project result synthesis dispatch through the production router and a
//! recorded LLM. Writes `$CARGO_TARGET_TMPDIR/project_result_dispatch.json`.
//!
//! Failure modes this guards:
//! - one Project result that cannot be dispatched holds back every later
//!   result, so other conversations never get their answer.
//! - a synthesis whose lane admission fails once is given up on, and the
//!   chat gets the fallback instead of Main's summary.
//! - a request to a Project that does not exist is a server error instead
//!   of not found.
use reqwest::{Method, StatusCode};
use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider};
use serde_json::json;

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

async fn start(home: &std::path::Path) -> ToolHarness {
    ToolHarness::start_with_credentials(
        home,
        |config| {
            config.profiles[0].provider_kind = Provider::OpenAI;
            config.profiles[0].auth_method = AuthMethod::ApiKey;
            config.profiles[0].base_url = config.profiles[0]
                .base_url
                .as_ref()
                .map(|url| format!("{url}/v1"));
        },
        |credentials| {
            credentials.profiles.insert(
                "recorded".into(),
                ProfileSecrets {
                    api_key: Some("recorded-test-key".into()),
                    ..Default::default()
                },
            );
        },
    )
    .await
}

/// Sends `message` from Main to the Project and returns its run id.
async fn request(h: &ToolHarness, project: &str, message: &str) -> String {
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": message, "conversationId": "desktop", "projectId": project})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    run["id"].as_str().expect("run id").to_owned()
}

#[tokio::test]
async fn a_result_that_cannot_be_dispatched_does_not_hold_back_the_others() {
    let home = tempfile::tempdir().expect("home");
    let h = start(home.path()).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("Main summarized the result.".into());
    let (project, _) = h.create_project("Dispatch").await;
    let first = request(&h, &project, "first request").await;
    h.message_in("desktop", &format!("project-result-{first}"))
        .await;

    // A copy of the first request whose synthesis is pinned to a profile
    // that no longer exists, queued ahead of every other result. The
    // engine keeps writing, so this read-then-write takes the write lock
    // up front.
    let pool = h.state.pool();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.expect("tx");
    let synthesis: String = sqlx::query_scalar(
        "SELECT synthesis_run_id FROM project_result_synthesis WHERE project_run_id=?",
    )
    .bind(&first)
    .fetch_one(&mut *tx)
    .await
    .expect("first synthesis");
    for (from, to, state) in [
        (&first, "broken-project-run", "completed"),
        (&synthesis, "broken-synthesis-run", "queued"),
    ] {
        for statement in [
            "CREATE TEMP TABLE copied AS SELECT * FROM runtime_runs WHERE id=?1",
            "UPDATE copied SET id=?2, state=?3, fallback_profile_id='missing-profile'",
            "INSERT INTO runtime_runs SELECT * FROM copied",
            "DROP TABLE copied",
        ] {
            sqlx::query(statement)
                .bind(from)
                .bind(to)
                .bind(state)
                .execute(&mut *tx)
                .await
                .expect(statement);
        }
    }
    sqlx::query(
        "INSERT INTO project_result_synthesis \
         (project_run_id,conversation_id,input_text,synthesis_run_id,created_at) \
         VALUES ('broken-project-run','desktop','{}','broken-synthesis-run','2000-01-01T00:00:00Z')",
    )
    .execute(&mut *tx)
    .await
    .expect("broken synthesis");
    tx.commit().await.expect("commit");

    let second = request(&h, &project, "second request").await;
    // Results are dispatched oldest first, so the broken one was tried first.
    let delivered = h
        .message_in("desktop", &format!("project-result-{second}"))
        .await;
    let chat = h.api.get("/api/conversations/desktop").await;
    assert!(
        !chat["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|m| m["id"] == "project-result-broken-project-run"),
        "the broken result was expected to stay undelivered"
    );

    write_artifact(
        "project_result_dispatch.json",
        &json!({"first": first, "second": second, "delivered": delivered}),
    );
    h.stop().await;
}

#[tokio::test]
async fn a_synthesis_refused_its_lane_once_is_summarized_on_the_next_pass() {
    let home = tempfile::tempdir().expect("home");
    let h = start(home.path()).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("Main summarized the result.".into());
    let (project, _) = h.create_project("Refused").await;
    let pool = h.state.pool();
    sqlx::query(
        "CREATE TRIGGER refuse_synthesis BEFORE UPDATE ON runtime_runs \
         WHEN NEW.state = 'running' AND OLD.source = 'project_synthesis' \
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .execute(pool.as_ref())
    .await
    .expect("create trigger");

    let run = request(&h, &project, "refused request").await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    let synthesis = loop {
        let found: Option<String> = sqlx::query_scalar(
            "SELECT synthesis_run_id FROM project_result_synthesis WHERE project_run_id=?",
        )
        .bind(&run)
        .fetch_optional(pool.as_ref())
        .await
        .expect("synthesis row")
        .flatten();
        if let Some(found) = found {
            break found;
        }
        assert!(tokio::time::Instant::now() < deadline, "no synthesis run");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    // Dispatch passes run one at a time, so a retry pass rewriting the row
    // shows the admission after the insert was refused.
    let row = |pool: std::sync::Arc<sqlx::SqlitePool>, id: String| async move {
        sqlx::query_as::<_, (String, String)>(
            "SELECT state, updated_at FROM runtime_runs WHERE id=?",
        )
        .bind(id)
        .fetch_one(pool.as_ref())
        .await
        .expect("synthesis run")
    };
    let (_, inserted_at) = row(pool.clone(), synthesis.clone()).await;
    let state = loop {
        let (state, updated_at) = row(pool.clone(), synthesis.clone()).await;
        if state != "queued" || updated_at != inserted_at {
            break state;
        }
        assert!(tokio::time::Instant::now() < deadline, "no retry pass");
        if let Some(engine) = h.state.engine_opt() {
            engine.project_requests.notify.notify_one();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    assert_eq!(
        state, "queued",
        "a refused synthesis waits for the next pass"
    );

    sqlx::query("DROP TRIGGER refuse_synthesis")
        .execute(pool.as_ref())
        .await
        .expect("drop trigger");
    let delivered = h
        .message_in("desktop", &format!("project-result-{run}"))
        .await;
    assert_eq!(delivered["content"], "Main summarized the result.");
    let notifications: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM user_notifications WHERE message_id=? AND kind='outcome'",
    )
    .bind(format!("project-result-{run}"))
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(
        notifications, 1,
        "the actual Main synthesis must publish an outcome intent with its message"
    );

    write_artifact(
        "project_result_dispatch_refused.json",
        &json!({"run": run, "synthesis": synthesis, "delivered": delivered}),
    );
    h.stop().await;
}

#[tokio::test]
async fn a_request_to_an_unknown_project_is_not_found() {
    let home = tempfile::tempdir().expect("home");
    let h = start(home.path()).await;
    let (status, body) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": "hello", "conversationId": "desktop", "projectId": "proj_missing"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body.to_string().contains("proj_missing"), "{body}");
}

#[tokio::test]
async fn telegram_main_relay_keeps_its_authenticated_origin() {
    use rushdino_agent::{
        caller::{Caller, Turn},
        caller_tokens::CALLER_TOKEN_HEADER,
    };
    let home = tempfile::tempdir().unwrap();
    let h = start(home.path()).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("Project result for Telegram.".into());
    let (project, _) = h.create_project("Telegram origin").await;
    let pool = h.state.pool();
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('telegram-relay','Telegram','telegram','2026-11-05T00:00:00Z','2026-11-05T00:00:00Z')").execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO telegram_chat_bindings(bot_id,chat_id,user_id,conversation_id,created_at) VALUES(123,456,456,'telegram-relay','2026-11-05T00:00:00Z')").execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,session_id,conversation_id,title,provider,model,created_at,updated_at) VALUES('telegram-origin-run','assistant','running','telegram:123:1','telegram-relay','Telegram origin','openai','gpt-6.1-terra','2026-11-05T00:00:00Z','2026-11-05T00:00:00Z')").execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO telegram_updates(bot_id,update_id,chat_id,user_id,conversation_id,state,run_id,chat_type,created_at,updated_at) VALUES(123,1,456,456,'telegram-relay','running','telegram-origin-run','private','2026-11-05T00:00:00Z','2026-11-05T00:00:00Z')").execute(pool.as_ref()).await.unwrap();
    let token = crate::support::caller_token(
        &h.state,
        Caller {
            actor: "main".into(),
            turn: Turn::Main,
            conversation: Some("telegram-relay".into()),
            session: Some("telegram:123:1".into()),
            run: Some("telegram-origin-run".into()),
            ..Default::default()
        },
    );
    let client = reqwest::Client::new();
    for origin in [Some("desktop"), Some("another-chat"), None] {
        let mut body = json!({"message":"Summarize this Project.","projectId":project});
        if let Some(origin) = origin {
            body["conversationId"] = json!(origin);
        }
        let response = client
            .post(format!("{}/api/runs", h.api.base))
            .header(CALLER_TOKEN_HEADER, token.secret())
            .json(&body)
            .send()
            .await
            .unwrap();
        if origin.is_some() {
            assert!(!response.status().is_success());
            continue;
        }
        let status = response.status();
        let run: serde_json::Value = response.json().await.unwrap();
        assert!(status.is_success(), "{status}: {run}");
        let id = run["id"].as_str().unwrap();
        let stored: String = sqlx::query_scalar(
            "SELECT origin_conversation_id FROM runtime_run_projects WHERE run_id=?",
        )
        .bind(id)
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
        assert_eq!(stored, "telegram-relay");
        let session: Option<String> =
            sqlx::query_scalar("SELECT origin_session_id FROM project_requests WHERE run_id=?")
                .bind(id)
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(session.as_deref(), Some("telegram:123:1"));
        let message = h
            .message_in("telegram-relay", &format!("project-result-{id}"))
            .await;
        let destination: String =
            sqlx::query_scalar("SELECT conversation_id FROM user_notifications WHERE message_id=?")
                .bind(format!("project-result-{id}"))
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(destination, "telegram-relay");
        write_artifact(
            "telegram_project_origin.json",
            &json!({"run":id,"origin":stored,"message":message}),
        );
    }
    let response = client
        .post(format!("{}/api/runs", h.api.base))
        .header(CALLER_TOKEN_HEADER, token.secret())
        .json(&json!({"message":"Wrong session","projectId":project,"sessionId":"other-session"}))
        .send()
        .await
        .unwrap();
    assert!(!response.status().is_success());
    sqlx::query("UPDATE runtime_runs SET state='completed' WHERE id='telegram-origin-run'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let project_session = format!("project-main-{project}");
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,source,conversation_id,title,provider,model,created_at,updated_at) VALUES('project-main-origin-run','assistant','running','project_main',?,'Project relay','openai','gpt-6.1-terra','2026-11-05T00:00:00Z','2026-11-05T00:00:00Z')").bind(&project_session).execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO runtime_run_projects(run_id,project_id,agent_id,session_id,origin_conversation_id,root_run_id) VALUES('project-main-origin-run',?,'main',?,'telegram-relay','telegram-origin-run')").bind(&project).bind(&project_session).execute(pool.as_ref()).await.unwrap();
    let project_token = crate::support::caller_token(
        &h.state,
        Caller {
            actor: "main".into(),
            turn: Turn::Main,
            project: Some(project.clone()),
            conversation: Some(project_session.clone()),
            session: Some(project_session),
            run: Some("project-main-origin-run".into()),
            root_run: Some("project-main-origin-run".into()),
            root_conversation: Some("telegram-relay".into()),
            root_session: Some("telegram:123:1".into()),
            ..Default::default()
        },
    );
    let response = client
        .post(format!("{}/api/runs", h.api.base))
        .header(CALLER_TOKEN_HEADER, project_token.secret())
        .json(&json!({"message":"Continue Project work","projectId":project}))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let nested: serde_json::Value = response.json().await.unwrap();
    assert!(status.is_success(), "{nested}");
    let nested_id = nested["id"].as_str().unwrap();
    h.message_in("telegram-relay", &format!("project-result-{nested_id}"))
        .await;
    sqlx::query("UPDATE runtime_runs SET state='completed' WHERE id='project-main-origin-run'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("UPDATE runtime_runs SET state='running' WHERE id='telegram-origin-run'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("UPDATE telegram_updates SET chat_type='group' WHERE bot_id=123 AND update_id=1")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let response = client
        .post(format!("{}/api/runs", h.api.base))
        .header(CALLER_TOKEN_HEADER, token.secret())
        .json(&json!({"message":"Group must not relay","projectId":project}))
        .send()
        .await
        .unwrap();
    assert!(!response.status().is_success());
    h.stop().await;
}
