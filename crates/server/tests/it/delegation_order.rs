//! Recoverable turns run delegations to different teammates side by side.
//!
//! Failure modes this guards:
//! - the second teammate waits until the first has left the provider;
//! - parallel dispatch drops a teammate's work or result.

use std::time::Duration;

use rushdino_agent::tools::delegate_to_agent::session_waits;
use serde_json::json;

use crate::support::tool_llm::ToolHarness;

/// Serializes delegation-slot tests in this process so they don't contend on DELEGATION_SLOTS (cap 4).
static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recoverable_delegations_overlap_and_keep_both_results() {
    let _lock = TEST_LOCK.lock().await;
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
    let paused = h.llm.pause_every_request_containing("on the RushDino team");

    let run = h
        .api
        .post(
            "/api/runs",
            json!({"message": input.to_string(), "conversationId": "desktop"}),
        )
        .await;
    let run_id = run["id"].as_str().expect("run id").to_owned();
    paused.wait_for_matching(2).await;
    paused.release_all();

    let completed = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(completed["state"], "completed", "{completed}");
    assert_eq!(
        completed["outputText"], "Both teammates answered.",
        "Main's one answer: {completed}"
    );
    let assistants: Vec<String> = sqlx::query_scalar(
        "SELECT content FROM messages WHERE conversation_id='desktop' AND role='assistant'",
    )
    .fetch_all(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(
        assistants
            .iter()
            .filter(|content| content.contains("Both teammates answered."))
            .count(),
        1,
        "one operator-facing reply: {assistants:?}"
    );
    assert!(
        assistants
            .iter()
            .all(|content| !content.contains("done: market notes")
                && !content.contains("done: tagline")),
        "teammate reports are not extra operator messages: {assistants:?}"
    );
    let stego = home.path().join("agents/stego/workspace");
    let parasaur = home.path().join("agents/parasaur/workspace");
    assert!(stego.is_dir() && parasaur.is_dir());
    assert_ne!(stego, parasaur, "teammates share a write scope");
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

fn teammate_user_tasks(requests: &[serde_json::Value], marker: &str) -> Vec<String> {
    requests
        .iter()
        .filter_map(|request| {
            let messages = request["messages"].as_array()?;
            let is_teammate = messages.iter().any(|message| {
                matches!(message["role"].as_str(), Some("system" | "developer"))
                    && crate::support::text_of(message).contains(marker)
            });
            if !is_teammate {
                return None;
            }
            messages
                .iter()
                .rev()
                .find(|message| message["role"] == "user")
                .map(crate::support::text_of)
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_delegations_to_one_teammate_do_not_overlap() {
    let _lock = TEST_LOCK.lock().await;
    let home = tempfile::tempdir().expect("disposable home");
    rushdino_common::starter_team::seed(home.path()).expect("seed the shared team");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let first = "First Stego task: list the tea stalls.";
    let second = "Second Stego task: name the best stall.";
    let input = json!({"steps": [[
        {"tool": "delegate", "args": {"agent_name": "stego", "task": first}},
        {"tool": "delegate", "args": {"agent_name": "stego", "task": second}}
    ]]});
    h.llm
        .final_replies
        .lock()
        .unwrap()
        .insert(input.to_string(), "Stego did both.".into());
    for task in [first, second] {
        h.llm
            .final_replies
            .lock()
            .unwrap()
            .insert(task.into(), format!("done: {task}"));
    }
    let paused = h.llm.pause_every_request_containing("teal stegosaurus");
    let run = h
        .api
        .post(
            "/api/runs",
            json!({"message": input.to_string(), "conversationId": "desktop"}),
        )
        .await;
    let run_id = run["id"].as_str().expect("run id").to_owned();
    paused.wait_for_matching(1).await;
    // Absence has no signal: bound the "second Stego must not arrive while the first is held" check.
    let overlapped = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let tasks = teammate_user_tasks(&h.requests.lock().unwrap(), "teal stegosaurus");
            if tasks.len() > 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    let tasks = teammate_user_tasks(&h.requests.lock().unwrap(), "teal stegosaurus");
    assert!(
        overlapped.is_err(),
        "Stego's session had two provider calls at once: {tasks:?}"
    );
    assert_eq!(tasks.len(), 1, "one Stego turn at a time: {tasks:?}");
    paused.release();
    paused.wait_for_matching(2).await;
    paused.release_all();
    let completed = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(completed["state"], "completed", "{completed}");
    let tasks = teammate_user_tasks(&h.requests.lock().unwrap(), "teal stegosaurus");
    assert!(tasks.iter().any(|task| task == first) && tasks.iter().any(|task| task == second));
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fifth_top_level_delegation_waits_for_a_slot() {
    let _lock = TEST_LOCK.lock().await;
    let home = tempfile::tempdir().expect("disposable home");
    rushdino_common::starter_team::seed(home.path()).expect("seed the shared team");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let tasks = [
        ("stego", "Slot task for Stego."),
        ("parasaur", "Slot task for Parasaur."),
        ("ankylo", "Slot task for Ankylo."),
        ("bronto", "Slot task for Bronto."),
        ("rex", "Slot task for Rex."),
    ];
    let calls: Vec<_> = tasks
        .iter()
        .map(|(agent, task)| json!({"tool": "delegate", "args": {"agent_name": agent, "task": task}}))
        .collect();
    let input = json!({"steps": [calls]});
    h.llm
        .final_replies
        .lock()
        .unwrap()
        .insert(input.to_string(), "All five answered.".into());
    for (_, task) in tasks {
        h.llm
            .final_replies
            .lock()
            .unwrap()
            .insert((*task).to_owned(), format!("done: {task}"));
    }
    let paused = h.llm.pause_every_request_containing("on the RushDino team");
    let run = h
        .api
        .post(
            "/api/runs",
            json!({"message": input.to_string(), "conversationId": "desktop"}),
        )
        .await;
    let run_id = run["id"].as_str().expect("run id").to_owned();
    paused.wait_for_matching(4).await;
    // Absence has no signal: bound the "fifth must not start while four slots are held" check.
    let fifth_early = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let count =
                teammate_user_tasks(&h.requests.lock().unwrap(), "on the RushDino team").len();
            if count >= 5 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        fifth_early.is_err(),
        "a fifth teammate started before a slot freed: {:?}",
        teammate_user_tasks(&h.requests.lock().unwrap(), "on the RushDino team")
    );
    paused.release();
    paused.wait_for_matching(5).await;
    paused.release_all();
    let completed = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(completed["state"], "completed", "{completed}");
    h.stop().await;
}

/// Parasaur hands Stego two tasks in one batch: Stego's one session serves them in turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nested_same_teammate_calls_do_not_overlap() {
    let _lock = TEST_LOCK.lock().await;
    let home = tempfile::tempdir().expect("disposable home");
    rushdino_common::starter_team::seed(home.path()).expect("seed the shared team");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let first = "First nested Stego task: list the tea stalls.";
    let second = "Second nested Stego task: name the best stall.";
    let parasaur_task = json!({"steps": [[
        {"tool": "delegate", "args": {"agent_name": "stego", "task": first}},
        {"tool": "delegate", "args": {"agent_name": "stego", "task": second}}
    ]]})
    .to_string();
    let input = json!({"steps": [[
        {"tool": "delegate", "args": {"agent_name": "parasaur", "task": parasaur_task}}
    ]]});
    {
        let mut replies = h.llm.final_replies.lock().unwrap();
        replies.insert(input.to_string(), "Main completed.".into());
        replies.insert(parasaur_task.clone(), "Parasaur completed.".into());
    }
    // Stego answers its task directly instead of replaying the steps in its parent context.
    *h.llm.responder.lock().unwrap() =
        Some(std::sync::Arc::new(move |body: &serde_json::Value| {
            let task = crate::support::text_of(body["messages"].as_array()?.last()?);
            [first, second]
                .contains(&task.as_str())
                .then(|| format!("done: {task}"))
        }));
    let paused = h.llm.pause_every_request_containing("teal stegosaurus");
    let waits_before = session_waits("stego");
    let run = h
        .api
        .post(
            "/api/runs",
            json!({"message": input.to_string(), "conversationId": "desktop"}),
        )
        .await;
    let run_id = run["id"].as_str().expect("run id").to_owned();
    paused.wait_for_matching(1).await;
    // Hold that turn until the other task either queues for Stego's session or opens it anyway.
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let opened: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM messages WHERE conversation_id='stego' AND role='user' AND content IN (?, ?)",
            )
            .bind(first)
            .bind(second)
            .fetch_one(h.state.pool().as_ref())
            .await
            .unwrap();
            if opened == 2 || session_waits("stego") > waits_before {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the other Stego task queued for or opened Stego's session");
    paused.release();
    paused.wait_for_matching(2).await;
    paused.release();
    let completed = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(completed["state"], "completed", "{completed}");

    // A Stego turn's task history lists every Stego turn that closed before it opened, so a
    // turn missing an earlier one from its history was open at the same time.
    let requests = h.requests.lock().unwrap().clone();
    let turns: Vec<(String, String)> = requests
        .iter()
        .filter_map(|request| {
            let messages = request["messages"].as_array()?;
            let is_stego = messages.iter().any(|message| {
                matches!(message["role"].as_str(), Some("system" | "developer"))
                    && crate::support::text_of(message).contains("teal stegosaurus")
            });
            let said: Vec<String> = messages
                .iter()
                .filter(|message| message["role"] == "user")
                .map(crate::support::text_of)
                .collect();
            let (task, context) = said.split_last().filter(|_| is_stego)?;
            Some((task.clone(), context.join("\n")))
        })
        .collect();
    let tasks: Vec<&str> = turns.iter().map(|(task, _)| task.as_str()).collect();
    assert!(
        tasks.len() == 2 && tasks.contains(&first) && tasks.contains(&second),
        "Stego ran each task once: {tasks:?}"
    );
    let nested_peak = 1 + turns
        .iter()
        .enumerate()
        .map(|(index, (_, history))| {
            turns[..index]
                .iter()
                .filter(|(earlier, _)| !history.contains(&format!("**Task**: {earlier}")))
                .count()
        })
        .max()
        .unwrap_or_default();
    assert_eq!(nested_peak, 1, "NESTED_PEAK={nested_peak}: {turns:#?}");
    h.stop().await;
}

/// Stego delegating to itself would wait on its own session, so it is refused at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn self_nested_delegation_fails_fast() {
    let _lock = TEST_LOCK.lock().await;
    let home = tempfile::tempdir().expect("disposable home");
    rushdino_common::starter_team::seed(home.path()).expect("seed the shared team");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let nested_task = "Stego nested task for itself.";
    let stego_task = json!({"steps": [[
        {"tool": "delegate", "args": {"agent_name": "stego", "task": nested_task}}
    ]]})
    .to_string();
    let input = json!({"steps": [[
        {"tool": "delegate", "args": {"agent_name": "stego", "task": stego_task}}
    ]]});
    {
        let mut replies = h.llm.final_replies.lock().unwrap();
        replies.insert(input.to_string(), "Main completed.".into());
        replies.insert(stego_task.clone(), "Stego completed.".into());
        replies.insert(nested_task.into(), format!("done: {nested_task}"));
    }
    let run = h
        .api
        .post(
            "/api/runs",
            json!({"message": input.to_string(), "conversationId": "desktop"}),
        )
        .await;
    let run_id = run["id"].as_str().expect("run id").to_owned();
    let completed = tokio::time::timeout(
        Duration::from_secs(10),
        h.api.get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=9000&requireTerminal=true"
        )),
    )
    .await
    .expect("self delegation run wait timed out");
    assert_eq!(
        completed["state"], "completed",
        "the self delegation did not settle within 10s: {completed}"
    );

    let requests = h.requests.lock().unwrap().clone();
    let rejection = requests
        .iter()
        .flat_map(|request| request["messages"].as_array().into_iter().flatten())
        .filter(|message| message["role"] == "tool")
        .map(crate::support::text_of)
        .find(|text| text.starts_with("[tool_error:delegate]"))
        .expect("Stego's delegation to itself returned an error");
    assert!(
        rejection.contains(
            "cannot delegate to stego: its session is held by a delegation waiting on this one"
        ),
        "{rejection}"
    );
    assert!(
        !teammate_user_tasks(&requests, "teal stegosaurus").contains(&nested_task.to_owned()),
        "the nested Stego turn never opened"
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cyclic_delegation_releases_sessions_for_reuse() {
    let _lock = TEST_LOCK.lock().await;
    let home = tempfile::tempdir().expect("disposable home");
    rushdino_common::starter_team::seed(home.path()).expect("seed the shared team");
    let h = ToolHarness::start(home.path(), |_| {}).await;

    let cycle_leaf = "A cycle must not open this Stego turn.";
    let parasaur_task = json!({"steps": [[
        {"tool": "delegate", "args": {"agent_name": "stego", "task": cycle_leaf}}
    ]]})
    .to_string();
    let stego_task = json!({"steps": [[
        {"tool": "delegate", "args": {"agent_name": "parasaur", "task": parasaur_task}}
    ]]})
    .to_string();
    let cycle = json!({"steps": [[
        {"tool": "delegate", "args": {"agent_name": "stego", "task": stego_task}}
    ]]});
    let reuse_leaf = "Stego answers the later non-cyclic task.";
    let reuse_task = json!({"steps": [[
        {"tool": "delegate", "args": {"agent_name": "stego", "task": reuse_leaf}}
    ]]})
    .to_string();
    let reuse = json!({"steps": [[
        {"tool": "delegate", "args": {"agent_name": "parasaur", "task": reuse_task}}
    ]]});
    *h.llm.responder.lock().unwrap() =
        Some(std::sync::Arc::new(move |body: &serde_json::Value| {
            let task = crate::support::text_of(body["messages"].as_array()?.last()?);
            (task == reuse_leaf).then(|| "Stego reuse succeeded.".to_owned())
        }));

    for (message, is_cycle) in [(cycle, true), (reuse, false)] {
        let run = h
            .api
            .post(
                "/api/runs",
                json!({"message": message.to_string(), "conversationId": "desktop"}),
            )
            .await;
        let run_id = run["id"].as_str().expect("run id");
        let completed = tokio::time::timeout(
            Duration::from_secs(10),
            h.api.get(&format!(
                "/api/runs/{run_id}/wait?timeoutMs=9000&requireTerminal=true"
            )),
        )
        .await
        .expect("delegation run wait timed out");
        assert_eq!(completed["state"], "completed", "{completed}");
        let requests = h.requests.lock().unwrap().clone();
        let tool_results: Vec<String> = requests
            .iter()
            .flat_map(|request| request["messages"].as_array().into_iter().flatten())
            .filter(|message| message["role"] == "tool")
            .map(crate::support::text_of)
            .collect();
        if is_cycle {
            assert!(tool_results.iter().any(|text| text.contains("cannot delegate to stego: its session is held by a delegation waiting on this one")), "{tool_results:?}");
            assert!(
                !teammate_user_tasks(&requests, "teal stegosaurus")
                    .contains(&cycle_leaf.to_owned())
            );
        } else {
            assert!(
                tool_results
                    .iter()
                    .any(|text| text.contains("Stego reuse succeeded.")),
                "{tool_results:?}"
            );
        }
    }
    h.stop().await;
}
