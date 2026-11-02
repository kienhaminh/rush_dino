//! Trial results over the HTTP API, with two mock models on two profiles and a Git
//! fixture Project:
//! - per model and per Trial, tokens, cache, cost, iterations, tool calls and
//!   failures match the mock usage exactly, the models listed in the Experiment's
//!   order; each Trial reports its diff with files changed, lines added and
//!   removed, and the conflicts an apply would hit after the operator edits the
//!   Project;
//! - reading results changes no file;
//! - three repeats per model report mean and min/max per figure.
//!
//! Writes the results to `$CARGO_TARGET_TMPDIR/trial_results.json`.
//!
//! Failure modes this guards:
//! - figures mix Trials of other models or inputs;
//! - line counts or conflict previews are missing or computed against the copy;
//! - the spread averages over the wrong Trials.
use crate::{
    experiment_trials::{create_experiment, profile, run_input, secret, send, tool_call},
    support,
    trial_workspace::git,
};

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use axum::{
    extract::State,
    http::{Method, StatusCode},
    routing::post,
    Json, Router,
};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use support::{
    server::{open_db, write_artifact},
    signed::serve,
    text_of,
};

const MODEL_A: &str = "gpt-4.1";
const MODEL_B: &str = "gpt-4.1-mini";

/// (prompt, cached, completion) per call of `model`; answers in the repeat
/// phase add 10 completion tokens per earlier answer of the same model.
fn usage(model: &str) -> (i64, i64, i64) {
    match model {
        MODEL_A => (1000, 400, 100),
        MODEL_B => (2000, 0, 50),
        _ => (300, 0, 20),
    }
}

#[derive(Default)]
struct Mock {
    repeat_answers: Mutex<BTreeMap<String, i64>>,
}

type Shared = Arc<Mock>;

fn answer(model: &str) -> String {
    format!("Answer from {model}: done")
}

async fn completions(State(mock): State<Shared>, Json(body): Json<Value>) -> String {
    let model = body["model"].as_str().unwrap_or_default().to_owned();
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let first_user = messages
        .iter()
        .find(|m| m["role"] == "user" && !support::is_runtime_context(m))
        .map(text_of)
        .unwrap_or_default();
    let after_tools = messages.last().is_some_and(|m| m["role"] == "tool");
    let (prompt, cached, mut completion) = usage(&model);

    let (calls, text) = if !after_tools {
        let calls = if model == MODEL_A {
            // `write` overwrites only a file the Trial has read.
            vec![
                tool_call("read", json!({"path": "README.md"})),
                tool_call(
                    "write",
                    json!({"path": "README.md", "content": "line1\nLINE2\nline3\n"}),
                ),
            ]
        } else {
            vec![tool_call(
                "write",
                json!({"path": "notes.md", "content": "a\nb\nc\n"}),
            )]
        };
        (calls, String::new())
    } else {
        if first_user.starts_with("repeat") {
            let mut answers = mock.repeat_answers.lock().unwrap();
            let seen = answers.entry(model.clone()).or_default();
            completion += 10 * *seen;
            *seen += 1;
        }
        (vec![], answer(&model))
    };
    sse(calls, &text, prompt, cached, completion)
}

pub(crate) fn sse(
    calls: Vec<Value>,
    text: &str,
    prompt: i64,
    cached: i64,
    completion: i64,
) -> String {
    let delta = if calls.is_empty() {
        json!({"content": text})
    } else {
        let indexed: Vec<Value> = calls
            .into_iter()
            .enumerate()
            .map(|(index, mut call)| {
                call["index"] = index.into();
                call
            })
            .collect();
        json!({"tool_calls": indexed})
    };
    let finish = if delta.get("tool_calls").is_some() {
        "tool_calls"
    } else {
        "stop"
    };
    let chunk = json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
    });
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {
            "prompt_tokens": prompt,
            "completion_tokens": completion,
            "total_tokens": prompt + completion,
            "prompt_tokens_details": {"cached_tokens": cached},
        },
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn results(app: &Router, experiment: &str) -> Value {
    let (status, results) = send(
        app,
        Method::GET,
        &format!("/api/experiments/{experiment}/results"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{results}");
    results
}

fn input_results<'a>(results: &'a Value, input: &str) -> &'a Value {
    results["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["input"]["id"] == input)
        .expect("input results")
}

fn model_of<'a>(input: &'a Value, model: &str) -> &'a Value {
    input["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["model"] == model)
        .expect("model results")
}

async fn cost_of(pool: &sqlx::SqlitePool, conversation: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(cost_micro_usd), 0) FROM trace_spans WHERE kind = 'llm_call' AND conversation_id = ?",
    )
    .bind(conversation)
    .fetch_one(pool)
    .await
    .expect("span cost")
}

/// Figures of one Trial of `model`: one response of tool calls (A reads before
/// it overwrites; B creates a file), then the answer.
async fn assert_trial_figures(pool: &sqlx::SqlitePool, trial: &Value, model: &str) {
    let (prompt, cached, completion) = usage(model);
    let figures = &trial["figures"];
    assert_eq!(figures["calls"], 2, "{trial}");
    let tool_calls = if model == MODEL_A { 2 } else { 1 };
    assert_eq!(figures["toolCalls"], tool_calls, "{trial}");
    assert_eq!(figures["failures"], 0, "{trial}");
    assert_eq!(figures["turns"], 1, "{trial}");
    assert_eq!(figures["tokens"]["prompt"], 2 * prompt, "{trial}");
    assert_eq!(figures["tokens"]["cacheRead"], 2 * cached, "{trial}");
    assert_eq!(figures["tokens"]["completion"], 2 * completion, "{trial}");
    let cost = cost_of(pool, trial["conversationId"].as_str().unwrap()).await;
    assert_eq!(figures["costMicroUsd"], cost, "{trial}");
    assert!(figures["latencyP50Ms"].is_number(), "{trial}");
    assert!(figures["meanPromptBreakdown"]
        .as_object()
        .is_some_and(|parts| !parts.is_empty()));
}

#[tokio::test]
async fn trial_results_compare_models_side_by_side() {
    let home = tempfile::tempdir().expect("temp home");
    let project_dir = tempfile::tempdir().expect("project dir");
    let project = project_dir.path();
    std::fs::write(project.join("README.md"), "line1\nline2\n").expect("seed project");
    git(project, &["init", "-q"]);
    git(project, &["add", "-A"]);
    git(project, &["commit", "-qm", "base"]);

    let mock: Shared = Arc::default();
    let base = serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .with_state(mock.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let config_path = home.path().join("config.toml");
    let mut config = AppConfig::load_from_path(&config_path).expect("default config");
    config.profiles = vec![profile("mock-a", &base), profile("mock-b", &base)];
    config.chat_model_choice = Some(support::chat_on("mock-a", MODEL_A));
    config.knowledge_graph.enabled = false;
    let mut credentials = CredentialsConfig::default();
    for id in ["mock-a", "mock-b"] {
        credentials.profiles.insert(id.to_owned(), secret());
    }
    let app = support::build_test_app(home.path(), config, credentials).await;
    let pool = open_db(home.path()).await;
    let mut artifact = serde_json::Map::new();

    let (status, created) = send(
        &app,
        Method::POST,
        "/api/projects",
        json!({"name": "Results fixture", "path": project.display().to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let project_id = created["id"].as_str().unwrap().to_owned();
    let exp = create_experiment(&app, "Results", &["mock-b", "mock-a"]).await;

    // One input with both models.
    let view = run_input(
        &app,
        &exp,
        json!({"input": "single: edit the project", "repeats": 1, "projectId": project_id}),
    )
    .await;
    let input = view["input"]["id"].as_str().unwrap().to_owned();
    std::fs::write(project.join("README.md"), "line1\noperator\n").expect("operator edit");

    let all = results(&app, &exp).await;
    let single = input_results(&all, &input);
    assert_eq!(single["models"][0]["model"], MODEL_B, "{single}");
    assert_eq!(single["models"][1]["model"], MODEL_A, "{single}");
    let (va, vb) = (model_of(single, MODEL_A), model_of(single, MODEL_B));
    let (trial_a, trial_b) = (&va["trials"][0], &vb["trials"][0]);
    assert_eq!(trial_a["status"], "completed", "{trial_a}");
    assert_eq!(trial_b["status"], "completed", "{trial_b}");
    assert_trial_figures(&pool, trial_a, MODEL_A).await;
    assert_trial_figures(&pool, trial_b, MODEL_B).await;
    for (summary, trial, model) in [
        (&all["models"][0], trial_b, MODEL_B),
        (&all["models"][1], trial_a, MODEL_A),
    ] {
        assert_eq!(summary["model"], model, "{summary}");
        assert_eq!(summary["trials"], 1);
        assert_eq!(summary["figures"], trial["figures"], "{summary}");
    }

    let diff_a = &trial_a["diff"];
    assert_eq!(diff_a["filesChanged"], 1, "{diff_a}");
    assert_eq!(diff_a["files"][0]["path"], "README.md");
    assert_eq!(diff_a["linesAdded"], 2, "{diff_a}");
    assert_eq!(diff_a["linesRemoved"], 1, "{diff_a}");
    assert_eq!(diff_a["applyPreview"]["conflicts"], json!(["README.md"]));
    let diff_b = &trial_b["diff"];
    assert_eq!(diff_b["files"][0]["path"], "notes.md");
    assert_eq!(diff_b["files"][0]["kind"], "added");
    assert_eq!(diff_b["linesAdded"], 3, "{diff_b}");
    assert_eq!(diff_b["linesRemoved"], 0, "{diff_b}");
    assert_eq!(diff_b["applyPreview"]["applied"], json!(["notes.md"]));
    assert_eq!(diff_b["applyPreview"]["conflicts"], json!([]));
    artifact.insert("single".into(), all.clone());

    assert!(
        !project.join("notes.md").exists(),
        "reading results applied a diff"
    );

    // Three repeats per model.
    let view = run_input(
        &app,
        &exp,
        json!({"input": "repeat: edit the project", "repeats": 3, "projectId": project_id}),
    )
    .await;
    let repeat = view["input"]["id"].as_str().unwrap().to_owned();
    let all = results(&app, &exp).await;
    let repeated = input_results(&all, &repeat);
    for model in [MODEL_A, MODEL_B] {
        let (prompt, cached, completion) = usage(model);
        let entry = model_of(repeated, model);
        assert_eq!(entry["statusCounts"], json!({"completed": 3}), "{entry}");
        let spread = &entry["spread"];
        let exact = |figure: &str, value: i64| {
            let s = &spread[figure];
            assert_eq!(s["n"], 3, "{figure}: {s}");
            for key in ["mean", "min", "max"] {
                assert_eq!(s[key], value as f64, "{figure}.{key}: {s}");
            }
            assert_eq!(s["stddev"], 0.0, "{figure}: {s}");
        };
        exact("promptTokens", 2 * prompt);
        exact("cacheReadTokens", 2 * cached);
        exact("llmCalls", 2);
        exact("toolCalls", if model == MODEL_A { 2 } else { 1 });
        exact("failures", 0);
        exact("filesChanged", 1);
        let completions = &spread["completionTokens"];
        assert_eq!(
            completions["mean"],
            (2 * completion + 10) as f64,
            "{completions}"
        );
        assert_eq!(completions["min"], (2 * completion) as f64, "{completions}");
        assert_eq!(
            completions["max"],
            (2 * completion + 20) as f64,
            "{completions}"
        );
        let costs: Vec<i64> = futures::future::join_all(
            entry["trials"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| cost_of(&pool, t["conversationId"].as_str().unwrap())),
        )
        .await;
        let cost = &spread["costMicroUsd"];
        let mean = costs.iter().sum::<i64>() as f64 / 3.0;
        assert!(
            (cost["mean"].as_f64().unwrap() - mean).abs() < 1e-6,
            "{cost}"
        );
        assert_eq!(cost["min"], *costs.iter().min().unwrap() as f64);
        assert_eq!(cost["max"], *costs.iter().max().unwrap() as f64);
        assert!(spread["latencyP50Ms"]["n"] == 3 && spread["durationMs"]["n"] == 3);
    }
    let summary_a = all["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["model"] == MODEL_A)
        .unwrap();
    assert_eq!(summary_a["trials"], 4);
    assert_eq!(summary_a["figures"]["calls"], 8);
    assert_eq!(
        summary_a["figures"]["tokens"]["prompt"],
        8 * usage(MODEL_A).0
    );

    // A later harness must not be presented as part of the same evidence cohort.
    let changed = &model_of(repeated, MODEL_A)["trials"][0];
    let epoch = changed["epochId"].as_str().unwrap();
    sqlx::query("INSERT INTO prompt_epochs (id,digest,layers_json,agents_json,tool_digest,created_at) SELECT 'later-epoch','later-digest',layers_json,agents_json,tool_digest,created_at FROM prompt_epochs WHERE id = ?")
        .bind(epoch).execute(&pool).await.unwrap();
    sqlx::query("UPDATE trials SET epoch_id='later-epoch', status='failed' WHERE id=?")
        .bind(changed["id"].as_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let mixed = results(&app, &exp).await;
    assert_eq!(mixed["mixedEpochs"], true, "{mixed}");
    assert_eq!(
        input_results(&mixed, &repeat)["mixedEpochs"],
        true,
        "{mixed}"
    );
    assert_eq!(
        model_of(input_results(&mixed, &repeat), MODEL_B)["mixedEpochs"],
        false
    );
    let input_model = model_of(input_results(&mixed, &repeat), MODEL_A);
    let model = mixed["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["model"] == MODEL_A)
        .unwrap();
    let original = input_model["epochCohorts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["epochId"] == epoch)
        .unwrap();
    assert_eq!(
        original["statusCounts"],
        json!({"completed": 2}),
        "{original}"
    );
    assert_eq!(original["spread"]["costMicroUsd"]["n"], 2, "{original}");
    for entry in [input_model, model] {
        assert_eq!(entry["mixedEpochs"], true, "{entry}");
        let later = entry["epochCohorts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["epochId"] == "later-epoch")
            .unwrap();
        assert_eq!(later["trials"], 1, "{later}");
        assert_eq!(later["statusCounts"], json!({"failed": 1}), "{later}");
        assert_eq!(
            later["figures"]["costMicroUsd"], changed["figures"]["costMicroUsd"],
            "{later}"
        );
        assert!(later["spread"].as_object().unwrap().is_empty(), "{later}");
    }

    artifact.insert("repeats".into(), repeated.clone());

    write_artifact("trial_results.json", &Value::Object(artifact));
}
