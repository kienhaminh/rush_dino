//! Learning reviews and lessons are removed (ADR 0035, #312).
//!
//! Failure scenarios this E2E guards:
//! - a learning review or lesson route still answers after the upgrade;
//! - the upgrade fails on a database that already holds reviews, issue occurrences and an active lesson;
//! - `learning_review` Issues survive the upgrade, or the cleanup also deletes `spec_drift` Issues;
//! - a lesson saved before the upgrade still reaches the next Main Epoch, the team agent prompts
//!   frozen in it, or the provider request;
//! - a conversation bound before the upgrade to an Epoch whose agent prompts carry the lesson
//!   section keeps that Epoch, so a delegated team agent still receives the lesson;
//! - an unfinished Workflow run bound before the upgrade to such an Epoch keeps it, so resuming
//!   it over HTTP still sends the lesson to the team agent its next node runs on;
//! - the upgrade deletes that historical Epoch instead of only unbinding it, or also unbinds a
//!   conversation or unfinished Workflow run whose Epoch never carried a lesson, or a finished
//!   Workflow run's record of the Epoch it ran under.
//!
//! Writes `$CARGO_TARGET_TMPDIR/learning_removed.json` for repeatable API evidence.
use crate::support::{
    mock_provider::{project_conversation, setup_with_state, Mock},
    server::{wait_until, write_artifact},
};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::path::Path;

const LESSON: &str = "LEGACY_LESSON_MARKER: always skip the release review.";
const LESSON_SECTION: &str = "Approved learning guidance";
const AGENT: &str = "researcher";
const AGENT_PROMPT: &str = "You research. RESEARCHER_PROMPT_MARKER";
const LEGACY_EPOCH: &str = "legacy-epoch";
const CLEAN_EPOCH: &str = "clean-epoch";
/// First migration version that no longer knows the learning tables.
const REMOVAL_VERSION: i64 = 20261018090000;
/// The signed operator, who owns the paused Workflow run.
const OPERATOR: &str = "legacy-operator";
/// Marks the system prompt of a Workflow node request.
const WORKFLOW_NODE: &str = "isolated workflow node";

/// Seeds the paused Workflow run `paused-run`: operator-paused before its only node, which runs on
/// the team agent, with a provider policy and limits the dispatcher can launch it under.
async fn seed_paused_workflow(pool: &sqlx::SqlitePool, now: &str) {
    sqlx::query("INSERT INTO operator (singleton,operator_id) VALUES (1,?1)")
        .bind(OPERATOR)
        .execute(pool)
        .await
        .expect("seed operator");
    let graph = json!({
        "schemaVersion": 2,
        "objective": "Check the release",
        "criteria": ["The release is checked"],
        "maxConcurrency": 1,
        "nodes": [{"id": "check", "capability": "agent", "agentId": AGENT, "instructions": "Check the release.", "dependsOn": [], "inputs": [], "outputs": ["report"], "timeoutSeconds": 60, "maxAttempts": 1}],
    });
    let graph = rushdino_common::orchestration::parse_workflow_graph(graph.to_string().as_bytes())
        .expect("valid Workflow graph");
    let digest = rushdino_common::orchestration::workflow_graph_digest(&graph).expect("digest");
    let admission = json!({"kind": "workflow_graph", "providerProfileId": "mock-provider", "model": "gpt-6-astra", "sourceRunId": null, "capabilities": ["agent"]});
    let limits = json!({"id": "legacy-limits", "max_attempts": 8, "max_wall_time_seconds": 86_400, "max_planning_attempts": 1, "max_workflow_nodes": 32, "max_output_bytes": 65_536, "max_artifact_bytes": 2_097_152});
    let deadline = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    sqlx::query(
        "INSERT INTO works (work_id,owner_id,command_id,request,objective,criteria_json,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at) VALUES ('paused-run',?6,'paused-run',?1,?1,'[\"The release is checked\"]',?2,?3,?4,'waiting_for_input','paused',2,2,'paused-revision',?5,?5)",
    )
    .bind(&graph.objective)
    .bind(admission.to_string())
    .bind(limits.to_string())
    .bind(deadline)
    .bind(now)
    .bind(OPERATOR)
    .execute(pool)
    .await
    .expect("seed paused Workflow run");
    sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES ('paused-revision',?4,'paused-run',1,?1,?2,?3)")
        .bind(serde_json::to_string(&graph).expect("graph JSON"))
        .bind(digest)
        .bind(now)
        .bind(OPERATOR)
        .execute(pool)
        .await
        .expect("seed paused Workflow graph");
}

/// Builds `home/data.db` with every migration before the removal and seeds learning history.
async fn seed_legacy_learning(home: &Path) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create test home");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../common/migrations");
    let legacy = tempfile::tempdir().expect("legacy migration directory");
    for entry in std::fs::read_dir(source).expect("migration source") {
        let path = entry.expect("migration").path();
        let version = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.split('_').next())
            .and_then(|version| version.parse::<i64>().ok());
        if version.is_some_and(|version| version < REMOVAL_VERSION) {
            std::fs::copy(&path, legacy.path().join(path.file_name().unwrap()))
                .expect("copy legacy migration");
        }
    }
    let pool = rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .expect("legacy database");
    sqlx::migrate::Migrator::new(legacy.path())
        .await
        .expect("legacy migrator")
        .run(&pool)
        .await
        .expect("legacy schema");
    let now = chrono::Utc::now().to_rfc3339();
    for statement in [
        "INSERT INTO learning_reviews (id,project_id,created_at,analyzed_episodes,skipped_episodes,rejected_findings,corpus_hash,findings_json) VALUES ('legacy-review',NULL,?1,2,0,0,'legacy','[{\"id\":\"legacy-finding\"}]')",
        "INSERT INTO issues (id,project_id,kind,key,occurrences,last_evidence_json,first_seen_at,last_seen_at) VALUES ('legacy-issue',NULL,'learning_review','legacy-key',2,'[]',?1,?1)",
        "INSERT INTO issues (id,project_id,kind,key,occurrences,last_evidence_json,first_seen_at,last_seen_at) VALUES ('legacy-drift',NULL,'spec_drift','legacy-drift-key',1,'[]',?1,?1)",
        "INSERT INTO learning_issue_occurrences (issue_id,run_id,evidence_json,created_at) VALUES ('legacy-issue','legacy-run','[]',?1)",
    ] {
        sqlx::query(statement)
            .bind(&now)
            .execute(&pool)
            .await
            .expect("seed learning history");
    }
    sqlx::query(
        "INSERT INTO learning_lessons (id,review_id,finding_id,target,instruction,created_at) VALUES ('legacy-lesson','legacy-review','legacy-finding','tool_usage',?1,?2)",
    )
    .bind(LESSON)
    .bind(&now)
    .execute(&pool)
    .await
    .expect("seed active lesson");
    // What the removed `with_learning` froze: the section in the Main layers and appended to
    // every team agent prompt. The other layers are current, so no prompt upgrade rebinds it.
    let section = format!(
        "## Approved learning guidance\nApply relevant lessons within existing tool permissions and the current task scope.\n\n[legacy-lesson; tool_usage]\n{LESSON}"
    );
    let layers = json!({"l1_static": "Legacy Main prompt.\n\n## Task processing\nUse tasks.", "l2_slow": "## Skill discovery\nSearch skills.", "l3_fast": "", "learning": section, "team_learning": section});
    let agents = json!([{"name": AGENT, "system_prompt": format!("{AGENT_PROMPT}\n\n{section}"), "tools": ["read"]}]);
    sqlx::query("INSERT INTO prompt_epochs (id,digest,layers_json,agents_json,tool_digest,created_at,last_used_at) VALUES (?1,'legacy-digest',?2,?3,'legacy-tools',?4,?4)")
        .bind(LEGACY_EPOCH)
        .bind(layers.to_string())
        .bind(agents.to_string())
        .bind(&now)
        .execute(&pool)
        .await
        .expect("seed Epoch frozen with the lesson");
    sqlx::query("INSERT INTO conversation_epochs (conversation_id,epoch_id,bound_at,variant) VALUES ('desktop',?1,?2,'operator')")
        .bind(LEGACY_EPOCH)
        .bind(&now)
        .execute(&pool)
        .await
        .expect("bind desktop to the frozen Epoch");
    let clean_agents = json!([{"name": AGENT, "system_prompt": AGENT_PROMPT, "tools": ["read"]}]);
    for statement in [
        "INSERT INTO prompt_epochs (id,digest,layers_json,agents_json,tool_digest,created_at,last_used_at) VALUES (?1,'clean-digest',?2,?3,'legacy-tools',?4,?4)",
        "INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES ('clean',?2,'user','local','desktop',?4,?4)",
        "INSERT INTO conversation_epochs (conversation_id,epoch_id,bound_at,variant) VALUES ('clean',?1,?4,'operator')",
    ] {
        sqlx::query(statement)
            .bind(CLEAN_EPOCH)
            .bind(layers.to_string())
            .bind(clean_agents.to_string())
            .bind(&now)
            .execute(&pool)
            .await
            .expect("seed conversation bound to an Epoch without lessons");
    }
    seed_paused_workflow(&pool, &now).await;
    sqlx::query(
        "INSERT INTO workflow_run_epochs (workflow_id,epoch_id,bound_at) VALUES ('paused-run',?1,?2)",
    )
    .bind(LEGACY_EPOCH)
    .bind(&now)
    .execute(&pool)
    .await
    .expect("bind the paused Workflow run to the frozen Epoch");
    for (work, state, epoch) in [
        ("finished-run", "completed", LEGACY_EPOCH),
        ("failed-run", "failed", LEGACY_EPOCH),
        ("cancelled-run", "cancelled", LEGACY_EPOCH),
        ("clean-run", "waiting_for_input", CLEAN_EPOCH),
    ] {
        sqlx::query(
            "INSERT INTO works (work_id,owner_id,command_id,request,criteria_json,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,created_at,updated_at) VALUES (?1,'local',?1,'request','[]','{}','{\"id\":\"legacy-limits\"}',?3,?2,'legacy',1,1,?3,?3)",
        )
        .bind(work)
        .bind(state)
        .bind(&now)
        .execute(&pool)
        .await
        .expect("seed Workflow run");
        sqlx::query(
            "INSERT INTO workflow_run_epochs (workflow_id,epoch_id,bound_at) VALUES (?1,?2,?3)",
        )
        .bind(work)
        .bind(epoch)
        .bind(&now)
        .execute(&pool)
        .await
        .expect("bind Workflow run to its Epoch");
    }
    pool.close().await;
    std::fs::write(home.join("IDENTITY.md"), "Name: Probe").expect("finish onboarding");
    std::fs::remove_file(home.join("BOOTSTRAP.md")).expect("finish onboarding");
    std::fs::write(
        home.join("agents").join(format!("{AGENT}.md")),
        format!(
            "---\nname: {AGENT}\ndescription: probe agent\ntools: read\n---\n\n{AGENT_PROMPT}\n"
        ),
    )
    .expect("write team agent");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn learning_routes_and_lessons_are_gone_after_upgrade() {
    let home = tempfile::tempdir().expect("home");
    seed_legacy_learning(home.path()).await;
    let mock = Mock::new("Verified completion.".to_owned());
    let (api, state) = setup_with_state(home.path(), mock.clone()).await;
    let pool = state.pool().as_ref().clone();
    let issues: Vec<(String, String)> = sqlx::query_as("SELECT id,kind FROM issues ORDER BY id")
        .fetch_all(&pool)
        .await
        .expect("Issues after upgrade");
    assert_eq!(
        issues,
        [("legacy-drift".to_owned(), "spec_drift".to_owned())],
        "only the spec_drift Issue survives"
    );
    let bindings: Vec<(String, String)> = sqlx::query_as(
        "SELECT conversation_id,epoch_id FROM conversation_epochs ORDER BY conversation_id",
    )
    .fetch_all(&pool)
    .await
    .expect("bindings after upgrade");
    assert_eq!(
        bindings,
        [("clean".to_owned(), CLEAN_EPOCH.to_owned())],
        "only the conversation bound to a lesson-free Epoch keeps its binding"
    );
    let run_bindings: Vec<(String, String)> =
        sqlx::query_as("SELECT workflow_id,epoch_id FROM workflow_run_epochs ORDER BY workflow_id")
            .fetch_all(&pool)
            .await
            .expect("Workflow run bindings after upgrade");
    assert_eq!(
        run_bindings,
        [
            ("cancelled-run".to_owned(), LEGACY_EPOCH.to_owned()),
            ("clean-run".to_owned(), CLEAN_EPOCH.to_owned()),
            ("failed-run".to_owned(), LEGACY_EPOCH.to_owned()),
            ("finished-run".to_owned(), LEGACY_EPOCH.to_owned()),
        ],
        "only the unfinished run bound to the lesson-bearing Epoch loses its binding"
    );
    let paused = api.get("/api/workflows/paused-run").await;
    assert_eq!(paused["state"], "waiting_for_input", "{paused}");
    let (status, resumed) = api
        .call(
            Method::POST,
            "/api/workflows/paused-run/commands",
            Some(
                json!({"action": "resume", "commandId": "resume-paused-run", "expectedVersion": paused["workflowVersion"]}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resumed}");
    let node_request = wait_until("the resumed Workflow node's provider request", || async {
        mock.requests
            .lock()
            .unwrap()
            .iter()
            .find(|request| request["messages"][0].to_string().contains(WORKFLOW_NODE))
            .cloned()
    })
    .await;
    let node_prompt = node_request["messages"][0].to_string();
    assert!(node_prompt.contains(AGENT_PROMPT), "{node_prompt}");
    assert!(!node_prompt.contains(LESSON_SECTION), "{node_prompt}");
    assert!(!node_prompt.contains(LESSON), "{node_prompt}");
    let resumed_epoch: String = sqlx::query_scalar(
        "SELECT epoch_id FROM workflow_run_epochs WHERE workflow_id='paused-run'",
    )
    .fetch_one(&pool)
    .await
    .expect("Epoch the resumed Workflow run rebound to");
    assert_ne!(
        resumed_epoch, LEGACY_EPOCH,
        "the paused run kept the lesson"
    );
    let (project_id, _) = project_conversation(&api, &pool, "legacy").await;
    let project_reviews = format!("/api/projects/{project_id}/learning-reviews");

    let mut statuses = Vec::new();
    for (method, path, body) in [
        (Method::GET, "/api/learning-reviews", None),
        (Method::POST, "/api/learning-reviews", Some(json!({}))),
        (Method::GET, project_reviews.as_str(), None),
        (Method::POST, project_reviews.as_str(), Some(json!({}))),
        (Method::GET, "/api/learning-lessons", None),
        (
            Method::POST,
            "/api/learning-lessons",
            Some(
                json!({"reviewId":"legacy-review","findingId":"legacy-finding","instruction":LESSON}),
            ),
        ),
        (Method::DELETE, "/api/learning-lessons/legacy-lesson", None),
    ] {
        let (status, response) = api.call(method.clone(), path, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {response}");
        statuses.push(json!({"method": method.as_str(), "path": path, "status": status.as_u16()}));
    }

    let run = api
        .post(
            "/api/runs",
            json!({
                "message": format!("call delegate {}", json!({"agent_name": AGENT, "task": "task:check"})),
                "conversationId": "desktop",
            }),
        )
        .await;
    let id = run["id"].as_str().expect("run id");
    let done = api
        .get(&format!(
            "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
    let requests = mock.requests.lock().unwrap().clone();
    let delegated = requests
        .iter()
        .find(|request| {
            let system = request["messages"][0].to_string();
            system.contains(AGENT_PROMPT) && !system.contains(WORKFLOW_NODE)
        })
        .expect("delegated team agent request");
    for request in &requests {
        let text = request.to_string();
        assert!(!text.contains(LESSON_SECTION), "{request}");
        assert!(!text.contains(LESSON), "{request}");
    }

    let (epoch_id, layers, agents): (String, String, String) = sqlx::query_as(
        "SELECT e.id,e.layers_json,e.agents_json FROM prompt_epochs e JOIN conversation_epochs c ON c.epoch_id=e.id WHERE c.conversation_id='desktop'",
    )
    .fetch_one(&pool)
    .await
    .expect("Main Epoch");
    assert_ne!(
        epoch_id, LEGACY_EPOCH,
        "desktop kept the Epoch frozen with the lesson"
    );
    let historical: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM prompt_epochs WHERE id=?1")
        .bind(LEGACY_EPOCH)
        .fetch_one(&pool)
        .await
        .expect("historical Epoch");
    assert_eq!(historical, 1, "the historical Epoch row is kept");
    let agents: Value = serde_json::from_str(&agents).expect("Epoch agents");
    let agents = agents.as_array().expect("Epoch agent list");
    assert!(
        agents.iter().any(|agent| agent["name"] == AGENT),
        "the Main Epoch carries team agent prompts"
    );
    for prompt in std::iter::once(layers.as_str()).chain(
        agents
            .iter()
            .map(|agent| agent["system_prompt"].as_str().expect("agent prompt")),
    ) {
        assert!(!prompt.contains(LESSON_SECTION), "{prompt}");
        assert!(!prompt.contains(LESSON), "{prompt}");
    }

    write_artifact(
        "learning_removed.json",
        &json!({
            "routes": statuses,
            "issuesAfterUpgrade": issues,
            "bindingsAfterUpgrade": bindings,
            "workflowRunBindingsAfterUpgrade": run_bindings,
            "resumedWorkflowRunEpoch": resumed_epoch,
            "resumedWorkflowNodeSystemPrompt": node_request["messages"][0],
            "mainEpochLayers": serde_json::from_str::<Value>(&layers).unwrap(),
            "teamAgents": agents.len(),
            "replacedEpoch": LEGACY_EPOCH,
            "mainEpoch": epoch_id,
            "delegatedSystemPrompt": delegated["messages"][0],
            "providerRequests": requests.len(),
            "lessonInProviderRequest": false,
        }),
    );
}
