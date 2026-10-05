//! Promoting a winning Variant to the live configuration over the HTTP API,
//! through ADR 0004's risk tiers:
//! - a Variant no verdict names as winner is refused;
//! - a Variant that only switches skills and `USER.md` applies at once, links
//!   the Experiment, its results and the verdict, and changes the live prompt
//!   digest; a bound conversation keeps its Epoch until its next message,
//!   while a new one binds the promoted prompt;
//! - revert restores `config.toml` and `USER.md` byte for byte and the live
//!   digest; a revert over a file edited since is refused and writes nothing;
//! - a Variant that changes Main's prompt creates a pending approval and
//!   changes no file or digest until approved; a rejected one never applies.
//!
//! Writes every promotion and digest to
//! `$CARGO_TARGET_TMPDIR/variant_promotion.json`.
//!
//! Failure modes this guards:
//! - a judgement or no verdict at all is enough to promote;
//! - high-risk changes apply before approval, or rejection applies them;
//! - promotion disables the tools ADR 0007 blocks in Trials, or touches
//!   anything the Variant does not change;
//! - running conversations switch prompt mid-Epoch;
//! - revert leaves config or prompt bytes behind, or overwrites later edits.
use crate::experiment_trials::{profile, run_input, secret, send};

use std::path::Path;

use axum::{
    http::{Method, StatusCode},
    routing::post,
    Router,
};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};

use crate::support::{
    self,
    server::{open_db, write_artifact},
    signed::serve,
};

const MODEL: &str = "gpt-6-astra";
const PREFERENCES: &str = "# User\n\nPrefers terse answers with numbers first.\n";
const MAIN_PROMPT: &str = "You are RushDino Main, promoted from an Experiment.\n";

async fn completions() -> String {
    let chunk = json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}],
    });
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110},
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

async fn epoch_digest(pool: &sqlx::SqlitePool, epoch_id: &str) -> String {
    sqlx::query_scalar("SELECT digest FROM prompt_epochs WHERE id = ?")
        .bind(epoch_id)
        .fetch_one(pool)
        .await
        .expect("epoch digest")
}

/// A conversation bound to the live prompt by its first message.
async fn bound_conversation(app: &Router) -> String {
    let (status, created) = send(
        app,
        Method::POST,
        "/api/conversations",
        json!({"source":"mobile"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = created["id"].as_str().unwrap().to_owned();
    let (status, replied) = send(
        app,
        Method::POST,
        "/api/chat",
        json!({"conversation_id": id, "message": "hello"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replied}");
    id
}

async fn conversation(app: &Router, id: &str) -> Value {
    let (status, view) = send(
        app,
        Method::GET,
        &format!("/api/conversations/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    view
}

async fn create_variant(app: &Router, experiment: &str, name: &str, spec: Value) -> String {
    let (status, saved) = send(
        app,
        Method::POST,
        &format!("/api/experiments/{experiment}/variants"),
        json!({"name": name, "spec": spec}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    saved["variant"]["id"].as_str().unwrap().to_owned()
}

async fn promote(app: &Router, experiment: &str, variant: &str) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        &format!("/api/experiments/{experiment}/variants/{variant}/promote"),
        Value::Null,
    )
    .await
}

async fn act(app: &Router, promotion: &str, action: &str) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        &format!("/api/promotions/{promotion}/{action}"),
        Value::Null,
    )
    .await
}

async fn set_winner(app: &Router, experiment: &str, input: &str, trial: &str) {
    let (status, saved) = send(
        app,
        Method::PUT,
        &format!("/api/experiments/{experiment}/inputs/{input}/verdict"),
        json!({"winnerTrialId": trial}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
}

fn kinds(promotion: &Value) -> Vec<&str> {
    promotion["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["kind"].as_str().unwrap())
        .collect()
}

fn refusal_code(body: &Value) -> &str {
    body["code"]
        .as_str()
        .or_else(|| body["error"]["code"].as_str())
        .unwrap_or_default()
}

#[tokio::test]
async fn variant_promotion_through_risk_tiers() {
    let home = tempfile::tempdir().expect("temp home");
    let base = serve(Router::new().route("/v1/chat/completions", post(completions))).await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let config_path = home.path().join("config.toml");
    let mut config = AppConfig::load_from_path(&config_path).expect("default config");
    config.profiles = vec![profile("mock-a", MODEL, &base)];
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        "mock-a".to_owned(),
        MODEL.to_owned(),
    ));
    config.knowledge_graph.enabled = false;
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert("mock-a".to_owned(), secret());
    let app = support::build_test_app(home.path(), config, credentials).await;
    let pool = open_db(home.path()).await;
    let user_md = home.path().join("USER.md");
    let prompt_file = home.path().join("AGENTS.md");
    std::fs::remove_file(home.path().join("BOOTSTRAP.md")).expect("onboarding done");

    let running = bound_conversation(&app).await;
    let before_view = conversation(&app, &running).await;
    let epoch_zero = before_view["epochId"].as_str().unwrap().to_owned();
    assert_eq!(before_view["pendingChanges"], false, "{before_view}");
    let digest_zero = epoch_digest(&pool, &epoch_zero).await;

    let (_, experiment) = send(
        &app,
        Method::POST,
        "/api/experiments",
        json!({"name": "Promotion"}),
    )
    .await;
    let exp = experiment["id"].as_str().unwrap().to_owned();
    let low = create_variant(
        &app,
        &exp,
        "No skills, terse user",
        json!({"profileId": "mock-a", "skills": [], "prompt": {"userPreferences": PREFERENCES}}),
    )
    .await;
    let high = create_variant(
        &app,
        &exp,
        "New Main prompt",
        json!({"profileId": "mock-a", "prompt": {"agentPrompt": MAIN_PROMPT}}),
    )
    .await;
    let view = run_input(&app, &exp, json!({"input": "summarise", "repeats": 1})).await;
    let input = view["input"]["id"].as_str().unwrap().to_owned();
    let trial_of = |variant: &str| {
        view["trials"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["variantId"] == variant)
            .expect("trial of variant")["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    // No verdict yet: nothing may be promoted.
    let (status, refused) = promote(&app, &exp, &low).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refusal_code(&refused), "variant_not_winner", "{refused}");

    // Low tier: applies at once.
    set_winner(&app, &exp, &input, &trial_of(&low)).await;
    let config_before = read(&config_path).unwrap();
    let user_before = read(&user_md);
    let (status, applied) = promote(&app, &exp, &low).await;
    assert_eq!(status, StatusCode::CREATED, "{applied}");
    assert_eq!(applied["tier"], "low", "{applied}");
    assert_eq!(applied["status"], "applied", "{applied}");
    assert_eq!(kinds(&applied), ["skills", "userPreferences"], "{applied}");
    let skills = &applied["changes"][0];
    assert!(skills["enable"].as_array().unwrap().is_empty(), "{skills}");
    let disabled: Vec<String> = skills["disable"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect();
    assert!(
        disabled.contains(&"plan-orchestration".to_owned()),
        "{skills}"
    );
    assert_eq!(applied["experimentId"], exp.as_str());
    assert_eq!(applied["verdictInputIds"], json!([input]));
    assert_eq!(
        applied["resultsPath"],
        format!("/api/experiments/{exp}/results")
    );
    assert_eq!(applied["digestBefore"], digest_zero.as_str(), "{applied}");
    assert_eq!(applied["digestAfter"], applied["liveDigest"], "{applied}");
    assert_ne!(applied["digestAfter"], digest_zero.as_str(), "{applied}");
    assert_eq!(read(&user_md).as_deref(), Some(PREFERENCES));
    let promoted_config = AppConfig::load_from_path(&config_path).unwrap();
    assert_eq!(promoted_config.capabilities.disabled_skills, disabled);
    assert!(
        promoted_config.capabilities.disabled_tools.is_empty(),
        "tools blocked in Trials stay live"
    );
    assert_eq!(applied["files"].as_array().unwrap().len(), 2, "{applied}");

    // Epoch boundary: the running conversation keeps its Epoch; a new one binds the promotion.
    let pending = conversation(&app, &running).await;
    assert_eq!(pending["epochId"], epoch_zero.as_str(), "{pending}");
    assert_eq!(pending["pendingChanges"], true, "{pending}");
    let fresh = bound_conversation(&app).await;
    let fresh_epoch = conversation(&app, &fresh).await["epochId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        epoch_digest(&pool, &fresh_epoch).await,
        applied["digestAfter"].as_str().unwrap()
    );

    let promotion = applied["id"].as_str().unwrap().to_owned();
    let (status, changelog) = send(&app, Method::GET, "/api/promotions", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{changelog}");
    assert_eq!(changelog[0]["id"], promotion.as_str(), "{changelog}");

    // Revert restores the previous files and digest.
    let (status, reverted) = act(&app, &promotion, "revert").await;
    assert_eq!(status, StatusCode::OK, "{reverted}");
    assert_eq!(reverted["status"], "reverted", "{reverted}");
    assert_eq!(reverted["liveDigest"], digest_zero.as_str(), "{reverted}");
    assert_eq!(read(&config_path).as_deref(), Some(config_before.as_str()));
    assert_eq!(read(&user_md), user_before);
    let settled = conversation(&app, &running).await;
    assert_eq!(settled["epochId"], epoch_zero.as_str(), "{settled}");
    assert_eq!(settled["pendingChanges"], false, "{settled}");
    let (status, again) = act(&app, &promotion, "revert").await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");
    assert_eq!(refusal_code(&again), "promotion_not_applied", "{again}");

    // A revert over a file edited since is refused and writes nothing.
    let (status, second) = promote(&app, &exp, &low).await;
    assert_eq!(status, StatusCode::CREATED, "{second}");
    let second_id = second["id"].as_str().unwrap().to_owned();
    std::fs::write(&user_md, "# User\n\nEdited by the operator.\n").unwrap();
    let promoted_config_bytes = read(&config_path);
    let (status, conflict) = act(&app, &second_id, "revert").await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(
        refusal_code(&conflict),
        "promotion_revert_conflict",
        "{conflict}"
    );
    assert_eq!(read(&config_path), promoted_config_bytes);
    assert_eq!(
        read(&user_md).as_deref(),
        Some("# User\n\nEdited by the operator.\n")
    );
    std::fs::write(&user_md, PREFERENCES).unwrap();
    let (status, _) = act(&app, &second_id, "revert").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read(&config_path).as_deref(), Some(config_before.as_str()));

    // High tier: Main's prompt waits for approval.
    set_winner(&app, &exp, &input, &trial_of(&high)).await;
    let (status, refused_low) = promote(&app, &exp, &low).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused_low}");
    let (status, rejected) = promote(&app, &exp, &high).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{rejected}");
    assert_eq!(rejected["tier"], "high", "{rejected}");
    assert_eq!(rejected["status"], "pending", "{rejected}");
    assert_eq!(kinds(&rejected), ["agentPrompt"], "{rejected}");
    let prompt_before = read(&prompt_file);
    assert_ne!(prompt_before.as_deref(), Some(MAIN_PROMPT));
    assert_eq!(rejected["liveDigest"], digest_zero.as_str(), "{rejected}");
    let rejected_id = rejected["id"].as_str().unwrap().to_owned();
    let (status, rejected) = act(&app, &rejected_id, "reject").await;
    assert_eq!(status, StatusCode::OK, "{rejected}");
    assert_eq!(rejected["status"], "rejected", "{rejected}");
    let (status, late) = act(&app, &rejected_id, "approve").await;
    assert_eq!(status, StatusCode::CONFLICT, "{late}");
    assert_eq!(refusal_code(&late), "promotion_not_pending", "{late}");
    assert_eq!(read(&prompt_file), prompt_before);

    let (status, pending) = promote(&app, &exp, &high).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{pending}");
    let pending_id = pending["id"].as_str().unwrap().to_owned();
    assert!(pending["files"].as_array().unwrap().is_empty(), "{pending}");
    assert_eq!(read(&prompt_file), prompt_before);
    assert_eq!(read(&config_path).as_deref(), Some(config_before.as_str()));
    assert_eq!(pending["liveDigest"], digest_zero.as_str(), "{pending}");
    let unchanged = conversation(&app, &running).await;
    assert_eq!(unchanged["pendingChanges"], false, "{unchanged}");

    let (status, approved) = act(&app, &pending_id, "approve").await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "applied", "{approved}");
    assert_eq!(read(&prompt_file).as_deref(), Some(MAIN_PROMPT));
    assert_eq!(approved["digestBefore"], digest_zero.as_str(), "{approved}");
    assert_ne!(approved["liveDigest"], digest_zero.as_str(), "{approved}");
    assert_eq!(read(&config_path).as_deref(), Some(config_before.as_str()));
    let after_approval = conversation(&app, &running).await;
    assert_eq!(after_approval["epochId"], epoch_zero.as_str());
    assert_eq!(after_approval["pendingChanges"], true, "{after_approval}");

    let (_, changelog) = send(&app, Method::GET, "/api/promotions", Value::Null).await;
    write_artifact(
        "variant_promotion.json",
        &json!({
            "digestZero": digest_zero,
            "lowTier": applied,
            "reverted": reverted,
            "revertConflict": conflict,
            "rejected": rejected,
            "approved": approved,
            "changelog": changelog,
        }),
    );
}
