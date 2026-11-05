//! Recoverable turns serialize delegations so their approval checkpoints have one active path.
//!
//! Failure modes this guards:
//! - a later delegation starts before the earlier checkpoint continuation is complete;
//! - serial dispatch drops a teammate's work or result.

use std::time::Duration;

use serde_json::json;

use crate::support::tool_llm::ToolHarness;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recoverable_delegations_keep_checkpoint_order_and_both_results() {
    let home = tempfile::tempdir().expect("disposable home");
    rushdino_common::starter_team::seed(home.path()).expect("seed the shared team");
    let h = ToolHarness::start(home.path(), |_| {}).await;

    let research = "Research the saffron tea market in Hanoi.";
    let writing = "Write a two-line saffron tea tagline.";
    let input = json!({"steps": [[
        {"tool": "delegate", "args": {"agent_name": "stego", "task": research}},
        {"tool": "delegate", "args": {"agent_name": "parasaur", "task": writing}}
    ]]});
    h.llm
        .final_replies
        .lock()
        .unwrap()
        .insert(input.to_string(), "Both teammates answered.".into());
    for (task, report) in [(research, "done: market notes"), (writing, "done: tagline")] {
        h.llm
            .final_replies
            .lock()
            .unwrap()
            .insert(task.into(), report.into());
    }
    // A phrase only Stego's own system prompt carries, so Main's request is not the one held.
    let paused = h.llm.pause_request_containing("teal stegosaurus");

    let run = h
        .api
        .post(
            "/api/runs",
            json!({"message": input.to_string(), "conversationId": "desktop"}),
        )
        .await;
    let run_id = run["id"].as_str().expect("run id").to_owned();
    tokio::time::timeout(Duration::from_secs(20), paused.wait_for_request())
        .await
        .expect("Stego's turn reached the provider");

    // Stego is held at the provider; the durable parent must not start its next tool.
    let writer_reached = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let seen = {
                let requests = h.requests.lock().unwrap();
                requests.iter().any(|request| {
                    let Some(messages) = request["messages"].as_array() else {
                        return false;
                    };
                    let is_parasaur = messages.iter().any(|message| {
                        matches!(message["role"].as_str(), Some("system" | "developer"))
                            && crate::support::text_of(message)
                                .contains("You are Parasaur, a violet parasaurolophus")
                    });
                    is_parasaur
                        && messages.iter().any(|message| {
                            message["role"] == "user" && crate::support::text_of(message) == writing
                        })
                })
            };
            if seen {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    paused.release();
    assert!(
        writer_reached.is_err(),
        "Parasaur started before the prior recoverable delegation settled: {:?}",
        h.requests
            .lock()
            .unwrap()
            .iter()
            .flat_map(|request| request["messages"].as_array().into_iter().flatten())
            .filter(|message| message["role"] == "user")
            .map(crate::support::text_of)
            .collect::<Vec<_>>()
    );

    let completed = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(completed["state"], "completed", "{completed}");
    let requests = h.requests.lock().unwrap().clone();
    for report in ["done: market notes", "done: tagline"] {
        assert!(
            requests.iter().any(|request| {
                request["messages"].as_array().is_some_and(|messages| {
                    messages.iter().any(|message| {
                        message["role"] == "tool"
                            && crate::support::text_of(message).contains(report)
                    })
                })
            }),
            "the caller received the teammate's result: {report}"
        );
    }
    crate::support::server::write_artifact(
        "recoverable_delegation_order.json",
        &json!({
            "run": completed, "requests": requests,
        }),
    );
    h.stop().await;
}
