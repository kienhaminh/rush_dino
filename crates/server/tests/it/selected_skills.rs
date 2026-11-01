use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

const SKILL_NAME: &str = "selected-skill-contract";

fn skill_document(body: &str) -> String {
    format!("---\nname: {SKILL_NAME}\ndescription: A selected skill fixture.\n---\n\n{body}\n")
}

fn write_skill(home: &std::path::Path, body: &str) -> Vec<u8> {
    let path = home.join("skills").join(SKILL_NAME).join("SKILL.md");
    std::fs::create_dir_all(path.parent().unwrap()).expect("skill directory");
    let bytes = skill_document(body).into_bytes();
    std::fs::write(path, &bytes).expect("write skill");
    bytes
}

async fn wait_for_run(h: &ToolHarness, run_id: &str) -> Value {
    h.api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await
}

fn provider_request_for(h: &ToolHarness, user_text: &str) -> Value {
    h.requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages
                    .iter()
                    .any(|message| message["role"] == "user" && message["content"] == user_text)
            })
        })
        .cloned()
        .unwrap_or_else(|| panic!("no provider request for {user_text:?}"))
}

fn system_context(request: &Value) -> String {
    request["messages"]
        .as_array()
        .expect("provider messages")
        .iter()
        .filter(|message| message["role"] == "system" || message["role"] == "developer")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_run_uses_admission_snapshot_and_does_not_retain_it_for_next_turn() {
    let home = tempfile::tempdir().expect("disposable home");
    let original = write_skill(home.path(), "SELECTED_SKILL_VERSION_ONE");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let barrier = h
        .llm
        .pause_request_containing("hold main lane for skill snapshot");

    let blocker = h
        .api
        .post(
            "/api/runs",
            json!({"conversationId":"desktop", "message":"hold main lane for skill snapshot"}),
        )
        .await;
    let blocker_id = blocker["id"].as_str().expect("blocker run id");
    tokio::time::timeout(Duration::from_secs(10), barrier.wait_for_request())
        .await
        .expect("first Main request reaches the provider barrier");

    let selected_text = "use the selected skill after the queue clears";
    let (status, selected) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "conversationId":"desktop",
                "message":selected_text,
                "skillNames":[SKILL_NAME, SKILL_NAME]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{selected}");
    let selected_id = selected["id"].as_str().expect("selected run id");
    assert_eq!(selected["selectedSkills"].as_array().unwrap().len(), 1);
    let original_hash = rushdino_common::digest::sha256_hex(&original);
    assert_eq!(selected["selectedSkills"][0]["hash"], original_hash);

    let replacement = write_skill(home.path(), "SELECTED_SKILL_VERSION_TWO");
    barrier.release();
    let blocker_done = wait_for_run(&h, blocker_id).await;
    let selected_done = wait_for_run(&h, selected_id).await;
    assert_eq!(blocker_done["state"], "completed", "{blocker_done}");
    assert_eq!(selected_done["state"], "completed", "{selected_done}");

    let selected_request = provider_request_for(&h, selected_text);
    let selected_prompt = system_context(&selected_request);
    assert!(selected_prompt.contains("SELECTED_SKILL_VERSION_ONE"));
    assert!(!selected_prompt.contains("SELECTED_SKILL_VERSION_TWO"));
    assert!(selected_prompt.contains(&original_hash));

    let saved: String =
        sqlx::query_scalar("SELECT selected_skills_json FROM runtime_runs WHERE id=?")
            .bind(selected_id)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("run snapshot persisted");
    assert!(saved.contains("SELECTED_SKILL_VERSION_ONE"));
    assert!(!saved.contains("SELECTED_SKILL_VERSION_TWO"));
    assert_ne!(
        rushdino_common::digest::sha256_hex(&replacement),
        original_hash
    );

    let plain_text = "continue without a selected skill";
    let plain = h
        .api
        .post(
            "/api/runs",
            json!({"conversationId":"desktop", "message":plain_text}),
        )
        .await;
    let plain_id = plain["id"].as_str().expect("plain run id");
    let plain_done = wait_for_run(&h, plain_id).await;
    assert_eq!(plain_done["state"], "completed", "{plain_done}");
    let plain_prompt = system_context(&provider_request_for(&h, plain_text));
    assert!(!plain_prompt.contains("SELECTED_SKILL_VERSION_ONE"));
    assert!(!plain_prompt.contains("SELECTED_SKILL_VERSION_TWO"));

    write_artifact(
        "selected_skills_main_queue.json",
        &json!({
            "blocker": blocker_done,
            "selectedRun": selected_done,
            "selectedPrompt": selected_prompt,
            "persistedSnapshot": saved,
            "plainPrompt": plain_prompt
        }),
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_queue_executes_the_persisted_skill_version() {
    let home = tempfile::tempdir().expect("disposable home");
    let original = write_skill(home.path(), "PROJECT_SKILL_VERSION_ONE");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (project_id, _) = h.create_project("Selected skill queue").await;
    let blocker_text = "hold project lane for skill snapshot";
    let barrier = h.llm.pause_request_containing(blocker_text);

    let blocker = h
        .api
        .post(
            "/api/runs",
            json!({
                "conversationId":"desktop",
                "projectId":project_id,
                "message":blocker_text
            }),
        )
        .await;
    let blocker_id = blocker["id"].as_str().expect("Project blocker run id");
    tokio::time::timeout(Duration::from_secs(10), barrier.wait_for_request())
        .await
        .expect("Project Main reaches the provider barrier");

    let selected_text = "run the queued Project task with its captured skill";
    let (status, selected) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "conversationId":"desktop",
                "projectId":project_id,
                "message":selected_text,
                "skillNames":[SKILL_NAME]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{selected}");
    let selected_id = selected["id"].as_str().expect("selected Project run id");
    let original_hash = rushdino_common::digest::sha256_hex(&original);
    assert_eq!(selected["selectedSkills"][0]["hash"], original_hash);

    write_skill(home.path(), "PROJECT_SKILL_VERSION_TWO");
    let stored: String =
        sqlx::query_scalar("SELECT selected_skills_json FROM runtime_runs WHERE id=?")
            .bind(selected_id)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("Project run snapshot persisted before dispatch");
    assert!(stored.contains("PROJECT_SKILL_VERSION_ONE"));
    assert!(!stored.contains("PROJECT_SKILL_VERSION_TWO"));

    barrier.release();
    let blocker_done = wait_for_run(&h, blocker_id).await;
    let selected_done = wait_for_run(&h, selected_id).await;
    assert_eq!(blocker_done["state"], "completed", "{blocker_done}");
    assert_eq!(selected_done["state"], "completed", "{selected_done}");
    let selected_prompt = system_context(&provider_request_for(&h, selected_text));
    assert!(selected_prompt.contains("PROJECT_SKILL_VERSION_ONE"));
    assert!(!selected_prompt.contains("PROJECT_SKILL_VERSION_TWO"));
    assert!(selected_prompt.contains(&original_hash));
    assert_eq!(
        selected_done["selectedSkills"][0]["hash"], original_hash,
        "run provenance remains visible after completion"
    );

    write_artifact(
        "selected_skills_project_queue.json",
        &json!({
            "blocker": blocker_done,
            "selectedRun": selected_done,
            "selectedPrompt": selected_prompt,
            "persistedSnapshot": stored
        }),
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn selected_skill_admission_rejects_missing_disabled_and_too_many_skills() {
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |config| {
        config.capabilities.disabled_skills = vec!["disabled-fixture".into()];
    })
    .await;
    write_skill(home.path(), "AVAILABLE_SKILL");
    let disabled_path = home
        .path()
        .join("skills")
        .join("disabled-fixture")
        .join("SKILL.md");
    std::fs::create_dir_all(disabled_path.parent().unwrap()).expect("disabled skill directory");
    std::fs::write(
        disabled_path,
        "---\nname: disabled-fixture\ndescription: Disabled\n---\n\nDISABLED_BODY\n",
    )
    .expect("write disabled skill");

    let catalog = h.api.get("/api/skill-catalog").await;
    let items = catalog["items"].as_array().expect("selectable skills");
    assert!(items.iter().any(|item| item["name"] == SKILL_NAME));
    assert!(!items.iter().any(|item| item["name"] == "disabled-fixture"));
    assert!(items
        .iter()
        .all(|item| { item.get("instructions").is_none() && item.get("evals").is_none() }));

    // Discovery must not reserve a formerly valid skill name.
    h.api.post("/api/skills", json!({
        "name": "catalog", "description": "A valid user skill", "instructions": "Keep the skill namespace open."
    })).await;
    let (status, _) = h
        .api
        .call(Method::DELETE, "/api/skills/catalog", None)
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "catalog remains a deletable skill name"
    );

    for (names, expected) in [
        (vec!["does-not-exist".to_owned()], "not found"),
        (vec!["disabled-fixture".to_owned()], "disabled"),
        (
            (0..9).map(|index| format!("missing-{index}")).collect(),
            "At most 8",
        ),
    ] {
        let (status, response) = h
            .api
            .call(
                Method::POST,
                "/api/runs",
                Some(json!({"conversationId":"desktop", "message":"must fail admission", "skillNames":names})),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
        assert!(
            response["error"].as_str().unwrap().contains(expected),
            "{response}"
        );
    }
    let run_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_runs")
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("count run records");
    assert_eq!(
        run_count, 0,
        "invalid selections are rejected before admission"
    );

    write_artifact(
        "selected_skills_admission.json",
        &json!({"catalog": catalog, "rejections": ["missing skill", "disabled skill", "more than eight distinct skills"], "runCount": run_count}),
    );
    h.stop().await;
}
