use std::sync::Arc;

use rushdino_common::commands::{CommandStatus, Recovery};
use serde_json::json;

use super::*;
use crate::approval_checkpoint::{self as checkpoint, ApprovalCheckpointStore};

fn request() -> CommandRequest {
    serde_json::from_value(json!({
        "protocolVersion": 1, "commandId": "run.start", "contractVersion": 1,
        "requestId": "stable-request", "arguments": {
            "message": "private request with credentials",
            "conversationId": "target-session"
        }
    }))
    .unwrap()
}

fn caller() -> Caller {
    Caller {
        actor: "main".into(),
        run: Some("root".into()),
        conversation: Some("chat-a".into()),
        ..Default::default()
    }
}

async fn pool() -> Arc<sqlx::SqlitePool> {
    let (_runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('root','assistant','running','test','test','test','now','now')")
        .execute(&*pool).await.unwrap();
    pool
}

#[tokio::test]
async fn durable_intent_and_owner_survive_recovery_and_compaction_without_private_projection() {
    let pool = pool().await;
    let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
    checkpoint::scope(
        json!({"run_id": "root"}),
        checkpoint::bind_pool(
            Arc::clone(&pool),
            checkpoint::with_call_key("0", async {
                let request = prepare(&caller(), request()).await.unwrap();
                // The execution owner must find the full intent before dispatching anything.
                let saved = store.chain_for_run("root").await.unwrap().unwrap();
                assert!(saved
                    .to_string()
                    .contains("private request with credentials"));
                let pending = pending_projection().unwrap();
                assert_eq!(pending[0].last_status, CommandStatus::Unknown);
                assert_eq!(pending[0].recovery, Recovery::InspectState);
                let mut result = CommandResult::succeeded(
                    &request,
                    json!({"run": {"id": "run-owned", "title": "private receipt"}}),
                );
                result.status = CommandStatus::Accepted;
                settle(&request, &result).await.unwrap();
            }),
        ),
    )
    .await;

    let saved = store.chain_for_run("root").await.unwrap().unwrap();
    checkpoint::scope(
        saved,
        checkpoint::bind_pool(
            pool,
            checkpoint::with_call_key("0", async {
                let mut compacted = checkpoint::current().unwrap();
                compacted["react"] = json!({"iteration": 4, "messages": [], "archived": []});
                checkpoint::update(compacted);
                checkpoint::flush().await.unwrap();
                let pending = pending_projection().unwrap();
                assert_eq!(pending.len(), 1);
                assert_eq!(pending[0].resource_handle.as_deref(), Some("run-owned"));
                assert_eq!(pending[0].last_status, CommandStatus::Accepted);
                let serialized = serde_json::to_string(&pending).unwrap();
                assert!(!serialized.contains("private"));
                assert!(!serialized.contains("chat-a"));
                assert!(!serialized.contains("actor"));
                let request = prepare(&caller(), request()).await.unwrap();
                settle(
                    &request,
                    &CommandResult::succeeded(&request, json!({"run": {"id": "run-owned"}})),
                )
                .await
                .unwrap();
                assert!(pending_projection().unwrap().is_empty());
            }),
        ),
    )
    .await;
}

#[tokio::test]
async fn replay_binds_payload_call_and_authenticated_provenance_but_not_trace() {
    let pool = pool().await;
    checkpoint::scope(
        json!({"run_id": "root"}),
        checkpoint::bind_pool(
            pool,
            checkpoint::with_call_key("0", async {
                let original = prepare(&caller(), request()).await.unwrap();
                let mut traced = caller();
                traced.trace = Some("new-trace".into());
                traced.span = Some("new-span".into());
                assert_eq!(prepare(&traced, original.clone()).await.unwrap(), original);
                let mut changed = original.clone();
                changed.arguments["message"] = json!("different");
                assert!(prepare(&caller(), changed).await.is_err());
                let mut changed = original.clone();
                changed.contract_version = 2;
                assert!(prepare(&caller(), changed).await.is_err());
                let mut changed = original.clone();
                changed.request_id = "different-id".into();
                assert!(prepare(&caller(), changed).await.is_err());
                for field in [
                    "actor",
                    "conversation",
                    "rootRun",
                    "workspace",
                    "permissionTask",
                ] {
                    let mut identity = serde_json::to_value(caller()).unwrap();
                    identity[field] = json!("different");
                    let changed: Caller = serde_json::from_value(identity).unwrap();
                    assert!(
                        prepare(&changed, original.clone()).await.is_err(),
                        "{field}"
                    );
                }
                checkpoint::with_call_key("1", async {
                    let mut changed = original.clone();
                    changed.task_id = Some("other-owner".into());
                    assert!(prepare(&caller(), changed).await.is_err());
                })
                .await;
                let mut wrong_result = CommandResult::succeeded(&original, json!({}));
                wrong_result.command_id = Some("run.get".into());
                assert!(settle(&original, &wrong_result).await.is_err());
                let mut wrong_result = CommandResult::succeeded(&original, json!({}));
                wrong_result.request_id = Some("unrelated".into());
                assert!(settle(&original, &wrong_result).await.is_err());
                assert_eq!(
                    pending_projection().unwrap()[0].last_status,
                    CommandStatus::Unknown
                );
            }),
        ),
    )
    .await;
}

#[tokio::test]
async fn unavailable_or_unwritable_checkpoint_refuses_before_dispatch() {
    assert!(prepare(&caller(), request()).await.is_err());
    checkpoint::scope(
        json!({"run_id": "root"}),
        checkpoint::with_call_key("0", async {
            assert!(prepare(&caller(), request()).await.is_err());
        }),
    )
    .await;
    let pool = pool().await;
    checkpoint::scope(
        json!({}),
        checkpoint::bind_pool(
            Arc::clone(&pool),
            checkpoint::with_call_key("0", async {
                assert!(prepare(&caller(), request()).await.is_err());
            }),
        ),
    )
    .await;
    checkpoint::scope(
        json!({"run_id": "root"}),
        checkpoint::bind_pool(Arc::clone(&pool), async {
            assert!(prepare(&caller(), request()).await.is_err());
            checkpoint::with_call_key("0", async {
                let mut wrong_run = caller();
                wrong_run.run = Some("different-run".into());
                assert!(prepare(&wrong_run, request()).await.is_err());
                checkpoint::child_scope(json!({"child": true}), async {
                    assert!(prepare(&caller(), request()).await.is_err());
                })
                .await;
            })
            .await;
        }),
    )
    .await;
    pool.close().await;
    checkpoint::scope(
        json!({"run_id": "root"}),
        checkpoint::bind_pool(
            pool,
            checkpoint::with_call_key("0", async {
                assert!(prepare(&caller(), request()).await.is_err());
            }),
        ),
    )
    .await;
}

#[tokio::test]
async fn new_batch_can_reuse_ordinal_and_unknown_retains_the_admitted_run_owner() {
    let pool = pool().await;
    let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
    checkpoint::scope(json!({"run_id": "root"}), checkpoint::bind_pool(pool, checkpoint::with_call_key("0", async {
        prepare(&caller(), request()).await.unwrap();
        let mut frame = checkpoint::current().unwrap();
        frame["react"] = json!({"iteration": 1});
        checkpoint::update(frame);
        let request: CommandRequest = serde_json::from_value(json!({
            "protocolVersion": 1, "commandId": "run.start", "contractVersion": 1,
            "requestId": "stable-run", "arguments": {"message": "private run input", "conversationId": "target-chat"}
        })).unwrap();
        let request = prepare(&caller(), request).await.unwrap();
        let mut result = CommandResult::succeeded(&request, json!({"run": {"id": "run-owned", "error": "private error"}}));
        result.status = CommandStatus::Accepted;
        settle(&request, &result).await.unwrap();
        let mut changed_owner = result.clone();
        changed_owner.data["run"]["id"] = json!("different-run");
        assert!(settle(&request, &changed_owner).await.is_err());
        result.status = CommandStatus::Unknown;
        result.data = Value::Null;
        settle(&request, &result).await.unwrap();
    }))).await;
    let saved = store.chain_for_run("root").await.unwrap().unwrap();
    checkpoint::scope(saved, async {
        let pending = pending_projection().unwrap();
        assert_eq!(pending.len(), 2);
        let run = pending
            .iter()
            .find(|intent| intent.request_id == "stable-run")
            .unwrap();
        assert_eq!(run.resource_handle.as_deref(), Some("run-owned"));
        assert_eq!(run.target.as_deref(), Some("target-chat"));
        assert_eq!(run.last_status, CommandStatus::Unknown);
        assert_eq!(run.recovery, Recovery::InspectState);
        assert!(!serde_json::to_string(&pending).unwrap().contains("private"));
    })
    .await;
}

#[tokio::test]
async fn terminal_cleanup_retains_only_unresolved_intents_without_resuming_the_turn() {
    for state in ["completed", "failed", "aborted"] {
        let pool = pool().await;
        let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
        checkpoint::scope(
            json!({"run_id": "root", "engine": {"private": "continuation"}}),
            checkpoint::bind_pool(Arc::clone(&pool), async {
                for (ordinal, status) in [
                    CommandStatus::Accepted,
                    CommandStatus::Unknown,
                    CommandStatus::Succeeded,
                ]
                .into_iter()
                .enumerate()
                {
                    checkpoint::with_call_key(ordinal.to_string(), async {
                        let mut request = request();
                        request.request_id = format!("request-{ordinal}");
                        let request = prepare(&caller(), request).await.unwrap();
                        let mut result = CommandResult::succeeded(
                            &request,
                            json!({"run": {"id": format!("run-{ordinal}")}}),
                        );
                        result.status = status;
                        settle(&request, &result).await.unwrap();
                    })
                    .await;
                }
            }),
        )
        .await;
        sqlx::query("UPDATE runtime_runs SET state=?, abort_requested=? WHERE id='root'")
            .bind(state)
            .bind(state == "aborted")
            .execute(&*pool)
            .await
            .unwrap();
        store.delete_chain("root").await.unwrap();
        let retained = store.chain_for_run("root").await.unwrap().unwrap();
        assert_eq!(retained.as_object().unwrap().len(), 2);
        assert_eq!(retained["run_id"], "root");
        assert_eq!(retained["managed_commands"].as_array().unwrap().len(), 2);
        assert!(retained
            .to_string()
            .contains("private request with credentials"));
        assert!(retained.get("engine").is_none());
        assert!(retained.get("react").is_none());
        assert!(store.resumable().await.unwrap().is_empty(), "{state}");
        assert!(store.for_run("root").await.unwrap().is_none());
        store.delete_chain("root").await.unwrap();
        assert_eq!(
            store.chain_for_run("root").await.unwrap().unwrap(),
            retained
        );
        let actual: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id='root'")
            .fetch_one(&*pool)
            .await
            .unwrap();
        assert_eq!(actual, state);
    }
}

#[tokio::test]
async fn cleanup_deletes_settled_chains_but_never_guesses_away_malformed_evidence() {
    let pool = pool().await;
    let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
    for frame in [
        json!({"run_id": "root", "engine": {"private": "continuation"}}),
        json!({"run_id": "root", "managed_commands": []}),
    ] {
        store.save_chain("root", &frame).await.unwrap();
        store.delete_chain("root").await.unwrap();
        assert!(store.chain_for_run("root").await.unwrap().is_none());
    }
    let malformed = json!({"run_id": "root", "managed_commands": [{"status": "unknown"}]});
    sqlx::query(
        "INSERT INTO turn_checkpoints(run_id,checkpoint_json,updated_at) VALUES('root',?,'now')",
    )
    .bind(malformed.to_string())
    .execute(&*pool)
    .await
    .unwrap();
    assert!(store.delete_chain("root").await.is_err());
    assert_eq!(
        store.chain_for_run("root").await.unwrap().unwrap(),
        malformed
    );
}

#[tokio::test]
async fn real_checkpoint_merge_unions_siblings_and_rejects_conflicting_identity_or_revision() {
    let pool = pool().await;
    let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
    for key in ["0", "1"] {
        checkpoint::scope(
            json!({"run_id": "root"}),
            checkpoint::bind_pool(
                Arc::clone(&pool),
                checkpoint::with_call_key(key, async {
                    let mut request = request();
                    request.request_id = format!("stable-{key}");
                    let request = prepare(&caller(), request).await.unwrap();
                    let mut result = CommandResult::succeeded(
                        &request,
                        json!({"run": {"id": format!("run-{key}")}}),
                    );
                    result.status = CommandStatus::Accepted;
                    settle(&request, &result).await.unwrap();
                    assert_eq!(
                        pending_projection().unwrap().len(),
                        if key == "0" { 1 } else { 2 }
                    );
                }),
            ),
        )
        .await;
    }
    let both = store.chain_for_run("root").await.unwrap().unwrap();
    let mut first = both.clone();
    first["gen"] = json!(100);
    first["managed_commands"] = json!([both["managed_commands"][0]]);
    let mut sibling = both.clone();
    sibling["gen"] = json!(1);
    sibling["managed_commands"] = json!([both["managed_commands"][1]]);
    store.save_chain("root", &first).await.unwrap();
    store.save_chain("root", &sibling).await.unwrap();
    assert_eq!(
        store.chain_for_run("root").await.unwrap().unwrap()["managed_commands"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let mut completed = first.clone();
    completed["gen"] = json!(0);
    completed["managed_commands"][0]["revision"] = json!(2);
    completed["managed_commands"][0]["status"] = json!("succeeded");
    completed["managed_commands"][0]["recovery"] = json!("return_to_reasoning");
    store.save_chain("root", &completed).await.unwrap();
    first["gen"] = json!(200);
    store.save_chain("root", &first).await.unwrap();
    store
        .save_chain(
            "root",
            &json!({"run_id": "root", "gen": 300, "react": {"iteration": 9}}),
        )
        .await
        .unwrap();
    let expected = store.chain_for_run("root").await.unwrap().unwrap();
    assert_eq!(expected["managed_commands"][0]["status"], "succeeded");
    assert_eq!(expected["managed_commands"][1]["status"], "accepted");
    for change in ["payload", "command", "caller", "call", "handle", "revision"] {
        let mut conflicting = expected.clone();
        match change {
            "payload" => {
                conflicting["managed_commands"][0]["request"]["arguments"]["message"] =
                    json!("different")
            }
            "command" => {
                conflicting["managed_commands"][0]["request"]["commandId"] = json!("run.get")
            }
            "caller" => {
                conflicting["managed_commands"][0]["caller"]["rootConversation"] =
                    json!("different")
            }
            "call" => {
                conflicting["managed_commands"][1]["calls"] =
                    expected["managed_commands"][0]["calls"].clone()
            }
            "handle" => {
                conflicting["managed_commands"][0]["resource_handle"] = json!("different-owner")
            }
            "revision" => conflicting["managed_commands"][0]["status"] = json!("unknown"),
            _ => unreachable!(),
        }
        assert!(
            store.save_chain("root", &conflicting).await.is_err(),
            "{change}"
        );
        assert_eq!(
            store.chain_for_run("root").await.unwrap().unwrap(),
            expected
        );
    }
    sqlx::query("UPDATE runtime_runs SET state='completed' WHERE id='root'")
        .execute(&*pool)
        .await
        .unwrap();
    store.delete_chain("root").await.unwrap();
    store.save_chain("root", &json!({"run_id": "root", "gen": 999, "engine": {"old": true}, "react": {"iteration": 99}})).await.unwrap();
    let retained = store.chain_for_run("root").await.unwrap().unwrap();
    assert_eq!(retained.as_object().unwrap().len(), 2);
    assert_eq!(retained["managed_commands"].as_array().unwrap().len(), 1);
    assert_eq!(
        retained["managed_commands"][0]["request"]["requestId"],
        "stable-1"
    );
    assert!(store.resumable().await.unwrap().is_empty());
}

#[tokio::test]
async fn reset_retains_uncertain_history_but_aborts_and_dequeues_its_old_workers() {
    let (runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
    let mut runs = Vec::new();
    for title in [
        "active",
        "pending",
        "ordinary",
        "settled",
        "invalid-json",
        "invalid-ledger",
    ] {
        let (run, _) = runtime
            .submit_assistant_run("chat-a", "chat-a", title, title, "test", "test")
            .await
            .unwrap();
        runs.push(run.id);
    }
    for (index, status) in [
        (0, CommandStatus::Unknown),
        (1, CommandStatus::Accepted),
        (3, CommandStatus::Succeeded),
    ] {
        let id = &runs[index];
        checkpoint::scope(
            json!({"run_id": id}),
            checkpoint::bind_pool(
                Arc::clone(&pool),
                checkpoint::with_call_key("0", async {
                    let mut caller = caller();
                    caller.run = Some(id.clone());
                    let request = prepare(&caller, request()).await.unwrap();
                    let mut result =
                        CommandResult::succeeded(&request, json!({"run": {"id": "owned-run"}}));
                    result.status = status;
                    settle(&request, &result).await.unwrap();
                }),
            ),
        )
        .await;
    }
    let invalid = [
        "not-json".to_owned(),
        json!({"managed_commands":[{"status":"succeeded"}]}).to_string(),
    ];
    for (id, raw) in runs[4..].iter().zip(&invalid) {
        sqlx::query(
            "INSERT INTO turn_checkpoints(run_id,checkpoint_json,updated_at) VALUES(?,?,'now')",
        )
        .bind(id)
        .bind(raw)
        .execute(&*pool)
        .await
        .unwrap();
    }
    let dequeued = runtime.delete_session_runs("chat-a").await.unwrap();
    assert!(dequeued.contains(&runs[1]));
    assert!(dequeued.contains(&runs[4]));
    assert!(dequeued.contains(&runs[5]));
    for index in [0, 1, 4, 5] {
        let run = runtime.get_run(&runs[index]).await.unwrap();
        assert_eq!(run.state, crate::runtime::RunState::Aborted);
        assert!(run.abort_requested);
    }
    for index in [2, 3] {
        assert!(runtime.get_run(&runs[index]).await.is_err());
        assert!(store.chain_for_run(&runs[index]).await.unwrap().is_none());
    }
    for index in [0, 1] {
        let retained = store.chain_for_run(&runs[index]).await.unwrap().unwrap();
        assert_eq!(retained.as_object().unwrap().len(), 2);
        assert_eq!(retained["managed_commands"].as_array().unwrap().len(), 1);
    }
    for (id, expected) in runs[4..].iter().zip(&invalid) {
        let actual: String =
            sqlx::query_scalar("SELECT checkpoint_json FROM turn_checkpoints WHERE run_id=?")
                .bind(id)
                .fetch_one(&*pool)
                .await
                .unwrap();
        assert_eq!(&actual, expected);
    }
    assert!(store.resumable().await.unwrap().is_empty());
    assert!(runtime
        .finish_assistant_run(&runs[0])
        .await
        .unwrap()
        .is_none());
    let (_, started) = runtime
        .submit_assistant_run("chat-a", "chat-a", "new", "new", "test", "test")
        .await
        .unwrap();
    assert!(started);
}

#[tokio::test]
async fn full_access_and_non_main_turns_keep_managed_evidence_without_shell_continuations() {
    for (actor, turn, permission_policy) in [
        (
            "main",
            crate::caller::Turn::Main,
            crate::caller::PermissionPolicy::FullAccess,
        ),
        (
            "bronto",
            crate::caller::Turn::Agent,
            crate::caller::PermissionPolicy::Standard,
        ),
    ] {
        let pool = pool().await;
        let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
        let identity = Caller {
            actor: actor.into(),
            turn,
            permission_policy,
            ..caller()
        };
        scope("root", Arc::clone(&pool), async {
            assert!(checkpoint::current().is_none());
            assert!(checkpoint::snapshot().is_none());
            checkpoint::note_started("shell");
            checkpoint::flush().await?;
            assert!(store.chain_for_run("root").await?.is_none());
            for iteration in [7, 8] {
                set_iteration(iteration);
                checkpoint::with_call_key("0", async {
                    assert_eq!(
                        call_identity(),
                        Some(("root".into(), iteration as u64, "0".into()))
                    );
                    let mut request = request();
                    request.request_id = format!("managed-{iteration}");
                    let request = prepare(&identity, request).await?;
                    let before_dispatch = store.chain_for_run("root").await?.unwrap();
                    assert_eq!(before_dispatch.as_object().unwrap().len(), 2);
                    assert!(before_dispatch.get("engine").is_none());
                    assert!(before_dispatch.get("react").is_none());
                    let mut result = CommandResult::succeeded(
                        &request,
                        json!({"run": {"id": format!("owned-{iteration}")}}),
                    );
                    result.status = CommandStatus::Accepted;
                    settle(&request, &result).await?;
                    assert!(checkpoint::current().is_none());
                    assert!(checkpoint::snapshot().is_none());
                    Ok::<_, rushdino_common::AppError>(())
                })
                .await?;
            }
            let pending = pending_projection()?;
            assert_eq!(pending.len(), 2);
            assert_eq!(pending[0].resource_handle.as_deref(), Some("owned-7"));
            let mut delegated = identity.clone();
            delegated.depth = 1;
            checkpoint::with_call_key("different", async {
                assert!(prepare(&delegated, request()).await.is_err());
            })
            .await;
            Ok(())
        })
        .await
        .unwrap();
        // No ordinary save can upgrade an evidence-only owner into shell recovery.
        store.save_chain("root", &json!({"run_id":"root", "gen":999, "engine":{"stale":true}, "react":{"started":{"shell":true}}})).await.unwrap();
        let saved = store.chain_for_run("root").await.unwrap().unwrap();
        assert_eq!(saved.as_object().unwrap().len(), 2);
        assert!(store.resumable().await.unwrap().is_empty());
        let state: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id='root'")
            .fetch_one(&*pool)
            .await
            .unwrap();
        assert_eq!(state, "failed");
        let retained = store.chain_for_run("root").await.unwrap().unwrap();
        assert_eq!(retained["managed_commands"].as_array().unwrap().len(), 2);
        assert!(retained.get("engine").is_none());
        assert!(retained.get("react").is_none());
    }
}

#[tokio::test]
async fn evidence_scope_does_not_replace_an_existing_main_approval_continuation() {
    let pool = pool().await;
    let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
    checkpoint::scope(
        json!({"run_id":"root", "engine":{"owner":"main"}, "react":{"iteration":3}}),
        checkpoint::bind_pool(
            Arc::clone(&pool),
            scope("root", Arc::clone(&pool), async {
                assert!(checkpoint::current().is_some());
                checkpoint::with_call_key("0", async {
                    let request = prepare(&caller(), request()).await?;
                    let mut result =
                        CommandResult::succeeded(&request, json!({"run":{"id":"owned-run"}}));
                    result.status = CommandStatus::Accepted;
                    settle(&request, &result).await
                })
                .await
            }),
        ),
    )
    .await
    .unwrap();
    let saved = store.chain_for_run("root").await.unwrap().unwrap();
    assert_eq!(saved["engine"]["owner"], "main");
    assert_eq!(saved["react"]["iteration"], 3);
    assert_eq!(saved["managed_commands"].as_array().unwrap().len(), 1);
    assert_eq!(store.resumable().await.unwrap().len(), 1);
    let state: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id='root'")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(state, "running");
}

#[tokio::test]
async fn independent_saved_owner_cannot_restart_before_startup_recovery_resolves_it() {
    let pool = pool().await;
    let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
    scope("root", Arc::clone(&pool), async {
        checkpoint::with_call_key("0", async {
            prepare(&caller(), request()).await?;
            Ok(())
        })
        .await
    })
    .await
    .unwrap();
    let saved = store.chain_for_run("root").await.unwrap().unwrap();
    let mut polled = false;
    let result = scope("root", Arc::clone(&pool), async {
        polled = true;
        Ok(())
    })
    .await;
    assert!(result.is_err());
    assert!(!polled, "an evidence-only owner restarted its tool loop");
    assert_eq!(store.chain_for_run("root").await.unwrap().unwrap(), saved);
    assert!(store.resumable().await.unwrap().is_empty());
    let state: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id='root'")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(state, "failed");
    assert_eq!(store.chain_for_run("root").await.unwrap().unwrap(), saved);
}
