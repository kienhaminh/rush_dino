use std::sync::Arc;

use serde_json::json;

use super::{merge_chains, resume_tool, scope, ApprovalCheckpointStore, UNKNOWN_EFFECT};
use crate::system_broker::InputRequest;

#[test]
fn merge_keeps_a_sibling_the_later_snapshot_omits() {
    let mut existing = json!({
        "gen": 2,
        "react": {
            "gen": 2,
            "completed": {"0": ["done", false, 1, null, null]},
            "children": {"0": {"gen": 2, "metadata": {"child_run_id": "child-a"}}}
        }
    });
    let incoming = json!({
        "gen": 1,
        "react": {
            "gen": 1,
            "children": {"1": {"gen": 1, "metadata": {"child_run_id": "child-b"}}}
        }
    });
    merge_chains(&mut existing, &incoming);
    assert_eq!(
        existing["react"]["children"]["0"]["metadata"]["child_run_id"],
        "child-a"
    );
    assert_eq!(
        existing["react"]["children"]["1"]["metadata"]["child_run_id"],
        "child-b"
    );
    assert!(existing["react"]["completed"]["0"].is_array());
}

#[tokio::test]
async fn a_started_shell_without_a_receipt_is_not_run_again() {
    scope(json!({"react": {"started": {"0": true}}}), async {
        assert!(!resume_tool("bash", "0").await);
        assert!(resume_tool("read", "0").await);
        assert!(resume_tool("delegate", "0").await);
        assert!(resume_tool("bash", "1").await);
    })
    .await;
    let _ = UNKNOWN_EFFECT;
}

#[tokio::test]
async fn a_second_approval_does_not_replace_the_first() {
    let (runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    let _runtime = runtime;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('root','assistant','running','test','test','test','2020-01-01T00:00:00Z','2020-01-01T00:00:00Z')")
        .execute(&*pool).await.unwrap();
    let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
    for (id, command) in [("a", "echo one"), ("b", "echo two")] {
        let mut request: InputRequest = serde_json::from_value(json!({
            "requestId": id,
            "sessionId": "s",
            "conversationId": "c",
            "runId": "root",
            "createdAt": "t",
            "payload": {"spec": {"kind": "question", "title": command, "fields": []}}
        }))
        .unwrap();
        request.run_id = Some("root".into());
        store
            .publish(
                &request,
                &json!({"react": {"children": {id: {"metadata": {"command": command}}}}}),
            )
            .await
            .unwrap();
    }
    let pending = store.pending().await.unwrap();
    let mut titles: Vec<_> = pending
        .iter()
        .map(|request| request.payload.spec.title.clone())
        .collect();
    titles.sort();
    assert_eq!(titles, ["echo one", "echo two"]);
}

#[tokio::test]
async fn interrogate_new_batch_reuses_previous_ordinal_result() {
    let (_runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('root','assistant','running','test','test','test','now','now')")
        .execute(&*pool).await.unwrap();
    let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
    scope(
        json!({"run_id": "root"}),
        super::bind_pool(pool, async {
            for (iteration, output) in [
                (1, "echo one result"),
                (2, "delegate: parasaur wrote the tagline"),
            ] {
                let mut frame = super::current().unwrap();
                frame["react"] = json!({"iteration": iteration, "completed": {}});
                super::update(frame);
                super::note_started("0");
                super::note_completed("0", json!([output, false, 0, null, null]));
                super::flush().await.unwrap();
            }
        }),
    )
    .await;
    let saved = store.chain_for_run("root").await.unwrap().unwrap();
    assert_eq!(
        saved["react"]["completed"]["0"][0],
        "delegate: parasaur wrote the tagline"
    );
    // A late flush from the earlier batch cannot roll the chain back.
    store.save_chain("root", &json!({"gen": 100, "react": {"iteration": 1, "completed": {"0": ["old"]}, "children": {"old": {}}}})).await.unwrap();
    let saved = store.chain_for_run("root").await.unwrap().unwrap();
    assert_eq!(saved["react"]["iteration"], 2);
    assert!(saved["react"]["children"].get("old").is_none());
}

#[tokio::test]
async fn interrogate_in_flight_shell_is_run_again() {
    let (_runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('root','assistant','running','test','test','test','now','now')")
        .execute(&*pool).await.unwrap();
    scope(
        json!({"run_id": "root", "resume_request": {}, "react": {"started": {"0": true}}}),
        super::bind_pool(pool.clone(), async {
            crate::shell_inflight::note_running(
                &pool,
                "shell",
                Some("root"),
                Some("desktop"),
                "echo once",
                "/tmp",
            )
            .await
            .unwrap();
            crate::shell_inflight::surface_unknown(pool.clone())
                .await
                .unwrap();
            crate::shell_inflight::surface_unknown(pool.clone())
                .await
                .unwrap();
            assert!(
                !resume_tool("bash", "0").await,
                "an unknown shell must not execute despite stale continuation markers"
            );
            let outcome = crate::tool_dispatch::dispatch_tool_calls(
                vec![rushdino_common::models::ToolCall {
                    id: "shell-call".into(),
                    name: "bash".into(),
                    arguments: json!({"command": "echo once"}),
                }],
                crate::tool_dispatch::DispatchContext {
                    registry: Arc::new(crate::tool_registry::ToolRegistry::new()),
                    base_taint: rushdino_security::taint::TaintLevel::Clean,
                    events: None,
                    guard: &mut crate::react_loop_guard::TurnGuard::new(0),
                    trace: None,
                    observer: None,
                    provider: None,
                },
            )
            .await;
            assert_eq!(
                outcome.messages[0].content,
                format!("[tool_error:bash] {UNKNOWN_EFFECT}")
            );
        }),
    )
    .await;
    let saved = ApprovalCheckpointStore::new(pool.clone())
        .chain_for_run("root")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved["react"]["completed"]["0"][0], UNKNOWN_EFFECT);
    let messages: Vec<String> = sqlx::query_scalar(
        "SELECT content FROM messages WHERE conversation_id='desktop' AND role='assistant'",
    )
    .fetch_all(&*pool)
    .await
    .unwrap();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains(crate::shell_inflight::INTERRUPTED_SHELL));
}

async fn claimed_fixture(with_pending: bool) -> ApprovalCheckpointStore {
    let (_runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('claimed-root','assistant','awaiting_input','test','test','test','2020-01-01T00:00:00Z','2020-01-01T00:00:00Z')")
        .execute(&*pool).await.unwrap();
    let store = ApprovalCheckpointStore::new(pool);
    let request: InputRequest = serde_json::from_value(json!({
        "requestId": "claimed", "sessionId": "s", "conversationId": "c",
        "runId": "claimed-root", "createdAt": "t",
        "payload": {"spec": {"kind": "question", "title": "approval", "fields": []}}
    }))
    .unwrap();
    let checkpoint = json!({"run_id":"claimed-root", "resume_request":{}, "react":{"started":{"0":true}}});
    store.publish(&request, &checkpoint).await.unwrap();
    assert!(store
        .answer(
            "claimed",
            &crate::system_broker::InputRequestResult::cancelled()
        )
        .await
        .unwrap());
    assert!(store.claim("claimed").await.unwrap().is_some());
    assert!(store.claim("claimed").await.unwrap().is_none());
    store.save_chain("claimed-root", &checkpoint).await.unwrap();
    if with_pending {
        let mut pending = request;
        pending.request_id = "pending".into();
        store.publish(&pending, &checkpoint).await.unwrap();
    }
    store
}

#[tokio::test]
async fn claimed_approval_merged_into_checkpoint_is_not_left_resumable() {
    let store = claimed_fixture(false).await;
    assert!(store
        .open_approvals("claimed-root")
        .await
        .unwrap()
        .is_empty());
    assert!(
        store.resumable().await.unwrap().is_empty(),
        "claimed approval without open work must not leave a ghost resumable run"
    );
}

#[tokio::test]
async fn claimed_plus_pending_approval_still_resumes() {
    let store = claimed_fixture(true).await;
    let resumed = store.resumable().await.unwrap();
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].2.as_ref().unwrap().request_id, "pending");
}

#[tokio::test]
async fn checkpoint_with_progress_after_claim_remains_resumable() {
    let store = claimed_fixture(false).await;
    store.save_chain("claimed-root", &json!({"run_id":"claimed-root", "gen":2, "react":{"started":{"0":true}, "completed":{"0":["executed",false,0,null,null]}}})).await.unwrap();
    assert_eq!(
        store.resumable().await.unwrap().len(),
        1,
        "a later tool result is unfinished turn work"
    );
}

#[tokio::test]
async fn unchanged_claimed_snapshots_keep_inflight_frames_recoverable() {
    let mut lost = Vec::new();
    for kind in [
        "shell",
        "nested shell",
        "external",
        "nested external",
        "delegated",
    ] {
        let (_runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
        sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('root','assistant','running','test','test','test','now','now')")
            .execute(&*pool).await.unwrap();
        let store = ApprovalCheckpointStore::new(pool.clone());
        let request: InputRequest = serde_json::from_value(json!({
            "requestId":"claim", "sessionId":"s", "conversationId":"c", "runId":"root", "createdAt":"t",
            "payload":{"spec":{"kind":"question", "title":"approval", "fields":[]}}
        })).unwrap();
        let mut frame = json!({"run_id":"root", "react":{"started":{"0":true}}});
        if kind == "shell" || kind == "nested shell" {
            let nested = kind == "nested shell";
            frame = scope(
                frame,
                super::bind_pool(pool.clone(), async {
                    if nested {
                        super::with_call_key(
                            "0",
                            super::child_scope(json!({"child_run_id":"child"}), async {
                                crate::shell_inflight::note_running(
                                    &pool,
                                    "shell",
                                    Some("root"),
                                    None,
                                    "echo once",
                                    "/tmp",
                                )
                                .await
                                .unwrap();
                            }),
                        )
                        .await;
                    } else {
                        crate::shell_inflight::note_running(
                            &pool,
                            "shell",
                            Some("root"),
                            None,
                            "echo once",
                            "/tmp",
                        )
                        .await
                        .unwrap();
                    }
                    super::snapshot().unwrap()
                }),
            )
            .await;
        } else if kind == "external" {
            frame["external_process"] =
                json!({"operation_id":"process", "caller":{}, "request":{}});
        } else {
            frame["react"]["children"]["0"] = if kind == "nested external" {
                json!({"metadata":{"child_run_id":"child"}, "external_process":{"operation_id":"process", "caller":{}, "request":{}}})
            } else {
                json!({"metadata":{"child_run_id":"child"}, "react":{"started":{"0":true}, "completed":null}})
            };
        }
        store.publish(&request, &frame).await.unwrap();
        assert!(store
            .answer(
                "claim",
                &crate::system_broker::InputRequestResult::cancelled()
            )
            .await
            .unwrap());
        assert!(store.claim("claim").await.unwrap().is_some());
        store.save_chain("root", &frame).await.unwrap();
        let mut claimed_snapshot = json!({});
        merge_chains(&mut claimed_snapshot, &frame);
        assert_eq!(
            store.chain_for_run("root").await.unwrap().unwrap(),
            claimed_snapshot,
            "{kind}: fixture must retain the unchanged claimed snapshot"
        );
        if store.resumable().await.unwrap().is_empty() {
            lost.push(kind);
        }
        if kind.contains("shell") {
            crate::shell_inflight::surface_unknown(pool.clone())
                .await
                .unwrap();
            let state: String =
                sqlx::query_scalar("SELECT state FROM shell_inflight WHERE id='shell'")
                    .fetch_one(&*pool)
                    .await
                    .unwrap();
            assert_eq!(state, "unknown");
        }
    }
    assert!(lost.is_empty(), "recoverable frames abandoned: {lost:?}");
}
