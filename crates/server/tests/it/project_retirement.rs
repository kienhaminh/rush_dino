//! Legacy assignments survive active work and retire after every terminal outcome.
//! Specialist sessions and transcripts must survive removal of their PM membership.
use crate::support::{project_evidence::Evidence, tool_llm::ToolHarness};
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_pm_assignment_retires_after_success_failure_and_abort() {
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let engine = h.state.engine().expect("engine");
    let pool = h.state.pool();
    let mut evidence = Evidence::new("legacy_retirement", "project_retirement::");
    for outcome in ["completed", "failed", "aborted"] {
        let (project, _) = h.create_project(outcome).await;
        let (_, specialist, run, _) = seed_legacy_request(&h, &project, outcome).await;
        engine
            .project_requests
            .publish_results()
            .await
            .expect("active publication");
        assert!(engine
            .project_team
            .pm(&project)
            .await
            .expect("active assignment")
            .is_some());

        sqlx::query("UPDATE runtime_runs SET state=?,completed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?")
            .bind(outcome)
            .bind(&run)
            .execute(pool.as_ref())
            .await
            .expect("terminal outcome");
        engine
            .project_requests
            .publish_results()
            .await
            .expect("terminal publication");
        evidence.record("terminal_publication", json!({"outcome":outcome,"project":project,"pm":engine.project_team.pm(&project).await.expect("PM state")}));
        assert!(
            engine
                .project_team
                .pm(&project)
                .await
                .expect("retired assignment")
                .is_none(),
            "{outcome} retained a fixed PM"
        );
        let members = engine
            .project_team
            .members(&project)
            .await
            .expect("specialists retained");
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].agent_id, "stego");
        assert_eq!(members[0].session_id, specialist);
        assert!(members[0].manager_agent_id.is_none());
        let history: String = sqlx::query_scalar("SELECT content FROM messages WHERE id=?")
            .bind(format!("history-{outcome}"))
            .fetch_one(pool.as_ref())
            .await
            .expect("history retained");
        assert_eq!(history, "Historical result");
        evidence.record(
            outcome,
            json!({"project":project,"retired":true,"members":members,"history":history}),
        );
    }
    evidence.snapshot(pool.as_ref()).await;
    h.stop().await;
}

async fn seed_legacy_request(
    h: &ToolHarness,
    project: &str,
    outcome: &str,
) -> (String, String, String, String) {
    let pool = h.state.pool();
    let session = format!("legacy-pm-{outcome}");
    let specialist = format!("legacy-specialist-{outcome}");
    let run = format!("legacy-run-{outcome}");
    let message = format!("legacy-message-{outcome}");
    for id in [&session, &specialist] {
        sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,project_id,created_at,updated_at) VALUES (?,?,'agent','local','agent',?,strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
        .bind(id).bind(id).bind(&project).execute(pool.as_ref()).await.expect("legacy session");
    }
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant','Historical result',strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
        .bind(format!("history-{outcome}")).bind(&session).execute(pool.as_ref()).await.expect("history");
    sqlx::query(
        "INSERT INTO project_pm (project_id,agent_id,session_id,state) VALUES (?,'rex',?,'ready')",
    )
    .bind(&project)
    .bind(&session)
    .execute(pool.as_ref())
    .await
    .expect("legacy PM");
    sqlx::query("INSERT INTO project_team_members (project_id,agent_id,session_id,role,manager_agent_id) VALUES (?,'rex',?,'pm',NULL),(?,'stego',?,'specialist','rex')")
        .bind(&project).bind(&session).bind(&project).bind(&specialist).execute(pool.as_ref()).await.expect("legacy memberships");
    sqlx::query("INSERT INTO runtime_runs (id,kind,state,source,session_id,conversation_id,title,input_text,provider,model,created_at,updated_at) VALUES (?,'assistant','queued','project_pm',?,?,'Legacy task','Review Project','ollama','recorded',strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
        .bind(&run).bind(&session).bind(&session).execute(pool.as_ref()).await.expect("queued legacy run");
    sqlx::query("INSERT INTO runtime_run_projects (run_id,project_id,agent_id,session_id,origin_conversation_id) VALUES (?,?,'rex',?,'desktop')")
        .bind(&run).bind(&project).bind(&session).execute(pool.as_ref()).await.expect("Project binding");
    sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,state,queue_key,created_at) VALUES (?,'main','rex','Review Project','processed',?,strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
        .bind(&message).bind(&session).execute(pool.as_ref()).await.expect("legacy inbox receipt");
    sqlx::query("INSERT INTO project_requests (message_id,run_id) VALUES (?,?)")
        .bind(&message)
        .bind(&run)
        .execute(pool.as_ref())
        .await
        .expect("legacy request");
    (session, specialist, run, message)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queued_legacy_pm_work_keeps_captured_tools_or_the_bundled_legacy_contract() {
    use rushdino_agent::epoch::{EpochStore, PromptVariant};
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {
        rushdino_common::starter_team::seed(home.path()).expect("six shared teammates");
    })
    .await;
    let pool = h.state.pool();
    let engine = h.state.engine().expect("engine");
    let epochs = EpochStore::new(pool.clone());
    let mut evidence = Evidence::new("legacy_executor", "project_retirement::");
    for captured in [true, false] {
        let label = if captured { "frozen" } else { "unstarted" };
        let (project, _) = h.create_project(label).await;
        let (session, _, run, message) = seed_legacy_request(&h, &project, label).await;
        if captured {
            let id = engine
                .capture_run_epoch()
                .await
                .expect("capture fixture epoch");
            let mut snapshot = epochs.epoch(&id).await.expect("fixture snapshot").snapshot;
            let rex = snapshot
                .agents
                .iter_mut()
                .find(|agent| agent.name == "rex")
                .expect("Rex snapshot");
            rex.system_prompt = "LEGACY_FROZEN_PM_COORDINATION".into();
            rex.tools = Some(vec!["delegate".into(), "read".into(), "agent_inbox".into()]);
            epochs
                .rebind_conversation(&session, PromptVariant::AgentTurn, snapshot)
                .await
                .expect("legacy captured epoch");
        }
        let task = format!("LEGACY_ROLE_RESEARCH_{label}");
        let input =
            json!({"tool":"delegate","args":{"agent_name":"stego","task":task}}).to_string();
        sqlx::query("UPDATE agent_messages SET content=?,state='pending' WHERE id=?")
            .bind(&input)
            .bind(&message)
            .execute(pool.as_ref())
            .await
            .expect("admitted legacy task");
        let completed = h
            .api
            .get(&format!(
                "/api/runs/{run}/wait?timeoutMs=30000&requireTerminal=true"
            ))
            .await;
        evidence.record(label, completed.clone());
        assert_eq!(completed["state"], "completed", "{completed}");
        let requests = h.requests.lock().unwrap().clone();
        let coordinator = requests
            .iter()
            .find(|request| {
                request["messages"].as_array().is_some_and(|messages| {
                    messages
                        .iter()
                        .any(|message| message["role"] == "user" && message["content"] == input)
                })
            })
            .expect("legacy provider request");
        let expected = if captured {
            "LEGACY_FROZEN_PM_COORDINATION"
        } else {
            "manager assigned to this Project"
        };
        assert!(coordinator.to_string().contains(expected), "{coordinator}");
        let transcript = serde_json::json!({"messages":rushdino_agent::conversation::ConversationManager::new(pool.clone()).get_messages(&session).await.expect("legacy messages")});
        evidence.record(
            "legacy_attempt",
            json!({"requests":requests,"transcript":transcript}),
        );
        assert!(
            requests.iter().any(
                |request| request["messages"]
                    .as_array()
                    .is_some_and(|messages| messages
                        .iter()
                        .any(|message| message["role"] == "user" && message["content"] == task))
            ),
            "legacy request did not execute its specialist"
        );

        assert!(
            transcript["messages"]
                .as_array()
                .expect("legacy transcript")
                .iter()
                .any(|message| message["role"] == "tool"
                    && message["content"]
                        .as_str()
                        .is_some_and(|content| content.contains("done")
                            && !content.starts_with("[tool_error:"))),
            "{transcript}"
        );
        crate::support::server::wait_until("legacy result receipt publication", || async {
            let published: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM project_result_messages WHERE run_id=?)",
            )
            .bind(&run)
            .fetch_one(pool.as_ref())
            .await
            .expect("result receipt");
            published.then_some(())
        })
        .await;
        assert!(engine
            .project_team
            .pm(&project)
            .await
            .expect("retired legacy PM")
            .is_none());
        evidence.record(
            "legacy_execution",
            json!({"captured":captured,"request":coordinator,"transcript":transcript}),
        );
    }
    evidence.snapshot(pool.as_ref()).await;
    h.stop().await;
}
