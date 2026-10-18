//! The Studio bridge through the production router, HMAC, real migrations and
//! a recorded LLM (ADR 0035). Writes `$CARGO_TARGET_TMPDIR/studio_bridge.json`.
//!
//! Failure modes this guards:
//! - storage works for a revision without the `storage` permission, or for a
//!   revision awaiting approval;
//! - storage escapes the Studio's `data/` directory or ignores its cap;
//! - an app message admits a Run without the `agent` permission;
//! - a Studio and Project pair gets more than one session, or a bound session
//!   is refused by run admission;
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

    // A bound session is admitted in its Project.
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
