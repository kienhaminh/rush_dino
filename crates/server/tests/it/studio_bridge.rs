//! The Studio bridge through the production router, HMAC, real migrations and
//! a recorded LLM (ADR 0035). Writes `$CARGO_TARGET_TMPDIR/studio_bridge.json`.
//!
//! Failure modes this guards:
//! - storage works for a revision without the `storage` permission, or for a
//!   revision awaiting approval;
//! - storage escapes the Studio's `data/` directory or ignores its cap;
//! - an app message admits a Run without the `agent` permission;
//! - a Studio and Project pair gets more than one session;
//! - a bound session's message runs outside the Project's Main, so it skips
//!   teammate selection (ADR 0026), or Main and its teammates lose
//!   `studio_action`, or the answer never returns to the Studio session;
//! - a bound session admits a Run directly, or a Project request through the
//!   runs API, bypassing the Studio route;
//! - a bound session holds two open Project requests, or the app hears an
//!   acknowledgement it may answer, doubling requests;
//! - the session shows no active Run while Main works, or stays busy after a
//!   stopped or failed request or after its history is cleared;
//! - Main answers without the Studio session's earlier turns, or gets the
//!   current message, an uncut long turn or more than 10 turns among them;
//! - clearing the session while Main's answer is being written strands it;
//! - published state does not reach the agent;
//! - an agent's action call never reaches the open page, its result never
//!   returns, or a call while closed blocks the Run instead of failing;
//! - `studio_action` works outside a Studio session;
//! - one Studio's session is reachable through another Studio's routes.
use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

fn bundle(permissions: Value) -> Value {
    json!({"files": {
        "studio.json": json!({
            "schema": 1,
            "name": "Music studio",
            "entry": "index.html",
            "permissions": permissions,
            "actions": [{
                "name": "addTrack",
                "input": {"type": "object", "properties": {"name": {"type": "string"}}},
            }],
        }).to_string(),
        "index.html": "<!doctype html><h1>music</h1>",
    }})
}

/// Polls as page `page` until an action call arrives and returns it.
async fn claim(api: &crate::support::signed::Signed, actions: &str) -> Value {
    for _ in 0..400 {
        let pending = api.get(&format!("{actions}?host=page")).await;
        if let Some(call) = pending["calls"].as_array().and_then(|c| c.first()) {
            return call.clone();
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the action call never reached the page");
}

async fn run_turn(h: &ToolHarness, path: &str, body: Value) -> Value {
    let (status, run) = h.api.call(Method::POST, path, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{run}");
    let id = run["id"].as_str().expect("run id");
    let waited = h
        .api
        .get(&format!(
            "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(waited["state"], "completed", "{waited}");
    waited
}

/// The tool result the recorded LLM got back for `message`.
fn tool_result(h: &ToolHarness, message: &str) -> String {
    let requests = h.requests.lock().unwrap();
    requests
        .iter()
        .rev()
        .find_map(|request| {
            let all = request["messages"].as_array()?;
            let user = all.iter().rposition(|m| m["content"] == message)?;
            all[user..]
                .iter()
                .find(|m| m["role"] == "tool")
                .and_then(|m| m["content"].as_str())
                .map(str::to_owned)
        })
        .expect("tool result for the message")
}

/// Waits for the message `id` in `conversation`.
async fn message_in(h: &ToolHarness, conversation: &str, id: &str) -> Value {
    for _ in 0..400 {
        let found = h
            .api
            .get(&format!("/api/conversations/{conversation}"))
            .await["messages"]
            .as_array()
            .and_then(|all| all.iter().find(|m| m["id"] == id).cloned());
        if let Some(found) = found {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("message {id} never reached {conversation}");
}

/// Main summarized the ended request's `outcome` instead of falling back.
fn assert_synthesized(h: &ToolHarness, answer: &Value, run: &str, outcome: &str) {
    assert_eq!(
        answer["content"], "Scout listed the music Studio.",
        "the answer fell back instead of being written: {answer}"
    );
    let requests = h.requests.lock().unwrap();
    let told = requests.iter().any(|request| {
        request["messages"].as_array().is_some_and(|all| {
            all.iter().any(|m| {
                m["content"]
                    .as_str()
                    .is_some_and(|text| text.contains(run) && text.contains(outcome))
            })
        })
    });
    assert!(
        told,
        "Main was never told request {run} ended with {outcome:?}"
    );
}

/// The Studio context Main got with `message`.
fn studio_context(h: &ToolHarness, message: &str) -> String {
    let requests = h.requests.lock().unwrap();
    requests
        .iter()
        .filter_map(|request| {
            let all = request["messages"].as_array()?;
            all.iter().any(|m| m["content"] == message).then_some(())?;
            all.iter().find_map(|m| {
                m["content"]
                    .as_str()
                    .filter(|c| c.contains("session of Studio `music`"))
                    .map(str::to_owned)
            })
        })
        .next()
        .unwrap_or_else(|| panic!("Main got no Studio context with {message}"))
}

/// Sends `message` in the Studio session and waits for its answer there.
async fn send_and_wait(h: &ToolHarness, path: &str, conversation: &str, message: &str) -> Value {
    let (status, run) = h
        .api
        .call(Method::POST, path, Some(json!({"message": message})))
        .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    let id = run["id"].as_str().expect("run id");
    message_in(h, conversation, &format!("project-result-{id}")).await
}

#[tokio::test]
async fn a_project_bound_studio_session_works_through_the_projects_main() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    h.api
        .post(
            "/api/studios/music/revisions",
            bundle(json!({"agent": true})),
        )
        .await;
    h.api
        .post(
            "/api/studios/music/revisions/1/decision",
            json!({"decision": "approve"}),
        )
        .await;
    h.api
        .post(
            "/api/agents",
            json!({
                "name": "scout",
                "description": "Works in Studios",
                "systemPrompt": "You are Scout, a teammate.",
                "tools": "studio_action",
                "create": true,
            }),
        )
        .await;
    let (project, coordinator) = h.create_project("Album 2027").await;
    let session = h
        .api
        .post("/api/studios/music/sessions", json!({"projectId": project}))
        .await;
    let conversation = session["conversationId"]
        .as_str()
        .expect("session")
        .to_owned();

    // Main coordinates the message in the Project and delegates to a
    // teammate, who still reaches the Studio through studio_action.
    let teammate =
        json!({"tool": "studio_action", "args": {"action": "list"}, "by": "scout"}).to_string();
    let message =
        json!({"tool": "delegate", "args": {"agent_name": "scout", "task": teammate}}).to_string();
    *h.llm.no_tools_reply.lock().unwrap() = Some("Scout listed the music Studio.".into());
    let main_working = h.llm.pause_request_containing("session of Studio `music`");
    let messages = format!("/api/studios/music/sessions/{conversation}/messages");
    let (status, run) = h
        .api
        .call(
            Method::POST,
            &messages,
            Some(json!({"message": message, "fromApp": true, "revision": 1})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    assert_eq!(run["source"], "project_main", "{run}");
    assert_eq!(run["conversationId"], coordinator.as_str(), "{run}");
    let run_id = run["id"].as_str().expect("run id").to_owned();
    main_working.wait_for_request().await;

    // While Main works, the session shows its run and takes no second request.
    let working = h
        .api
        .get(&format!("/api/conversations/{conversation}"))
        .await;
    assert_eq!(working["activeRun"]["id"], run_id.as_str(), "{working}");
    let (status, busy) = h
        .api
        .call(
            Method::POST,
            &messages,
            Some(json!({"message": "again", "fromApp": true, "revision": 1})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{busy}");
    assert!(
        busy.to_string()
            .contains("still working on this Studio session"),
        "{busy}"
    );
    main_working.release();
    let waited = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(waited["state"], "completed", "{waited}");

    let coordinator_saw_studio = h.requests.lock().unwrap().iter().any(|request| {
        let all = request["messages"].as_array().cloned().unwrap_or_default();
        all.iter().any(|m| m["content"] == message.as_str())
            && all.iter().any(|m| {
                m["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("session of Studio `music`"))
            })
    });
    assert!(
        coordinator_saw_studio,
        "Main is not told the request comes from a Studio"
    );
    let listed: Value = serde_json::from_str(&tool_result(&h, &teammate)).expect("list json");
    assert_eq!(listed["studio"], "music", "{listed}");
    assert_eq!(listed["project"], project.as_str(), "{listed}");

    // The operator's message and Main's answer stay in the Studio session,
    // with no acknowledgement for the app to answer.
    let asked = message_in(&h, &conversation, &format!("project-user-{run_id}")).await;
    assert_eq!(asked["content"], message.as_str());
    let answered = message_in(&h, &conversation, &format!("project-result-{run_id}")).await;
    assert_eq!(
        answered["content"], "Scout listed the music Studio.",
        "{answered}"
    );
    let session_messages = h
        .api
        .get(&format!("/api/conversations/{conversation}"))
        .await;
    let ids: Vec<&str> = session_messages["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert!(
        !ids.contains(&format!("project-ack-{run_id}").as_str()),
        "{ids:?}"
    );

    // With the answer delivered, the session takes the next request, and
    // Main sees the session's earlier turns, which its own lane lacks.
    let next = send_and_wait(&h, &messages, &conversation, "next").await;
    let context = studio_context(&h, "next");
    assert!(
        context.contains("Scout listed the music Studio."),
        "{context}"
    );
    assert!(!context.contains("Operator: next"), "{context}");

    // A long turn reaches Main cut at 2,000 characters, and Main sees at
    // most the last 10 turns.
    let long = format!("long turn {}", "x".repeat(2_500));
    send_and_wait(&h, &messages, &conversation, &long).await;
    send_and_wait(&h, &messages, &conversation, "after long").await;
    let context = studio_context(&h, "after long");
    assert!(context.contains(&"x".repeat(1_990)), "{context}");
    assert!(!context.contains(&"x".repeat(1_991)), "{context}");
    for filler in 0..4 {
        send_and_wait(&h, &messages, &conversation, &format!("filler {filler}")).await;
    }
    let context = studio_context(&h, "filler 3");
    let turns = context
        .lines()
        .filter(|line| line.starts_with("Operator: ") || line.starts_with("Main: "))
        .count();
    assert_eq!(turns, 10, "{context}");
    assert!(!context.contains("Operator: next"), "{context}");

    // A stopped request frees the session once its answer arrives.
    let stopping = h.llm.pause_request_containing("stop this request");
    let (status, stopped) = h
        .api
        .call(
            Method::POST,
            &messages,
            Some(json!({"message": "stop this request"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    let stopped_id = stopped["id"].as_str().expect("run id").to_owned();
    stopping.wait_for_request().await;
    let (status, _) = h
        .api
        .call(Method::POST, &format!("/api/runs/{stopped_id}/abort"), None)
        .await;
    assert!(status.is_success(), "{status}");
    stopping.release();
    let stopped_answer =
        message_in(&h, &conversation, &format!("project-result-{stopped_id}")).await;
    assert_synthesized(
        &h,
        &stopped_answer,
        &stopped_id,
        "Project request was stopped.",
    );
    let after_stop = send_and_wait(&h, &messages, &conversation, "after stop").await;

    // So does a request whose Main run fails.
    *h.llm.rate_limit_system_with.lock().unwrap() =
        Some("Use tool_search to load any missing schemas".into());
    let (status, failing) = h
        .api
        .call(
            Method::POST,
            &messages,
            Some(json!({"message": "fail this request"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{failing}");
    let failing_id = failing["id"].as_str().expect("run id").to_owned();
    let failed = h
        .api
        .get(&format!(
            "/api/runs/{failing_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(failed["state"], "failed", "{failed}");
    *h.llm.rate_limit_system_with.lock().unwrap() = None;
    let failed_answer =
        message_in(&h, &conversation, &format!("project-result-{failing_id}")).await;
    assert_synthesized(&h, &failed_answer, &failing_id, "Project request failed");
    let after_failure = send_and_wait(&h, &messages, &conversation, "after failure").await;

    // Clearing the session's history keeps it usable: the answers it held
    // were delivered, so no request is open.
    let (status, _) = h
        .api
        .call(
            Method::POST,
            &format!("/api/sessions/{conversation}/reset"),
            None,
        )
        .await;
    assert!(status.is_success(), "{status}");
    let cleared = h
        .api
        .get(&format!("/api/conversations/{conversation}"))
        .await;
    assert!(cleared["activeRun"].is_null(), "{cleared}");
    let after_reset = send_and_wait(&h, &messages, &conversation, "after reset").await;

    // Until Main's answer is delivered the session stays busy, even after
    // Main's run ends; clearing the session then does not strand it.
    let answering = h.llm.pause_request_containing("project_run_id");
    let (status, held) = h
        .api
        .call(
            Method::POST,
            &messages,
            Some(json!({"message": "hold the answer"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{held}");
    let held_id = held["id"].as_str().expect("run id").to_owned();
    answering.wait_for_request().await;
    let main_done = h
        .api
        .get(&format!(
            "/api/runs/{held_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(main_done["state"], "completed", "{main_done}");
    let answering_now = h
        .api
        .get(&format!("/api/conversations/{conversation}"))
        .await;
    assert!(!answering_now["activeRun"].is_null(), "{answering_now}");
    let (status, busy) = h
        .api
        .call(
            Method::POST,
            &messages,
            Some(json!({"message": "too soon"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{busy}");
    let (status, _) = h
        .api
        .call(
            Method::POST,
            &format!("/api/sessions/{conversation}/reset"),
            None,
        )
        .await;
    assert!(status.is_success(), "{status}");
    answering.release();
    let held_answer = message_in(&h, &conversation, &format!("project-result-{held_id}")).await;
    assert_eq!(
        held_answer["content"], "Scout listed the music Studio.",
        "the answer fell back instead of being written: {held_answer}"
    );
    let after_answer_reset =
        send_and_wait(&h, &messages, &conversation, "after answer reset").await;

    // Nothing else admits work in the session: not a direct Run, and not a
    // Project request through the runs API, for its Project or another.
    let (other, _) = h.create_project("Other album").await;
    for (body, refusal) in [
        (
            json!({"message": "hi", "conversationId": conversation, "sessionId": conversation}),
            "send work through Main",
        ),
        (
            json!({"message": "hi", "conversationId": conversation, "sessionId": conversation, "projectId": project}),
            "Project requests require Main",
        ),
        (
            json!({"message": "hi", "conversationId": conversation, "sessionId": conversation, "projectId": other}),
            "Project requests require Main",
        ),
    ] {
        let (status, refused) = h.api.call(Method::POST, "/api/runs", Some(body)).await;
        assert!(status.is_client_error(), "{status} {refused}");
        assert!(refused.to_string().contains(refusal), "{refused}");
    }

    write_artifact(
        "studio_bound_session.json",
        &json!({
            "run": run,
            "teammateList": listed,
            "answer": answered,
            "next": next,
            "stopped": stopped,
            "afterStop": after_stop,
            "afterFailure": after_failure,
            "afterReset": after_reset,
            "afterAnswerReset": after_answer_reset,
        }),
    );
    h.stop().await;
}

#[tokio::test]
async fn studio_bridge_reaches_storage_state_actions_and_the_session() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let mut evidence = Vec::new();

    // A bridged revision waits for approval; storage refuses it until then.
    let pending = h
        .api
        .post(
            "/api/studios/music/revisions",
            bundle(json!({"storage": true, "agent": true})),
        )
        .await;
    assert_eq!(pending["status"], "awaiting_approval");
    let (status, _) = h
        .api
        .call(Method::GET, "/api/studios/music/storage?revision=1", None)
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "pending revisions have no bridge"
    );
    h.api
        .post(
            "/api/studios/music/revisions/1/decision",
            json!({"decision": "approve"}),
        )
        .await;

    // Storage.
    let (status, body) = h
        .api
        .call(
            Method::PUT,
            "/api/studios/music/storage/song",
            Some(json!({"revision": 1, "value": {"tempo": 120}})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let got = h
        .api
        .get("/api/studios/music/storage/song?revision=1")
        .await;
    assert_eq!(got["value"], json!({"tempo": 120}));
    let listed = h.api.get("/api/studios/music/storage?revision=1").await;
    assert_eq!(listed["entries"][0]["key"], "song");
    assert!(home.path().join("studios/music/data/song").is_file());
    let (status, _) = h
        .api
        .call(
            Method::PUT,
            "/api/studios/music/storage/..%2Fescape",
            Some(json!({"revision": 1, "value": 1})),
        )
        .await;
    assert!(status.is_client_error(), "{status}");
    assert!(!home.path().join("studios/music/escape").exists());
    evidence.push(json!({"case": "storage", "value": got["value"], "entries": listed["entries"]}));

    // Sessions: one per Studio and Project pair.
    let unbound = h.api.post("/api/studios/music/sessions", json!({})).await;
    let conversation = unbound["conversationId"]
        .as_str()
        .expect("session")
        .to_owned();
    let again = h.api.post("/api/studios/music/sessions", json!({})).await;
    assert_eq!(again["conversationId"], conversation.as_str());
    let (project, _) = h.create_project("Album 2027").await;
    let bound = h
        .api
        .post("/api/studios/music/sessions", json!({"projectId": project}))
        .await;
    let bound_conversation = bound["conversationId"].as_str().expect("bound").to_owned();
    assert_ne!(bound_conversation, conversation);
    assert_eq!(bound["projectId"], project.as_str());

    // Published state reaches the agent through studio_action list.
    let (status, body) = h
        .api
        .call(
            Method::PUT,
            &format!("/api/studios/music/sessions/{conversation}/state"),
            Some(json!({"revision": 1, "summary": {"tracks": ["drums"]}})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let list = json!({"tool": "studio_action", "args": {"action": "list"}}).to_string();
    run_turn(
        &h,
        &format!("/api/studios/music/sessions/{conversation}/messages"),
        json!({"message": list, "fromApp": true, "revision": 1}),
    )
    .await;
    let listed: Value = serde_json::from_str(&tool_result(&h, &list)).expect("list json");
    assert_eq!(listed["state"], json!({"tracks": ["drums"]}));
    assert_eq!(listed["actions"][0]["name"], "addTrack");
    assert_eq!(listed["open"], false);
    evidence.push(json!({"case": "state_and_list", "tool": listed}));

    // Closed: the call fails at once instead of blocking the Run.
    let call = json!({"tool": "studio_action", "args": {
        "action": "call", "name": "addTrack", "input": {"name": "Bass"}
    }})
    .to_string();
    run_turn(
        &h,
        &format!("/api/studios/music/sessions/{conversation}/messages"),
        json!({"message": call}),
    )
    .await;
    let closed = tool_result(&h, &call);
    assert!(closed.contains("studio_unavailable"), "{closed}");

    // Open: the page claims the call, runs it and posts the result.
    let actions = format!("/api/studios/music/sessions/{conversation}/actions");
    let (status, _) = h
        .api
        .call(Method::GET, &format!("{actions}?host=../x"), None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "host ids are checked");
    let (status, _) = h.api.call(Method::GET, &actions, None).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "pages from before host ids still poll"
    );
    let (status, _) = h.api.call(Method::DELETE, &actions, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // Pages without host ids share one host, so a closed one may poll again.
    let (status, _) = h.api.call(Method::GET, &actions, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(h
        .state
        .engine()
        .expect("engine")
        .studio_actions
        .is_open(&conversation));
    let (status, _) = h.api.call(Method::DELETE, &actions, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    h.api.get(&format!("{actions}?host=page")).await;
    let page = {
        let api = h.api.clone();
        let actions = actions.clone();
        tokio::spawn(async move {
            let call = claim(&api, &actions).await;
            assert_eq!(call["name"], "addTrack");
            assert_eq!(call["input"], json!({"name": "Bass"}));
            let id = call["id"].as_str().expect("call id");
            let (status, _) = api
                .call(
                    Method::POST,
                    &format!("{actions}/{id}"),
                    Some(json!({"ok": true, "result": {"trackId": 2}})),
                )
                .await;
            assert_eq!(status, StatusCode::NO_CONTENT);
            call
        })
    };
    let call_open = json!({"tool": "studio_action", "args": {
        "action": "call", "name": "addTrack", "input": {"name": "Bass"}
    }, "n": 2})
    .to_string();
    run_turn(
        &h,
        &format!("/api/studios/music/sessions/{conversation}/messages"),
        json!({"message": call_open}),
    )
    .await;
    let delivered = page.await.expect("page");
    let returned: Value = serde_json::from_str(&tool_result(&h, &call_open)).expect("result");
    assert_eq!(returned["result"], json!({"trackId": 2}));
    evidence
        .push(json!({"case": "action_round_trip", "delivered": delivered, "returned": returned}));

    // Results are capped at 64 KiB and app errors are cut to 2000 characters.
    let page = {
        let api = h.api.clone();
        let actions = actions.clone();
        tokio::spawn(async move {
            let call = claim(&api, &actions).await;
            let id = call["id"].as_str().expect("call id");
            let (status, _) = api
                .call(
                    Method::POST,
                    &format!("{actions}/{id}"),
                    Some(json!({"ok": true, "result": "x".repeat(64 * 1024 + 1)})),
                )
                .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "oversized result");
            let (status, _) = api
                .call(
                    Method::POST,
                    &format!("{actions}/{id}"),
                    Some(json!({"ok": false, "error": "e".repeat(5_000)})),
                )
                .await;
            assert_eq!(status, StatusCode::NO_CONTENT);
        })
    };
    let call_capped = json!({"tool": "studio_action", "args": {
        "action": "call", "name": "addTrack", "input": {"name": "Long"}
    }, "n": 3})
    .to_string();
    run_turn(
        &h,
        &format!("/api/studios/music/sessions/{conversation}/messages"),
        json!({"message": call_capped}),
    )
    .await;
    page.await.expect("page");
    let capped = tool_result(&h, &call_capped);
    assert!(capped.contains(&"e".repeat(2_000)), "{capped}");
    assert!(!capped.contains(&"e".repeat(2_001)), "error is cut");
    evidence.push(json!({"case": "result_limits", "errorChars": capped.matches('e').count()}));

    // Another tab on the same session leaving does not fail this page's call.
    h.api.get(&format!("{actions}?host=other")).await;
    let page = {
        let api = h.api.clone();
        let actions = actions.clone();
        tokio::spawn(async move {
            let call = claim(&api, &actions).await;
            let (status, _) = api
                .call(Method::DELETE, &format!("{actions}?host=other"), None)
                .await;
            assert_eq!(status, StatusCode::NO_CONTENT, "another page leaving");
            let id = call["id"].as_str().expect("call id");
            let (status, _) = api
                .call(
                    Method::POST,
                    &format!("{actions}/{id}"),
                    Some(json!({"ok": true, "result": {"trackId": 5}})),
                )
                .await;
            assert_eq!(status, StatusCode::NO_CONTENT);
        })
    };
    let call_shared = json!({"tool": "studio_action", "args": {
        "action": "call", "name": "addTrack", "input": {"name": "Shared"}
    }, "n": 5})
    .to_string();
    run_turn(
        &h,
        &format!("/api/studios/music/sessions/{conversation}/messages"),
        json!({"message": call_shared}),
    )
    .await;
    page.await.expect("page");
    let shared: Value = serde_json::from_str(&tool_result(&h, &call_shared)).expect("result");
    assert_eq!(shared["result"], json!({"trackId": 5}));
    evidence.push(json!({"case": "other_page_left", "returned": shared}));

    // A page that closes fails the waiting call at once.
    let page = {
        let api = h.api.clone();
        let actions = actions.clone();
        tokio::spawn(async move {
            claim(&api, &actions).await;
            let (status, _) = api
                .call(Method::DELETE, &format!("{actions}?host=page"), None)
                .await;
            assert_eq!(status, StatusCode::NO_CONTENT);
        })
    };
    let call_closed = json!({"tool": "studio_action", "args": {
        "action": "call", "name": "addTrack", "input": {"name": "Gone"}
    }, "n": 4})
    .to_string();
    let started = std::time::Instant::now();
    run_turn(
        &h,
        &format!("/api/studios/music/sessions/{conversation}/messages"),
        json!({"message": call_closed}),
    )
    .await;
    page.await.expect("page");
    let closed_page = tool_result(&h, &call_closed);
    assert!(closed_page.contains("studio_unavailable"), "{closed_page}");
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "no answer timeout"
    );
    evidence.push(json!({"case": "page_closed", "result": closed_page}));

    // A bound session reaches the Studio through its Project's Main.
    run_turn(
        &h,
        &format!("/api/studios/music/sessions/{bound_conversation}/messages"),
        json!({"message": list}),
    )
    .await;
    let bound_list: Value = serde_json::from_str(&tool_result(&h, &list)).expect("bound list json");
    assert_eq!(bound_list["project"], project.as_str());

    // studio_action outside a Studio session.
    let outside = h
        .tool("desktop", "studio_action", json!({"action": "list"}))
        .await;
    assert!(outside.contains("Studio session"), "{outside}");

    // A narrower revision drops storage and agent; the bridge refuses it.
    let narrow = h
        .api
        .post("/api/studios/music/revisions", bundle(json!({})))
        .await;
    assert_eq!(narrow["status"], "ready");
    let (status, refused) = h
        .api
        .call(
            Method::GET,
            "/api/studios/music/storage/song?revision=2",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(
        refused.to_string().contains("studio_permission_missing"),
        "{refused}"
    );
    let (status, refused) = h
        .api
        .call(
            Method::POST,
            &format!("/api/studios/music/sessions/{conversation}/messages"),
            Some(json!({"message": "hi", "fromApp": true, "revision": 2})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let (status, _) = h
        .api
        .call(
            Method::POST,
            &format!("/api/studios/music/sessions/{conversation}/messages"),
            Some(json!({"message": "hi", "fromApp": true})),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an app message names its revision"
    );
    evidence.push(json!({"case": "narrow_revision_refused", "body": refused}));

    // Another Studio's routes do not reach this session.
    h.api
        .post("/api/studios/other/revisions", bundle(json!({})))
        .await;
    let (status, _) = h
        .api
        .call(
            Method::GET,
            &format!("/api/studios/other/sessions/{conversation}/actions?host=page"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    write_artifact("studio_bridge.json", &json!({"cases": evidence}));
    h.stop().await;
}

/// Failure modes: `files.*` reach a Project the session is not bound to, work
/// in an unbound session or through another Studio's routes, write under
/// `read`, leave the managed folder, write an upload, overwrite a change made
/// since the app read the file, or drop a 1 MiB file whose JSON escaping
/// would exceed the body limit.
#[tokio::test]
async fn studio_project_files_stay_in_the_bound_projects_managed_folder() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let mut evidence = Vec::new();

    for (studio, access) in [
        ("music", "read"),
        ("music", "readwrite"),
        ("other", "readwrite"),
    ] {
        let view = h
            .api
            .post(
                &format!("/api/studios/{studio}/revisions"),
                bundle(json!({"projectFiles": access})),
            )
            .await;
        assert_eq!(
            view["status"], "awaiting_approval",
            "{access} widens: {view}"
        );
        h.api
            .post(
                &format!(
                    "/api/studios/{studio}/revisions/{}/decision",
                    view["revision"]
                ),
                json!({"decision": "approve"}),
            )
            .await;
    }

    let (project, _) = h.create_project("Album 2027").await;
    let bound = h
        .api
        .post("/api/studios/music/sessions", json!({"projectId": project}))
        .await;
    let conversation = bound["conversationId"].as_str().unwrap().to_owned();
    let files = format!("/api/studios/music/sessions/{conversation}/files");
    let unbound = h.api.post("/api/studios/music/sessions", json!({})).await;
    let unbound_files = format!(
        "/api/studios/music/sessions/{}/files",
        unbound["conversationId"].as_str().unwrap()
    );
    let put = |path: String, content: &'static str| {
        let api = h.api.clone();
        async move { api.call_text(Method::PUT, &path, content).await }
    };

    let (status, refused) = h
        .api
        .call(Method::GET, &format!("{unbound_files}?revision=2"), None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(
        refused.to_string().contains("studio_session_unbound"),
        "{refused}"
    );
    evidence.push(json!({"case": "unbound session", "status": status.as_u16()}));

    // Studio "other" is approved for readwrite, but the session is music's.
    let (status, refused) = h
        .api
        .call(
            Method::GET,
            &format!("/api/studios/other/sessions/{conversation}/files?revision=1"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    assert!(refused.to_string().contains("session"), "{refused}");
    evidence.push(json!({"case": "another Studio's routes", "status": status.as_u16()}));

    let (status, refused) = put(format!("{files}/notes/set-list.md?revision=1"), "# Set\n").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(
        refused.to_string().contains("studio_permission_missing"),
        "{refused}"
    );
    evidence.push(json!({"case": "write under read", "status": status.as_u16()}));

    let (status, written) = put(format!("{files}/notes/set-list.md?revision=2"), "# Set\n").await;
    assert_eq!(status, StatusCode::OK, "{written}");
    assert_eq!(written["created"], true);
    let on_disk = home
        .path()
        .join(format!("projects/{project}/library/notes/set-list.md"));
    assert_eq!(std::fs::read_to_string(&on_disk).unwrap(), "# Set\n");
    evidence.push(json!({"case": "readwrite writes", "written": written}));

    let got = h
        .api
        .get(&format!("{files}/notes/set-list.md?revision=1"))
        .await;
    assert_eq!(got["content"], "# Set\n");
    assert_eq!(got["digest"], written["digest"]);
    let listed = h.api.get(&format!("{files}?revision=1")).await;
    assert_eq!(
        listed["entries"],
        json!([{"path": "notes/set-list.md", "bytes": 6}])
    );
    evidence.push(json!({"case": "read and list under read", "listed": listed}));

    // An agent changes the file after the app read it.
    std::fs::write(&on_disk, "# Set by agent\n").unwrap();
    let base = written["digest"].as_str().unwrap();
    let (status, refused) = put(
        format!("{files}/notes/set-list.md?revision=2&baseDigest={base}"),
        "# Set from app\n",
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(
        refused.to_string().contains("studio_project_file_changed"),
        "{refused}"
    );
    assert_eq!(
        std::fs::read_to_string(&on_disk).unwrap(),
        "# Set by agent\n"
    );
    evidence.push(json!({"case": "stale baseDigest", "status": status.as_u16()}));

    // 1 MiB of newlines is 2 MiB once JSON-escaped; the raw body carries it.
    static NEWLINES: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let newlines = NEWLINES.get_or_init(|| "\n".repeat(1024 * 1024));
    let (status, written) = put(format!("{files}/blank.md?revision=2"), newlines).await;
    assert_eq!(status, StatusCode::OK, "{written}");
    evidence.push(json!({"case": "1 MiB of newlines", "status": status.as_u16()}));

    std::fs::create_dir_all(home.path().join("projects")).unwrap();
    std::fs::write(home.path().join("projects/secret.md"), "secret").unwrap();
    for (path, code) in [
        ("..%2F..%2Fsecret.md", "refused"),
        ("uploads/rider.txt", "studio_project_file_read_only"),
        ("Uploads/rider.txt", "studio_project_file_read_only"),
        ("specs/tour.md", "studio_project_file_read_only"),
    ] {
        let (status, refused) = put(format!("{files}/{path}?revision=2"), "x").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {refused}");
        assert!(refused.to_string().contains(code), "{path}: {refused}");
        evidence.push(json!({"case": "refused write", "path": path, "status": status.as_u16()}));
    }
    assert_eq!(
        std::fs::read_to_string(home.path().join("projects/secret.md")).unwrap(),
        "secret"
    );

    write_artifact("studio_project_files.json", &json!({"cases": evidence}));
    h.stop().await;
}
