//! Epoch history and diffs through `/api/epochs`.
//!
//! Against a mock OpenAI-compatible endpoint, a conversation runs a turn,
//! the operator lengthens a skill's description and applies changes, and a
//! second turn runs:
//! - the conversation's Epoch list returns both Epochs in bound order;
//! - their diff names the edited skill with a positive token delta, shows the
//!   new index line under L2, a positive static token delta, no tool digest
//!   change, and the measured per-call and per-turn delta of both Epochs;
//! - a diff of an Epoch with itself is empty.
//!
//! Failure modes this guards:
//! - a rebind to the same Epoch listed twice, or history lost on rebind;
//! - an edited skill reported as removed and added instead of changed;
//! - measured figures shown when one side served no calls;
//! - an unknown Epoch answering with an empty diff instead of 404.
//! - viewing saved changes applies them or creates extra history entries.
//!
//! Writes `epoch_diff.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;
use crate::support::{
    server::{open_db, wait_until, write_artifact},
    signed::{serve, Signed},
};

use std::path::Path;

use axum::{routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

const SKILL: &str = "diff-probe";
const SHORT: &str = "Probe skill";
const LONG: &str = "Probe skill whose description grew to explain every step it covers in detail";

fn estimated_prompt_tokens(body: &Value) -> u64 {
    (body.to_string().chars().count() as u64 / 4).max(1)
}

async fn mock_completions(Json(body): Json<Value>) -> String {
    let prompt = estimated_prompt_tokens(&body);
    let delta =
        json!({"choices": [{"index": 0, "delta": {"content": "Done."}, "finish_reason": "stop"}]});
    let usage = json!({
        "choices": [],
        "usage": {"prompt_tokens": prompt, "completion_tokens": 5, "total_tokens": prompt + 5},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn start(home: &Path) -> Signed {
    let mock = serve(Router::new().route("/v1/chat/completions", post(mock_completions))).await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.profiles = vec![ProviderProfile {
        id: "mock".to_owned(),
        name: "mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: "gpt-4.1-mini".to_owned(),
        base_url: Some(format!("{mock}/v1")),
    }];
    config.default_profile_id = Some("mock".to_owned());
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    Signed::new(serve(app).await, "unused")
}

async fn chat_calls(pool: &sqlx::SqlitePool, epoch: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM trace_spans WHERE kind = 'llm_call' AND epoch_id = ?1 \
         AND json_extract(attributes_json, '$.purpose') = 'chat'",
    )
    .bind(epoch)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn upsert_skill(api: &Signed, description: &str) {
    api.post(
        "/api/skills",
        json!({"name": SKILL, "description": description, "instructions": "Probe."}),
    )
    .await;
}

#[tokio::test]
async fn editing_a_skill_and_applying_changes_diffs_that_skill_with_its_token_delta() {
    let home = tempfile::tempdir().expect("temp home");
    let api = start(home.path()).await;
    let pool = open_db(home.path()).await;

    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "Say hello.").await;
    let first = api.get("/api/conversations/desktop").await["epochId"]
        .as_str()
        .expect("first epoch")
        .to_owned();
    let unchanged = api
        .post("/api/conversations/desktop/epoch/refresh", json!({}))
        .await;
    assert_eq!(unchanged["epochId"], first.as_str(), "{unchanged}");

    upsert_skill(&api, LONG).await;
    let saved_changes = api.get("/api/conversations/desktop/epoch/diff").await;
    assert_eq!(saved_changes["empty"], false, "{saved_changes}");
    assert_eq!(saved_changes["skills"]["changed"][0]["name"], SKILL);
    let still_bound = api.get("/api/conversations/desktop").await;
    assert_eq!(still_bound["epochId"], first.as_str(), "{still_bound}");
    assert_eq!(still_bound["pendingChanges"], true, "{still_bound}");
    let before_history = api.get("/api/epochs?conversationId=desktop").await;
    assert_eq!(before_history["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        api.get("/api/conversations/desktop/epoch/diff").await,
        saved_changes,
    );
    assert_eq!(
        api.get("/api/epochs?conversationId=desktop").await,
        before_history,
    );
    let refresh = api
        .post("/api/conversations/desktop/epoch/refresh", json!({}))
        .await;
    let second = refresh["epochId"]
        .as_str()
        .expect("second epoch")
        .to_owned();
    assert_ne!(first, second);
    assert_eq!(
        api.get("/api/conversations/desktop/epoch/diff").await["empty"],
        true,
    );
    api.turn("desktop", "Say hello again.").await;
    for epoch in [&first, &second] {
        wait_until("a chat call in each epoch", || async {
            (chat_calls(&pool, epoch).await > 0).then_some(())
        })
        .await;
    }

    let history = api.get("/api/epochs?conversationId=desktop").await;
    let items = history["items"].as_array().expect("epoch items");
    let ids: Vec<&str> = items
        .iter()
        .map(|i| i["epochId"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![first.as_str(), second.as_str()], "{history}");
    assert!(items[0]["boundAt"].as_str() < items[1]["boundAt"].as_str());
    assert!(items[1]["staticTokens"].as_i64() > items[0]["staticTokens"].as_i64());

    let diff = api.get(&format!("/api/epochs/{first}/diff/{second}")).await;
    assert_eq!(diff["empty"], false);
    let changed = diff["skills"]["changed"]
        .as_array()
        .expect("changed skills");
    assert_eq!(changed.len(), 1, "{diff}");
    assert_eq!(changed[0]["name"], SKILL);
    assert!(changed[0]["delta"].as_i64().unwrap() > 0, "{diff}");
    assert_eq!(diff["skills"]["added"], json!([]));
    assert_eq!(diff["skills"]["removed"], json!([]));
    assert!(
        diff["staticTokens"]["delta"].as_i64().unwrap() > 0,
        "{diff}"
    );
    let l2 = diff["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["layer"] == "l2Slow")
        .expect("l2 layer");
    assert_eq!(l2["changed"], true);
    assert_eq!(l2["addedLines"], json!([format!("- {SKILL}: {LONG}")]));
    assert_eq!(l2["removedLines"], json!([format!("- {SKILL}: {SHORT}")]));
    assert_eq!(diff["toolDigestChanged"], false);
    assert_eq!(diff["agents"]["changed"], json!([]));
    let measured = &diff["measured"];
    assert!(measured["a"]["calls"].as_i64().unwrap() > 0, "{diff}");
    assert!(measured["b"]["calls"].as_i64().unwrap() > 0, "{diff}");
    assert!(measured["promptTokensPerCall"]["delta"].is_number());
    assert!(measured["delta"]["tokensPerTurn"]["prompt"].is_number());

    let same = api
        .get(&format!("/api/epochs/{second}/diff/{second}"))
        .await;
    assert_eq!(same["empty"], true, "{same}");
    assert_eq!(same["staticTokens"]["delta"], 0);
    for section in ["skills", "agents"] {
        for list in ["added", "removed", "changed"] {
            assert_eq!(same[section][list], json!([]), "{section}.{list}");
        }
    }
    for layer in same["layers"].as_array().unwrap() {
        assert_eq!(layer["changed"], false);
        assert_eq!(layer["addedLines"], json!([]));
        assert_eq!(layer["removedLines"], json!([]));
    }
    assert_eq!(same["measured"]["delta"]["tokensPerTurn"]["prompt"], 0.0);

    let (status, _) = api
        .call(
            reqwest::Method::GET,
            &format!("/api/epochs/{first}/diff/epoch_missing"),
            None,
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::NOT_FOUND);
    let (status, _) = api.call(reqwest::Method::GET, "/api/epochs", None).await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);

    write_artifact(
        "epoch_diff.json",
        &json!({"savedChanges": saved_changes, "beforeHistory": before_history, "history": history, "diff": diff, "self": same}),
    );
}
