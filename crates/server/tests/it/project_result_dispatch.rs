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
use serde_json::json;

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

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
    let h = ToolHarness::start(home.path(), |_| {}).await;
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
    let h = ToolHarness::start(home.path(), |_| {}).await;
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

    write_artifact(
        "project_result_dispatch_refused.json",
        &json!({"run": run, "synthesis": synthesis, "delivered": delivered}),
    );
    h.stop().await;
}

#[tokio::test]
async fn a_request_to_an_unknown_project_is_not_found() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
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
