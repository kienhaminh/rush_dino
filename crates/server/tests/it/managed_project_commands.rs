//! Project-owned managed mutations keep their own evidence without shell continuation.
use reqwest::Method;
use rushdino_agent::approval_checkpoint::ApprovalCheckpointStore;
use rushdino_common::config::PermissionPolicy;
use serde_json::{json, Value};

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

fn envelope(output: &str) -> Value {
    let (_, stdout) = output.split_once("\nstdout:\n").expect("bash stdout");
    let (stdout, _) = stdout.split_once("\nstderr:\n").expect("bash stderr");
    serde_json::from_str(stdout.trim()).expect("managed command envelope")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_main_persists_distinct_batch_intents_and_never_resumes_uncertain_effects() {
    let mut evidence = Vec::new();
    for policy in [PermissionPolicy::Standard, PermissionPolicy::FullAccess] {
        let home = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let h = ToolHarness::start(home.path(), |config| {
            config.security.permission_policy = policy;
        })
        .await;
        let project = h
            .api
            .post(
                "/api/projects",
                json!({"name":"Managed Project", "path":workspace.path()}),
            )
            .await;
        let project = project["id"].as_str().unwrap();
        let session = format!("project-main-{project}");
        let command = format!("rushdino task create --project-id {project} --title 'Project managed draft' --request 'Inspect Project persistence' --criterion 'Findings are recorded'");
        let call = json!({"tool":"bash", "args":{"command":command,"timeoutSeconds":10}});
        let input = json!({"steps":[[call.clone()],[call]]}).to_string();
        let barrier = h
            .llm
            .pause_every_request_containing("Project managed draft");
        let (status, run) = h
            .api
            .call(
                Method::POST,
                "/api/runs",
                Some(json!({"message":input,"conversationId":"desktop","projectId":project})),
            )
            .await;
        assert!(status.is_success(), "{run}");
        let run_id = run["id"].as_str().unwrap().to_owned();
        let pool = h.state.pool();
        let store = ApprovalCheckpointStore::new(pool.clone());
        barrier.wait_for_matching(1).await;
        barrier.release();

        let mut saved = Value::Null;
        let mut results = Vec::new();
        for batch in 1..=2 {
            // Each follow-up is held after the tool result and Project transcript flush.
            barrier.wait_for_matching(batch + 1).await;
            saved = store.chain_for_run(&run_id).await.unwrap().unwrap();
            assert!(saved.get("engine").is_none(), "{saved}");
            assert!(saved.get("react").is_none(), "{saved}");
            let ledger = saved["managed_commands"].as_array().unwrap();
            assert_eq!(ledger.len(), batch, "{saved}");
            assert!(ledger.iter().all(|intent| intent["status"] == "succeeded"));
            let transcript: Vec<String> = sqlx::query_scalar(
                "SELECT content FROM messages WHERE conversation_id=? AND role='tool' ORDER BY created_at,id",
            )
            .bind(&session)
            .fetch_all(pool.as_ref())
            .await
            .unwrap();
            assert_eq!(transcript.len(), batch, "Project checkpoint lost a result");
            results = transcript.iter().map(|output| envelope(output)).collect();
            for result in &results {
                assert_eq!(result["status"], "succeeded", "{result}");
                assert_eq!(result["replayed"], false, "{result}");
                assert_eq!(result["commandId"], "task.create", "{result}");
                assert!(ledger.iter().any(|intent| {
                    intent["request"]["requestId"] == result["requestId"]
                        && intent["resource_handle"] == result["data"]["id"]
                }));
            }
            barrier.release();
        }
        let done = h
            .api
            .get(&format!(
                "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
            ))
            .await;
        assert_eq!(done["state"], "completed", "{done}");
        assert_ne!(results[0]["requestId"], results[1]["requestId"]);
        assert_ne!(results[0]["data"]["id"], results[1]["data"]["id"]);
        let tasks = h.api.get("/api/tasks").await;
        assert_eq!(tasks["items"].as_array().unwrap().len(), 2, "{tasks}");
        let shell_admissions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM shell_inflight")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        assert_eq!(shell_admissions, 0, "managed call launched a host shell");
        assert!(store.chain_for_run(&run_id).await.unwrap().is_none());
        let attribution: (String, String, String) = sqlx::query_as(
            "SELECT r.source,p.project_id,p.agent_id FROM runtime_runs r JOIN runtime_run_projects p ON p.run_id=r.id WHERE r.id=?",
        )
        .bind(&run_id).fetch_one(pool.as_ref()).await.unwrap();
        assert_eq!(
            attribution,
            ("project_main".into(), project.into(), "main".into())
        );
        let transcript: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id,role,content FROM messages WHERE conversation_id=? ORDER BY created_at,id",
        )
        .bind(&session)
        .fetch_all(pool.as_ref())
        .await
        .unwrap();
        assert_eq!(
            transcript
                .iter()
                .filter(|(_, role, _)| role == "tool")
                .count(),
            2
        );
        assert_eq!(
            transcript
                .iter()
                .filter(|(id, _, _)| id == &format!("project-input-{run_id}-task"))
                .count(),
            1,
            "Project input checkpoint was replaced or duplicated"
        );
        assert!(transcript
            .iter()
            .any(|(_, role, text)| role == "assistant" && text == "done"));

        // Rehearse either startup ordering with real saved intent and no live owner.
        let requests = h.state.engine().unwrap().project_requests.clone();
        h.stop().await;
        sqlx::query("UPDATE runtime_runs SET state='running',completed_at=NULL WHERE id=?")
            .bind(&run_id)
            .execute(pool.as_ref())
            .await
            .unwrap();
        let uncertain = if policy == PermissionPolicy::Standard {
            "unknown"
        } else {
            "accepted"
        };
        saved["managed_commands"][0]["status"] = json!(uncertain);
        saved["managed_commands"][0]["recovery"] = json!(if uncertain == "unknown" {
            "inspect_state"
        } else {
            "wait"
        });
        store.save_chain(&run_id, &saved).await.unwrap();
        sqlx::query("UPDATE agent_messages SET state='processing' WHERE id IN (SELECT message_id FROM project_requests WHERE run_id=?)")
            .bind(&run_id).execute(pool.as_ref()).await.unwrap();
        requests.recover().await.unwrap();
        let mut polled = false;
        assert!(
            rushdino_agent::managed_commands::scope(&run_id, pool.clone(), async {
                polled = true;
                Ok(())
            })
            .await
            .is_err()
        );
        assert!(!polled, "Project restarted an evidence-only tool loop");
        assert!(!store
            .resumable()
            .await
            .unwrap()
            .iter()
            .any(|(id, _, _)| id == &run_id));
        requests.recover().await.unwrap();
        let recovered: (String, String) = sqlx::query_as(
            "SELECT r.state,m.state FROM runtime_runs r JOIN project_requests q ON q.run_id=r.id JOIN agent_messages m ON m.id=q.message_id WHERE r.id=?",
        )
        .bind(&run_id).fetch_one(pool.as_ref()).await.unwrap();
        assert_eq!(recovered, ("failed".into(), "processed".into()));
        let retained = store.chain_for_run(&run_id).await.unwrap().unwrap();
        assert_eq!(retained["managed_commands"].as_array().unwrap().len(), 1);
        assert_eq!(retained["managed_commands"][0]["status"], uncertain);
        assert!(retained.get("engine").is_none());
        assert!(retained.get("react").is_none());
        let after: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id,role,content FROM messages WHERE conversation_id=? ORDER BY created_at,id",
        )
        .bind(&session)
        .fetch_all(pool.as_ref())
        .await
        .unwrap();
        assert_eq!(after, transcript, "startup changed the Project transcript");
        let task_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE project_id=?")
            .bind(project)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        assert_eq!(task_count, 2, "startup replayed a task mutation");
        evidence.push(json!({"policy":policy,"runId":run_id,"commands":results,"tasks":tasks,"shellAdmissions":shell_admissions,"recovered":recovered,"retainedStatus":uncertain,"projectTranscript":transcript}));
    }
    write_artifact("managed_project_commands.json", &json!(evidence));
}
