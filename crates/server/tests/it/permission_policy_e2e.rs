//! Per-run shell authority travels from the operator's run to the actual command.
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use reqwest::Method;
use rushdino_agent::{
    caller::{Caller, Turn},
    seatbelt,
};
use serde_json::{json, Value};

use crate::support::{self, server::write_artifact, tool_llm::ToolHarness};

async fn run(h: &ToolHarness, message: &str, policy: &str) -> Value {
    let (status, started) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "conversationId": "desktop", "message": message, "permissionPolicy": policy
            })),
        )
        .await;
    assert!(status.is_success(), "{status}: {started}");
    let id = started["id"].as_str().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let done = h
            .api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
            ))
            .await;
        if matches!(
            done["state"].as_str(),
            Some("completed" | "failed" | "aborted")
        ) {
            assert_eq!(done["state"], "completed", "{done}");
            return done;
        }
        assert!(Instant::now() < deadline, "run did not finish: {done}");
    }
}

#[tokio::test]
async fn auto_review_uses_operator_task_and_actual_scope_and_fails_closed() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|body: &Value| {
        let messages = body["messages"].as_array()?;
        let context: Value = serde_json::from_str(messages.last()?["content"].as_str()?).ok()?;
        let command = context["command"].as_str()?;
        if command.contains("allow-dir") {
            Some(json!({"decision":"allow", "reason":"within the task"}).to_string())
        } else if command.contains("deny-dir") {
            Some(json!({"decision":"deny", "reason":"outside the task"}).to_string())
        } else if command.contains("malformed-dir") {
            Some("not a decision".to_owned())
        } else {
            None
        }
    }));
    let mut evidence = Vec::new();
    for (name, should_exist) in [
        ("allow-dir", false),
        ("deny-dir", true),
        ("malformed-dir", true),
    ] {
        let target = work.path().join(name);
        std::fs::create_dir(&target).unwrap();
        let command = format!("rm -rf {}", target.display());
        let task = json!({"tool":"bash", "args":{"command":command}}).to_string();
        run(&h, &task, "auto_review").await;
        assert_eq!(target.exists(), should_exist, "{name}");
        let pending = h.api.get("/api/input-requests").await;
        assert!(pending["items"].as_array().unwrap().is_empty(), "{pending}");
        let requests = h.requests.lock().unwrap();
        let contexts: Vec<Value> = requests
            .iter()
            .filter_map(|request| {
                let messages = request["messages"].as_array()?;
                serde_json::from_str::<Value>(messages.last()?["content"].as_str()?).ok()
            })
            .filter(|context| context["command"] == command)
            .collect();
        assert_eq!(
            contexts.len(),
            1,
            "expected one review of {name}: {contexts:?}"
        );
        let context = &contexts[0];
        assert_eq!(context["task"], task);
        let workspace = home.path().canonicalize().unwrap().display().to_string();
        assert_eq!(context["workspace"], workspace);
        assert_eq!(context["cwd"], workspace);
        let scope = context["scope"].as_str().unwrap();
        if seatbelt::shell_fence().is_some() {
            assert!(scope.contains(&workspace), "{scope}");
            assert!(scope.contains("credentials.toml"), "{scope}");
        } else {
            assert!(scope.contains("Unconfined"), "{scope}");
        }
        assert!(!context["reason"].as_str().unwrap().is_empty());
        evidence.push(json!({"case":name, "target_exists":target.exists(), "review":context}));
    }
    write_artifact("permission_policy_auto_review.json", &json!(evidence));
    h.stop().await;
}

#[tokio::test]
async fn full_access_removes_the_fence_and_a_standard_caller_cannot_select_it() {
    if seatbelt::shell_fence().is_none() {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let token = support::caller_token(
        &h.state,
        Caller {
            actor: "main".into(),
            conversation: Some("desktop".into()),
            turn: Turn::Main,
            ..Default::default()
        },
    );
    let target = home.path().join("credentials.toml");
    let command = "cat $(printf cred)entials.toml";
    let task = json!({"tool":"bash", "args":{"command":command}}).to_string();
    let (status, body) = h
        .api
        .call_as(
            token.secret(),
            Method::POST,
            "/api/runs",
            json!({
                "conversationId":"desktop", "message":task, "permissionPolicy":"full_access"
            }),
        )
        .await;
    // The caller is admitted but must inherit its own Standard policy.
    assert!(status.is_success(), "{status}: {body}");
    {
        let id = body["id"].as_str().unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let done = h
                .api
                .get(&format!(
                    "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
                ))
                .await;
            if matches!(
                done["state"].as_str(),
                Some("completed" | "failed" | "aborted")
            ) {
                assert_eq!(done["state"], "completed", "{done}");
                break;
            }
            assert!(Instant::now() < deadline, "{done}");
        }
        let requests = h.requests.lock().unwrap();
        let tool = requests
            .iter()
            .flat_map(|r| r["messages"].as_array().into_iter().flatten())
            .filter(|m| m["role"] == "tool")
            .filter_map(|m| m["content"].as_str())
            .next_back()
            .unwrap();
        assert!(
            tool.contains("sandbox"),
            "expected the shell fence to refuse the read: {tool}"
        );
        assert!(
            !tool.contains("tool-llm-operator-secret"),
            "caller escalated"
        );
    }
    assert!(target.exists());
    run(&h, &task, "full_access").await;
    {
        let requests = h.requests.lock().unwrap();
        let tool = requests
            .iter()
            .flat_map(|r| r["messages"].as_array().into_iter().flatten())
            .filter(|m| m["role"] == "tool")
            .filter_map(|m| m["content"].as_str())
            .next_back()
            .unwrap();
        assert!(
            tool.contains("tool-llm-operator-secret"),
            "full access did not remove the fence"
        );
    }
    write_artifact(
        "permission_policy_full_access.json",
        &json!({"standard_caller_escalated":false,"operator_read_protected_file":true}),
    );
    h.stop().await;
}
