//! Failure scenarios: missing Main/tool evidence, fabricated citations, cross-scope histories,
//! duplicate recurrence, cache stale after tool changes, unapproved guidance injection,
//! Main-only guidance reaching workers, stale guidance after revoke, mutable historical Epochs,
//! invalid approvals and concurrent guidance-budget overflow.
use crate::support::mock_provider::{project_conversation, seed_run, setup, Mock};
use crate::support::{server::write_artifact, signed::Signed};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use sqlx::SqlitePool;

const TOOL_LESSON: &str = "Validate tool arguments against the schema before execution; report the actual error if validation fails.";
const MAIN_LESSON: &str = "Main must check completion evidence before reporting success.";

fn findings() -> Value {
    let mut findings: Vec<Value> = ["tool_usage", "main_instructions", "skill", "knowledge"]
        .into_iter()
        .map(|target| {
            json!({
                "category":"missing_guidance", "target":target, "targetName":null,
                "title":format!("Repeated {target} verification gap"),
                "explanation":"Two independent runs recorded missing evidence checks.",
                "suggestion":if target == "main_instructions" { MAIN_LESSON } else { TOOL_LESSON },
                "evidence":[
                    {"sourceId":"span:tool-main:output","quote":"invalid argument: missing path"},
                    {"sourceId":"span:tool-project:output","quote":"invalid argument: missing path"}
                ]
            })
        })
        .collect();
    findings.push(json!({"category":"runtime_defect","target":"runtime","title":"Fabricated source","explanation":"unsupported","suggestion":"fix","evidence":[{"sourceId":"span:unknown:output","quote":"fake"}]}));
    json!({"findings": findings})
}

async fn fixture(api: &Signed, pool: &SqlitePool) -> String {
    let (project, conversation) = project_conversation(api, pool, "System learning project").await;
    seed_run(
        pool,
        &project,
        "desktop",
        "system-main",
        "Check evidence",
        "Missing verification",
    )
    .await;
    sqlx::query("UPDATE trace_spans SET project_id=NULL WHERE span_id='trace-system-main'")
        .execute(pool)
        .await
        .unwrap();
    seed_run(
        pool,
        &project,
        &conversation,
        "system-project",
        "Check evidence",
        "Missing verification",
    )
    .await;
    for (id, run, conversation, project_id) in [
        ("tool-main", "system-main", "desktop", None),
        (
            "tool-project",
            "system-project",
            conversation.as_str(),
            Some(project.as_str()),
        ),
    ] {
        sqlx::query("INSERT INTO trace_spans (span_id,trace_id,parent_span_id,kind,name,status,conversation_id,project_id,agent_id,epoch_id,input_excerpt,output_excerpt,failure_class,duration_ms,started_at,created_at) VALUES (?,?,?,'tool_call','read','error',?,?,'software-engineer','learning-epoch',?,?,'tool_error',12,?,?)")
            .bind(id).bind(format!("trace-{run}")).bind(format!("trace-{run}"))
            .bind(conversation).bind(project_id).bind(r#"{"path":"skills/review/SKILL.md"}"#)
            .bind("invalid argument: missing path; learning-review-operator-secret")
            .bind(chrono::Utc::now().to_rfc3339()).bind(chrono::Utc::now().to_rfc3339())
            .execute(pool).await.unwrap();
    }
    project
}

async fn review(api: &Signed) -> Value {
    let (status, report) = api
        .call(Method::POST, "/api/learning-reviews", Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{report}");
    report
}

async fn turn(api: &Signed, pool: &SqlitePool) -> (String, Value, Value) {
    let run = api
        .post(
            "/api/runs",
            json!({"message":"Check the completed work.","conversationId":"desktop"}),
        )
        .await;
    let id = run["id"].as_str().unwrap();
    let done = api
        .get(&format!(
            "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
    let (epoch, layers, agents): (String, String, String) = sqlx::query_as("SELECT e.id,e.layers_json,e.agents_json FROM prompt_epochs e JOIN conversation_epochs c ON c.epoch_id=e.id WHERE c.conversation_id='desktop'")
        .fetch_one(pool).await.unwrap();
    (
        epoch,
        serde_json::from_str(&layers).unwrap(),
        serde_json::from_str(&agents).unwrap(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn system_review_combines_main_and_project_tools_with_durable_evidence() {
    let home = tempfile::tempdir().unwrap();
    let mock = Mock::new(findings().to_string());
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let project = fixture(&api, &pool).await;
    let before = std::fs::read(home.path().join("agents/software-engineer.md")).unwrap();
    let report = review(&api).await;
    assert_eq!(report["scope"], "system");
    assert!(report["projectId"].is_null());
    assert_eq!(report["analyzedEpisodes"], 2);
    assert_eq!(report["rejectedFindings"], 1);
    for finding in report["findings"].as_array().unwrap() {
        assert_eq!(finding["occurrences"], 2);
        assert_eq!(finding["eligible"], true);
        let evidence = finding["evidence"].as_array().unwrap();
        assert!(evidence.iter().any(|e| e["projectId"].is_null()));
        assert!(evidence.iter().any(|e| e["projectId"] == project));
        for source in evidence {
            assert_eq!(source["sourceKind"], "tool_output");
            assert_eq!(source["agentId"], "software-engineer");
            assert!(source["spanId"].as_str().unwrap().starts_with("tool-"));
            assert_eq!(source["sourceHash"].as_str().unwrap().len(), 64);
            assert!(!source["sourceText"]
                .as_str()
                .unwrap()
                .contains("learning-review-operator-secret"));
        }
    }
    let cached = review(&api).await;
    assert_eq!(cached["id"], report["id"]);
    assert_eq!(mock.requests.lock().unwrap().len(), 1);
    let request = mock.requests.lock().unwrap()[0].clone();
    assert!(request["tools"].as_array().is_none_or(Vec::is_empty));
    assert!(request.to_string().contains("span:tool-project:outcome"));
    assert!(!request
        .to_string()
        .contains("learning-review-operator-secret"));
    // Wait for the review call's span, then check it carries no Project.
    let traced: Vec<Option<String>> = crate::support::eventually(
        || {
            sqlx::query_scalar("SELECT project_id FROM trace_spans WHERE kind='llm_call' AND json_extract(attributes_json,'$.purpose')='learning_review'")
                .fetch_all(&pool)
        },
        |rows| rows.as_ref().is_ok_and(|rows| !rows.is_empty()),
    )
    .await
    .unwrap();
    assert!(!traced.is_empty(), "system review inference is traced");
    assert!(traced.iter().all(Option::is_none), "{traced:?}");
    assert!(api
        .get(&format!("/api/projects/{project}/learning-reviews"))
        .await["items"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(api.get("/api/learning-lessons").await["items"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        std::fs::read(home.path().join("agents/software-engineer.md")).unwrap(),
        before
    );
    sqlx::query("UPDATE trace_spans SET output_excerpt='invalid argument: missing path; retry failed' WHERE span_id='tool-main'").execute(&pool).await.unwrap();
    let changed = review(&api).await;
    assert_ne!(changed["id"], report["id"]);
    assert_eq!(mock.requests.lock().unwrap().len(), 2);
    sqlx::query("DELETE FROM trace_spans WHERE trace_id LIKE 'trace-system-%'")
        .execute(&pool)
        .await
        .unwrap();
    let (reopened, _) = setup(home.path(), Mock::new(findings().to_string())).await;
    assert!(reopened.get("/api/learning-reviews").await["items"]
        .as_array()
        .unwrap()
        .contains(&report));
    write_artifact(
        "system_learning_evidence.json",
        &json!({"review":report,"changedReview":changed,"analysisRequest":request}),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reviewed_lessons_reach_next_main_epoch_and_workers_then_revoke() {
    let home = tempfile::tempdir().unwrap();
    let mock = Mock::new(findings().to_string());
    let (api, pool) = setup(home.path(), mock.clone()).await;
    fixture(&api, &pool).await;
    let report = review(&api).await;
    *mock.content.lock().unwrap() = "Verified completion.".into();
    let (before_id, before, _) = turn(&api, &pool).await;
    assert!(!before.to_string().contains(TOOL_LESSON));
    let mut lessons = Vec::new();
    for finding in report["findings"].as_array().unwrap().iter().take(2) {
        let body = json!({"reviewId":report["id"],"findingId":finding["id"],"instruction":finding["suggestion"]});
        let (status, lesson) = api
            .call(Method::POST, "/api/learning-lessons", Some(body.clone()))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{lesson}");
        assert_eq!(
            api.call(Method::POST, "/api/learning-lessons", Some(body))
                .await
                .0,
            StatusCode::CONFLICT
        );
        lessons.push(lesson);
    }
    tokio::time::sleep(std::time::Duration::from_millis(550)).await;
    let pending = api.get("/api/conversations/desktop").await;
    assert_eq!(pending["epochId"], before_id);
    assert_eq!(pending["pendingChanges"], true);
    rushdino_agent::conversation::ConversationManager::new(std::sync::Arc::new(pool.clone()))
        .reset_conversation("desktop")
        .await
        .unwrap();
    let (approved_id, approved, agents) = turn(&api, &pool).await;
    assert_ne!(approved_id, before_id);
    assert!(approved["learning"].as_str().unwrap().contains(TOOL_LESSON));
    assert!(approved["learning"].as_str().unwrap().contains(MAIN_LESSON));
    assert!(!agents.as_array().unwrap().is_empty());
    for agent in agents.as_array().unwrap() {
        assert!(agent["system_prompt"]
            .as_str()
            .unwrap()
            .contains(TOOL_LESSON));
        assert!(!agent["system_prompt"]
            .as_str()
            .unwrap()
            .contains(MAIN_LESSON));
    }
    let approved_request = mock.requests.lock().unwrap().last().unwrap().clone();
    assert!(approved_request.to_string().contains(TOOL_LESSON));
    for lesson in &lessons {
        let (status, revoked) = api
            .call(
                Method::DELETE,
                &format!("/api/learning-lessons/{}", lesson["id"].as_str().unwrap()),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{revoked}");
        assert_eq!(revoked["active"], false);
        assert!(revoked["revokedAt"].is_string());
    }
    tokio::time::sleep(std::time::Duration::from_millis(550)).await;
    let pending = api.get("/api/conversations/desktop").await;
    assert_eq!(pending["epochId"], approved_id);
    assert_eq!(pending["pendingChanges"], true);
    rushdino_agent::conversation::ConversationManager::new(std::sync::Arc::new(pool.clone()))
        .reset_conversation("desktop")
        .await
        .unwrap();
    let (revoked_id, revoked, revoked_agents) = turn(&api, &pool).await;
    assert_ne!(revoked_id, approved_id);
    assert!(!revoked.to_string().contains(TOOL_LESSON));
    assert!(!revoked_agents.to_string().contains(TOOL_LESSON));
    assert!(!mock
        .requests
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .to_string()
        .contains(TOOL_LESSON));
    let historic: String = sqlx::query_scalar("SELECT layers_json FROM prompt_epochs WHERE id=?")
        .bind(&approved_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(historic.contains(TOOL_LESSON));
    let actual: i64=sqlx::query_scalar("SELECT COUNT(*) FROM runtime_runs WHERE conversation_id='desktop' AND state='completed' AND id!='system-main'").fetch_one(&pool).await.unwrap();
    assert_eq!(actual, 3);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let flushed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM trace_spans WHERE conversation_id='desktop' AND parent_span_id IS NULL AND name='request' AND status='ok' AND epoch_id IS NOT NULL")
                .fetch_one(&pool).await.unwrap();
            if flushed >= 4 { break; }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }).await.expect("actual Main root traces flush");
    *mock.content.lock().unwrap() = findings().to_string();
    let after_actual_runs = review(&api).await;
    assert_eq!(
        after_actual_runs["analyzedEpisodes"], 5,
        "actual Main runs enter the global corpus: {after_actual_runs}"
    );

    let budget_findings = report["findings"].as_array().unwrap();
    let budget_request = |finding: &Value| json!({"reviewId":report["id"],"findingId":finding["id"],"instruction":"x".repeat(1501)});
    for finding in budget_findings.iter().take(2) {
        assert_eq!(
            api.call(
                Method::POST,
                "/api/learning-lessons",
                Some(budget_request(finding))
            )
            .await
            .0,
            StatusCode::CREATED
        );
    }
    let (left, right) = tokio::join!(
        api.call(
            Method::POST,
            "/api/learning-lessons",
            Some(budget_request(&budget_findings[2]))
        ),
        api.call(
            Method::POST,
            "/api/learning-lessons",
            Some(budget_request(&budget_findings[3]))
        )
    );
    assert!(
        (left.0 == StatusCode::CREATED && right.0 == StatusCode::CONFLICT)
            || (right.0 == StatusCode::CREATED && left.0 == StatusCode::CONFLICT),
        "budget race: {left:?} {right:?}"
    );
    let active_chars: i64 =
        sqlx::query_scalar("SELECT SUM(length(instruction)) FROM learning_lessons WHERE active=1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(active_chars, 4503);
    write_artifact(
        "system_learning.json",
        &json!({"review":report,"lessons":lessons,"approvedEpoch":approved,"approvedAgents":agents,"approvedRequest":approved_request,"beforeEpochId":before_id,"approvedEpochId":approved_id,"revokedEpochId":revoked_id,"revokedEpoch":revoked}),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lesson_admission_rejects_project_singleton_runtime_and_invalid_requests() {
    let home = tempfile::tempdir().unwrap();
    let mut content = findings();
    content["findings"].as_array_mut().unwrap().truncate(2);
    content["findings"][0]["evidence"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    content["findings"][1]["target"] = json!("runtime");
    let mock = Mock::new(content.to_string());
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let project = fixture(&api, &pool).await;
    let report = review(&api).await;
    for finding in report["findings"].as_array().unwrap() {
        let (status,body)=api.call(Method::POST,"/api/learning-lessons",Some(json!({"reviewId":report["id"],"findingId":finding["id"],"instruction":"Do not activate this."}))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    let project_report = api
        .post(
            &format!("/api/projects/{project}/learning-reviews"),
            json!({}),
        )
        .await;
    let (status,body)=api.call(Method::POST,"/api/learning-lessons",Some(json!({"reviewId":project_report["id"],"findingId":"any","instruction":"Do not share project facts."}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    for instruction in ["".to_owned(), "x".repeat(1601)] {
        assert_eq!(
            api.call(
                Method::POST,
                "/api/learning-lessons",
                Some(json!({"reviewId":report["id"],"findingId":"any","instruction":instruction}))
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        api.call(
            Method::POST,
            "/api/learning-lessons",
            Some(json!({"reviewId":"missing","findingId":"any","instruction":"Valid length"}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api.call(Method::DELETE, "/api/learning-lessons/missing", None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert!(api.get("/api/learning-lessons").await["items"]
        .as_array()
        .unwrap()
        .is_empty());
    sqlx::query("UPDATE trace_spans SET output_excerpt='changed evidence invalidates cache' WHERE span_id='tool-main'").execute(&pool).await.unwrap();
    api.post("/api/system/kill-switch", json!({"engaged":true}))
        .await;
    let calls = mock.requests.lock().unwrap().len();
    assert_eq!(
        api.call(Method::POST, "/api/learning-reviews", Some(json!({})))
            .await
            .0,
        StatusCode::LOCKED
    );
    assert_eq!(mock.requests.lock().unwrap().len(), calls);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tool_heavy_history_fits_request_budget_and_omitted_sources_cannot_be_cited() {
    let home = tempfile::tempdir().unwrap();
    let mock = Mock::new(json!({"findings":[{"category":"missing_guidance","target":"tool_usage","title":"Old excluded work","explanation":"Should not be accepted from outside the transmitted corpus","suggestion":"Check evidence","evidence":[{"sourceId":"run:load-00:output","quote":"OLDER_RUN_OUTPUT"},{"sourceId":"run:load-01:output","quote":"OLDER_RUN_OUTPUT"}]}]}).to_string());
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let (project, conversation) = project_conversation(&api, &pool, "Tool-heavy history").await;
    for index in 0..20 {
        let id = format!("load-{index:02}");
        seed_run(
            &pool,
            &project,
            &conversation,
            &id,
            &"i".repeat(2300),
            &format!("OLDER_RUN_OUTPUT {}", "o".repeat(2300)),
        )
        .await;
        for tool in 0..12 {
            sqlx::query("INSERT INTO trace_spans (span_id,trace_id,parent_span_id,kind,name,status,project_id,input_excerpt,output_excerpt,started_at,created_at) VALUES (?,?,?,'tool_call','read','ok',?,?,?,?,?)")
                .bind(format!("{id}-tool-{tool}" )).bind(format!("trace-{id}")).bind(format!("trace-{id}"))
                .bind(&project).bind("a".repeat(2000)).bind("b".repeat(2000))
                .bind(chrono::Utc::now().to_rfc3339()).bind(chrono::Utc::now().to_rfc3339()).execute(&pool).await.unwrap();
        }
    }
    let report = review(&api).await;
    let request = mock.requests.lock().unwrap()[0].clone();
    let corpus = request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "user")
        .unwrap()["content"]
        .as_str()
        .unwrap();
    assert!(
        corpus.len() <= 48_000,
        "aggregate learning request was {} bytes",
        corpus.len()
    );
    assert!(!corpus.contains("run:load-00:output"));
    assert_eq!(report["rejectedFindings"], 1);
    assert!(report["analyzedEpisodes"].as_u64().unwrap() >= 2);
    assert!(report["skippedEpisodes"].as_u64().unwrap() > 0);
    write_artifact(
        "system_learning_bounded.json",
        &json!({"review":report,"serializedCorpusBytes":corpus.len()}),
    );
}
