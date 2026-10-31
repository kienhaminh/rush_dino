//! Delegations a turn makes in one step run side by side, one session per teammate.
//!
//! Failure modes this guards:
//! - the second teammate waits until the first one finishes (delegations run one at a time);
//! - parallel delegations fail or lose a teammate's result.

use std::time::Duration;

use serde_json::json;

use crate::support::tool_llm::ToolHarness;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_step_delegations_to_two_teammates_overlap() {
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

    // Stego is held at the provider; Parasaur's turn must still arrive.
    let writer_reached = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let seen = h.requests.lock().unwrap().iter().any(|request| {
                request["messages"]
                    .as_array()
                    .is_some_and(|messages| messages.iter().any(|m| m["content"] == writing))
            });
            if seen {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    paused.release();
    assert!(
        writer_reached.is_ok(),
        "Parasaur waited for Stego: delegations ran one at a time"
    );

    let completed = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(completed["state"], "completed", "{completed}");
    h.stop().await;
}
