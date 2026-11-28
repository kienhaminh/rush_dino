use std::sync::Arc;

use serde_json::json;

use super::{resume_tool, scope, ApprovalCheckpointStore, UNKNOWN_EFFECT};
use crate::system_broker::InputRequest;

#[tokio::test]
async fn saved_chain_keeps_a_sibling_the_later_snapshot_omits() {
    let (runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    let (run, _) = runtime
        .submit_assistant_run("session", "conversation", "merge", "merge", "test", "test")
        .await
        .unwrap();
    let store = ApprovalCheckpointStore::new(pool);
    let existing = json!({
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
    store.save_chain(&run.id, &existing).await.unwrap();
    store.save_chain(&run.id, &incoming).await.unwrap();
    let saved = store.chain_for_run(&run.id).await.unwrap().unwrap();
    assert_eq!(
        saved["react"]["children"]["0"]["metadata"]["child_run_id"],
        "child-a"
    );
    assert_eq!(
        saved["react"]["children"]["1"]["metadata"]["child_run_id"],
        "child-b"
    );
    assert!(saved["react"]["completed"]["0"].is_array());
}

#[tokio::test]
async fn a_started_shell_without_a_receipt_is_not_run_again() {
    scope(json!({"react": {"started": {"0": true}}}), async {
        assert!(!resume_tool("bash", "0").await);
        assert!(resume_tool("read", "0").await);
        assert!(resume_tool("bash", "1").await);
    })
    .await;
    assert!(super::is_reread("read"));
    assert!(super::is_reread("grep"));
    assert!(!super::is_reread("bash"));
    assert!(!super::is_reread("write"));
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

struct RealShellBroker;

#[async_trait::async_trait]
impl crate::system_broker::SystemBroker for RealShellBroker {
    async fn execute_shell(
        &self,
        request: crate::system_broker::ShellExecRequest,
    ) -> rushdino_common::Result<crate::system_broker::ShellExecResult> {
        let launch = self.prepare_shell(&request).await?;
        self.execute_prepared_shell(request, launch).await
    }

    async fn prepare_shell(
        &self,
        request: &crate::system_broker::ShellExecRequest,
    ) -> rushdino_common::Result<crate::system_broker::ShellLaunch> {
        Ok(crate::system_broker::ShellLaunch {
            workspace: request.workspace.clone(),
            cwd: request.workspace.clone(),
            fence: None,
            env: vec![],
        })
    }

    async fn execute_prepared_shell(
        &self,
        request: crate::system_broker::ShellExecRequest,
        launch: crate::system_broker::ShellLaunch,
    ) -> rushdino_common::Result<crate::system_broker::ShellExecResult> {
        let output = tokio::process::Command::new("bash")
            .arg("-c")
            .arg(&request.command)
            .current_dir(&launch.cwd)
            .kill_on_drop(true)
            .output()
            .await?;
        Ok(crate::system_broker::ShellExecResult {
            exit_status: output.status.to_string(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            cwd: launch.cwd,
            source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
        })
    }

    async fn request_user_input(
        &self,
        _: InputRequest,
    ) -> rushdino_common::Result<crate::system_broker::InputRequestResult> {
        Ok(crate::system_broker::InputRequestResult::cancelled())
    }
}

#[tokio::test]
async fn unrecorded_shell_runs_once_across_restart() {
    shell_side_effect_survives_restart(false).await;
}

#[tokio::test]
async fn in_flight_shell_without_receipt_is_unknown_and_not_rerun() {
    shell_side_effect_survives_restart(true).await;
}

async fn shell_side_effect_survives_restart(stale_request: bool) {
    use crate::runtime_context::{with_tool_execution_context, ToolExecutionContext};
    use crate::tools::bash::ShellExecTool;
    use std::time::Duration;

    let home = tempfile::tempdir().unwrap();
    let db = home.path().join("data.db");
    let pool = Arc::new(rushdino_common::test_db::file_pool(&db).await.unwrap());
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('root','assistant','running','test','test','test','now','now')")
        .execute(&*pool).await.unwrap();
    let broker = Arc::new(RealShellBroker);
    let registry = Arc::new(crate::tool_registry::ToolRegistry::new());
    let policy = Arc::new(std::sync::atomic::AtomicU8::new(2));
    registry.register(ShellExecTool::new(
        60,
        broker.clone(),
        home.path().to_owned(),
        crate::danger::Guard::new_with_reviewer_and_policy(
            broker,
            None,
            vec![],
            home.path().to_owned(),
            true,
            None,
            policy,
        ),
    ));
    let context = ToolExecutionContext {
        actor_id: "main".into(),
        session_id: None,
        conversation_id: Some("desktop".into()),
        run_id: Some("root".into()),
        delegation_depth: 0,
        workspace_override: None,
        workspace_fenced: false,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        turn: crate::caller::Turn::Agent,
        permission_policy: crate::caller::PermissionPolicy::FullAccess,
        permission_task: None,
        ..Default::default()
    };
    let call = rushdino_common::models::ToolCall {
        id: "shell-call".into(),
        name: "bash".into(),
        arguments: json!({"command": "echo once >> counter; exec sleep 30"}),
    };
    let counter = home.path().join("counter");
    let first = scope(
        json!({"run_id": "root"}),
        super::bind_pool(
            pool.clone(),
            with_tool_execution_context(context.clone(), async {
                let mut guard = crate::react_loop_guard::TurnGuard::new(0);
                let dispatch = crate::tool_dispatch::dispatch_tool_calls(
                    vec![call.clone()],
                    crate::tool_dispatch::DispatchContext {
                        registry: registry.clone(),
                        base_taint: rushdino_security::taint::TaintLevel::Clean,
                        events: None,
                        guard: &mut guard,
                        trace: None,
                        observer: None,
                        provider: None,
                    },
                );
                tokio::pin!(dispatch);
                tokio::select! {
                    result = &mut dispatch => panic!("shell returned before crash: {}", result.messages[0].content),
                    () = async {
                        tokio::time::timeout(Duration::from_secs(10), async {
                            // Crash after the side effect, not merely after opening its file.
                            while std::fs::read_to_string(&counter).ok().as_deref() != Some("once\n") {
                                tokio::time::sleep(Duration::from_millis(10)).await;
                            }
                        }).await.expect("shell did not write counter");
                    } => {}
                }
            }),
        ),
    );
    first.await;
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "once\n");
    drop(pool);

    let pool = Arc::new(rushdino_common::db::open_and_migrate(&db).await.unwrap());
    let store = ApprovalCheckpointStore::new(pool.clone());
    let mut checkpoint = store.chain_for_run("root").await.unwrap().unwrap();
    if stale_request {
        checkpoint["resume_request"] = json!({});
        checkpoint["gen"] = json!(checkpoint["gen"].as_u64().unwrap_or(0) + 1);
        store.save_chain("root", &checkpoint).await.unwrap();
        checkpoint = store.chain_for_run("root").await.unwrap().unwrap();
    }
    assert!(checkpoint["react"]["completed"].get("0").is_none());
    crate::shell_inflight::surface_unknown(pool.clone())
        .await
        .unwrap();
    let outcome = scope(
        checkpoint,
        super::bind_pool(
            pool.clone(),
            with_tool_execution_context(context, async {
                let mut guard = crate::react_loop_guard::TurnGuard::new(0);
                crate::tool_dispatch::dispatch_tool_calls(
                    vec![call],
                    crate::tool_dispatch::DispatchContext {
                        registry,
                        base_taint: rushdino_security::taint::TaintLevel::Clean,
                        events: None,
                        guard: &mut guard,
                        trace: None,
                        observer: None,
                        provider: None,
                    },
                )
                .await
            }),
        ),
    )
    .await;
    assert_eq!(
        outcome.messages[0].content,
        format!("[tool_error:bash] {UNKNOWN_EFFECT}")
    );
    assert_eq!(std::fs::read_to_string(counter).unwrap(), "once\n");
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
    let checkpoint =
        json!({"run_id":"claimed-root", "resume_request":{}, "react":{"started":{"0":true}}});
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
        let saved_before_claim = store.chain_for_run("root").await.unwrap().unwrap();
        assert!(store
            .answer(
                "claim",
                &crate::system_broker::InputRequestResult::cancelled()
            )
            .await
            .unwrap());
        assert!(store.claim("claim").await.unwrap().is_some());
        store.save_chain("root", &frame).await.unwrap();
        assert_eq!(
            store.chain_for_run("root").await.unwrap().unwrap(),
            saved_before_claim,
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
