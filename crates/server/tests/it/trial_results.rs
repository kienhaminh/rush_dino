//! Trial results, operator verdicts and blind comparison over the HTTP API,
//! with two Variants on two mock models, a third mock model for the judge,
//! and a Git fixture Project:
//! - per Variant and per Trial, tokens, cache, cost, iterations, tool calls
//!   and failures match the mock usage exactly; each Trial reports its diff
//!   with files changed, lines added and removed, and the conflicts an apply
//!   would hit after the operator edits the Project;
//! - the operator's verdict (winner and 👎) round-trips, offers the winner's
//!   apply preview and Variant, and changes no file;
//! - a blind comparison sends the outputs shuffled, with no Variant name,
//!   model or id, to the one configured model no Variant uses; it is stored
//!   apart from the verdict and traced as `trial_judge`;
//! - with only the Variants' models configured, the judgement is flagged and
//!   the input still has no verdict;
//! - three repeats per Variant report mean and min/max per figure.
//!
//! Writes the results, verdict and judgements to
//! `$CARGO_TARGET_TMPDIR/trial_results.json`.
//!
//! Failure modes this guards:
//! - figures mix Trials of other Variants, inputs or the judge's own calls;
//! - line counts or conflict previews are missing or computed against the copy;
//! - a verdict with a winner applies the diff or promotes the Variant by itself;
//! - the judge sees Variant names, models or ids, or always the same order;
//! - the judge reuses a Variant's model while another model is configured,
//!   or reuses one silently when none is;
//! - a judgement records a winner, or its call is traced under another purpose;
//! - the spread averages over the wrong Trials.
use crate::{
    experiment_trials::{profile, run_input, secret, send, tool_call},
    support,
    trial_workspace::git,
};

use std::{
    collections::{BTreeMap, BTreeSet},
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

const MODEL_A: &str = "gpt-6-astra";
const MODEL_B: &str = "gpt-6-sol";
const MODEL_JUDGE: &str = "gpt-6-arbiter";
const NAME_A: &str = "Astra variant";
const NAME_B: &str = "Sol variant";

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
    judge_requests: Mutex<Vec<(String, String)>>,
    repeat_answers: Mutex<BTreeMap<String, i64>>,
}

type Shared = Arc<Mock>;

fn answer(model: &str) -> String {
    let name = if model == MODEL_A { NAME_A } else { NAME_B };
    format!("Answer from {model} ({name}): done")
}

async fn completions(State(mock): State<Shared>, Json(body): Json<Value>) -> String {
    let model = body["model"].as_str().unwrap_or_default().to_owned();
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let first_user = messages
        .iter()
        .find(|m| m["role"] == "user" && !support::is_runtime_context(m))
        .map(text_of)
        .unwrap_or_default();
    let after_tools = messages.last().is_some_and(|m| m["role"] == "tool");
    let (prompt, cached, mut completion) = usage(&model);

    let (calls, text) = if system.contains("You compare candidate answers") {
        mock.judge_requests
            .lock()
            .unwrap()
            .push((model.clone(), first_user));
        (
            vec![],
            r#"{"preferred": 1, "reason": "candidate 1 is clearer"}"#.to_owned(),
        )
    } else if !after_tools {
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

async fn create_variant(app: &Router, experiment: &str, name: &str, profile: &str) -> String {
    let (status, saved) = send(
        app,
        Method::POST,
        &format!("/api/experiments/{experiment}/variants"),
        json!({"name": name, "spec": {
            "profileId": profile,
            "model": crate::experiment_trials::variant_model(profile),
            "tools": ["write", "read"],
        }}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    saved["variant"]["id"].as_str().unwrap().to_owned()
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

fn variant_of<'a>(input: &'a Value, variant: &str) -> &'a Value {
    input["variants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["variantId"] == variant)
        .expect("variant results")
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

async fn judge(app: &Router, experiment: &str, input: &str) -> Value {
    let (status, judgement) = send(
        app,
        Method::POST,
        &format!("/api/experiments/{experiment}/inputs/{input}/judgements"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{judgement}");
    assert_eq!(judgement["status"], "completed", "{judgement}");
    judgement
}

/// The request text holds every output, in `order`, with nothing that names a Variant.
fn assert_blind(request: &str, judgement: &Value, forbidden: &[&str]) {
    for secret in forbidden {
        assert!(!request.contains(secret), "{secret} leaked: {request}");
    }
    let order = judgement["order"].as_array().unwrap();
    for index in 1..=order.len() {
        assert!(
            request.contains(&format!("Candidate {index}:")),
            "{request}"
        );
    }
    assert!(!request.contains(&format!("Candidate {}:", order.len() + 1)));
    assert_eq!(
        judgement["preferredTrialId"], order[0],
        "the judge's candidate 1 maps to the first Trial of the order"
    );
}

#[tokio::test]
async fn trial_results_verdicts_and_blind_comparison() {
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
    config.profiles = vec![
        profile("mock-a", &base),
        profile("mock-b", &base),
        profile("mock-judge", &base),
    ];
    config.chat_model_choice = Some(support::chat_on("mock-judge", MODEL_JUDGE));
    config.knowledge_graph.enabled = false;
    let mut credentials = CredentialsConfig::default();
    for id in ["mock-a", "mock-b", "mock-judge"] {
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
    let (_, experiment) = send(
        &app,
        Method::POST,
        "/api/experiments",
        json!({"name": "Results"}),
    )
    .await;
    let exp = experiment["id"].as_str().unwrap().to_owned();
    let a = create_variant(&app, &exp, NAME_A, "mock-a").await;
    let b = create_variant(&app, &exp, NAME_B, "mock-b").await;

    // One input against both Variants.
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
    assert!(single["verdict"].is_null());
    let (va, vb) = (variant_of(single, &a), variant_of(single, &b));
    let (trial_a, trial_b) = (&va["trials"][0], &vb["trials"][0]);
    assert_eq!(trial_a["status"], "completed", "{trial_a}");
    assert_eq!(trial_b["status"], "completed", "{trial_b}");
    assert_trial_figures(&pool, trial_a, MODEL_A).await;
    assert_trial_figures(&pool, trial_b, MODEL_B).await;
    for (summary, trial, model) in [
        (&all["variants"][0], trial_a, MODEL_A),
        (&all["variants"][1], trial_b, MODEL_B),
    ] {
        assert_eq!(summary["model"]["model"], model, "{summary}");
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

    // The operator's verdict: B wins, A gets a 👎.
    let verdict_uri = format!("/api/experiments/{exp}/inputs/{input}/verdict");
    let (status, refused) = send(
        &app,
        Method::PUT,
        &verdict_uri,
        json!({"winnerTrialId": trial_b["id"], "tie": true}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let (status, saved) = send(
        &app,
        Method::PUT,
        &verdict_uri,
        json!({
            "winnerTrialId": trial_b["id"],
            "rejectedTrialIds": [trial_a["id"]],
            "note": "B keeps the README",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["offer"]["trialId"], trial_b["id"]);
    assert_eq!(saved["offer"]["promoteVariantId"], b.as_str());
    assert_eq!(
        saved["offer"]["applyPreview"]["applied"],
        json!(["notes.md"])
    );
    assert!(
        !project.join("notes.md").exists(),
        "a verdict applied the diff"
    );
    let verdict = &input_results(&results(&app, &exp).await, &input)["verdict"].clone();
    assert_eq!(verdict, &saved["verdict"]);
    assert_eq!(verdict["winnerTrialId"], trial_b["id"]);
    assert_eq!(verdict["winnerVariantId"], b.as_str());
    assert_eq!(verdict["rejectedTrialIds"], json!([trial_a["id"]]));
    assert_eq!(verdict["tie"], false);
    assert_eq!(verdict["note"], "B keeps the README");
    artifact.insert("verdict".into(), saved.clone());

    // Blind comparison with a spare model configured.
    let mut forbidden = vec![MODEL_A, MODEL_B, NAME_A, NAME_B, a.as_str(), b.as_str()];
    let trial_ids = [
        trial_a["id"].as_str().unwrap().to_owned(),
        trial_b["id"].as_str().unwrap().to_owned(),
    ];
    forbidden.extend(trial_ids.iter().map(String::as_str));
    let mut orders = BTreeSet::new();
    let mut judgements = Vec::new();
    for _ in 0..12 {
        let judgement = judge(&app, &exp, &input).await;
        assert_eq!(judgement["model"], MODEL_JUDGE);
        assert!(judgement["flag"].is_null(), "{judgement}");
        let order: Vec<String> = serde_json::from_value(judgement["order"].clone()).unwrap();
        assert_eq!(
            order.iter().cloned().collect::<BTreeSet<_>>(),
            trial_ids.iter().cloned().collect::<BTreeSet<_>>()
        );
        let (model, request) = mock.judge_requests.lock().unwrap().last().cloned().unwrap();
        assert_eq!(model, MODEL_JUDGE);
        assert_eq!(request, judgement["request"]);
        assert_blind(&request, &judgement, &forbidden);
        assert!(request.contains("single: edit the project"));
        assert_eq!(
            request
                .matches("Answer from [redacted] ([redacted]): done")
                .count(),
            2
        );
        orders.insert(order);
        judgements.push(judgement);
        if orders.len() == 2 {
            break;
        }
    }
    assert_eq!(orders.len(), 2, "the judge always saw the same order");
    let judge_trace = judgements[0]["traceId"].as_str().unwrap().to_owned();
    let traced: Vec<(String, String)> = crate::support::eventually(
        || {
            sqlx::query_as(
                "SELECT json_extract(attributes_json, '$.purpose'), model FROM trace_spans \
                 WHERE trace_id = ? AND kind = 'llm_call'",
            )
            .bind(judge_trace.clone())
            .fetch_all(&pool)
        },
        |rows| rows.as_ref().is_ok_and(|rows| !rows.is_empty()),
    )
    .await
    .expect("judge call span");
    assert_eq!(
        traced,
        vec![("trial_judge".to_owned(), MODEL_JUDGE.to_owned())]
    );
    let after = results(&app, &exp).await;
    let single = input_results(&after, &input);
    assert_eq!(
        &single["verdict"], verdict,
        "a judgement changed the verdict"
    );
    assert_eq!(
        single["judgements"].as_array().unwrap().len(),
        judgements.len()
    );
    assert_eq!(
        variant_of(single, &b)["trials"][0]["figures"],
        trial_b["figures"],
        "the judge's calls leaked into Trial figures"
    );
    artifact.insert("judgements".into(), json!(judgements));

    // Three repeats per Variant, then a judge with only the Variants' models.
    let view = run_input(
        &app,
        &exp,
        json!({"input": "repeat: edit the project", "repeats": 3, "projectId": project_id}),
    )
    .await;
    let repeat = view["input"]["id"].as_str().unwrap().to_owned();
    let all = results(&app, &exp).await;
    let repeated = input_results(&all, &repeat);
    for (variant, model) in [(&a, MODEL_A), (&b, MODEL_B)] {
        let (prompt, cached, completion) = usage(model);
        let entry = variant_of(repeated, variant);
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
    let summary_a = all["variants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["variantId"] == a.as_str())
        .unwrap();
    assert_eq!(summary_a["trials"], 4);
    assert_eq!(summary_a["figures"]["calls"], 8);
    assert_eq!(
        summary_a["figures"]["tokens"]["prompt"],
        8 * usage(MODEL_A).0
    );

    let mut config = AppConfig::load_from_path(&config_path).expect("config");
    config.profiles.retain(|p| p.id != "mock-judge");
    config.chat_model_choice = Some(support::chat_on("mock-a", MODEL_A));
    config.save_to_path(&config_path).expect("save config");
    let flagged = judge(&app, &exp, &repeat).await;
    assert_eq!(flagged["model"], MODEL_A, "{flagged}");
    assert_eq!(flagged["flag"], "judge_shares_variant_model");
    assert_eq!(flagged["order"].as_array().unwrap().len(), 6);
    let request = flagged["request"].as_str().unwrap();
    assert_blind(
        request,
        &flagged,
        &[MODEL_A, MODEL_B, NAME_A, NAME_B, a.as_str(), b.as_str()],
    );
    let repeated = input_results(&results(&app, &exp).await, &repeat).clone();
    assert!(repeated["verdict"].is_null(), "{repeated}");
    assert_eq!(
        repeated["judgements"][0]["flag"],
        "judge_shares_variant_model"
    );
    artifact.insert("repeats".into(), repeated);
    artifact.insert("flaggedJudgement".into(), flagged);

    write_artifact("trial_results.json", &Value::Object(artifact));
}
