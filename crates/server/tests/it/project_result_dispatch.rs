//! Project result synthesis dispatch through the production router and a
//! recorded LLM. Writes `$CARGO_TARGET_TMPDIR/project_result_dispatch.json`.
//!
//! Failure modes this guards:
//! - one Project result that cannot be dispatched holds back every later
//!   result, so other conversations never get their answer.
use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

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

/// Waits for Main's answer to `run` in the desktop chat.
async fn answer(h: &ToolHarness, run: &str) -> Option<Value> {
    let id = format!("project-result-{run}");
    for _ in 0..200 {
        let chat = h.api.get("/api/conversations/desktop").await;
        if let Some(found) = chat["messages"]
            .as_array()
            .and_then(|all| all.iter().find(|m| m["id"] == id.as_str()).cloned())
        {
            return Some(found);
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    None
}

#[tokio::test]
async fn a_result_that_cannot_be_dispatched_does_not_hold_back_the_others() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("Main summarized the result.".into());
    let (project, _) = h.create_project("Dispatch").await;
    let first = request(&h, &project, "first request").await;
    answer(&h, &first).await.expect("first answer");

    // A copy of the first request whose synthesis is pinned to a profile
    // that no longer exists, queued ahead of every other result.
    let pool = h.state.pool();
    let mut tx = pool.begin().await.expect("tx");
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
    let delivered = answer(&h, &second).await;
    assert!(
        delivered.is_some(),
        "the broken result held back the next one"
    );
    assert!(
        answer(&h, "broken-project-run").await.is_none(),
        "the broken result was expected to stay undelivered"
    );

    write_artifact(
        "project_result_dispatch.json",
        &json!({"first": first, "second": second, "delivered": delivered}),
    );
    h.stop().await;
}
