//! Applying pending prompt changes through `POST /api/conversations/:id/refresh-prompt`
//! rebinds the Epoch without clearing stored messages, under the conversation lane lock.
//!
//! Writes artifacts to `$CARGO_TARGET_TMPDIR/refresh_prompt.json` and
//! `refresh_prompt_guards.json`.
use crate::support;
use crate::support::{
    server::{open_db, write_artifact},
    signed::{serve, Signed},
};

use std::path::Path;

use axum::{routing::post, Json, Router};
use reqwest::StatusCode;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

const SKILL: &str = "refresh-probe";
const SHORT: &str = "Refresh probe";
const LONG: &str = "Refresh probe whose description grew to signal a pending prompt change";
const SECRET: &str = "refresh-prompt-secret";
const DISK_MARKER: &str = "DISK_EDIT_PENDING_MARKER";

async fn mock_completions(Json(body): Json<Value>) -> String {
    let prompt = (body.to_string().chars().count() as u64 / 4).max(1);
    let delta =
        json!({"choices": [{"index": 0, "delta": {"content": "Done."}, "finish_reason": "stop"}]});
    let usage = json!({
        "choices": [],
        "usage": {"prompt_tokens": prompt, "completion_tokens": 5, "total_tokens": prompt + 5},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn start(home: &Path) -> (Signed, String) {
    let mock =
        serve(Router::new().merge(support::responses_mock::routes(post(mock_completions)))).await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.capabilities.disabled_tools = vec!["skill_search".into(), "skill_load".into()];
    config.profiles = vec![ProviderProfile {
        id: "mock".to_owned(),
        name: "mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "mock".to_owned(),
        model: "gpt-4.1-mini".to_owned(),
    });
    let credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        profiles: [(
            "mock".to_owned(),
            ProfileSecrets {
                api_key: Some("test-key".to_owned()),
                access_token: None,
                refresh_token: None,
                token_expires_at: None,
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let app = support::build_test_app(home, config, credentials).await;
    let base = serve(app).await;
    (Signed::new(base.clone(), SECRET), base)
}

async fn upsert_skill(api: &Signed, description: &str) {
    api.post(
        "/api/skills",
        json!({"name": SKILL, "description": description, "instructions": "Probe."}),
    )
    .await;
}

#[tokio::test]
async fn refresh_prompt_rebinds_without_clearing_messages() {
    let home = tempfile::tempdir().expect("temp home");
    let (api, _) = start(home.path()).await;

    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "First turn.").await;
    let epoch_one = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .expect("first epoch")
        .to_owned();
    let messages_before = api.get("/api/conversations/desktop").await["messages"]
        .as_array()
        .expect("messages")
        .len();

    upsert_skill(&api, LONG).await;
    let pending = api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(pending["epochId"], epoch_one.as_str(), "{pending}");
    assert_eq!(pending["pendingChanges"], true, "{pending}");

    let refreshed = api
        .post("/api/conversations/desktop/refresh-prompt", json!({}))
        .await;
    assert_eq!(refreshed["status"], "refreshed", "{refreshed}");
    let epoch_two = refreshed["epochId"]
        .as_str()
        .expect("epoch after refresh")
        .to_owned();
    assert_ne!(epoch_one, epoch_two);

    let after = api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(after["pendingChanges"], false, "{after}");
    assert_eq!(after["epochId"], epoch_two.as_str(), "{after}");
    let messages_after = after["messages"].as_array().expect("messages").len();
    assert_eq!(messages_before, messages_after, "refresh cleared messages");

    let unchanged = api
        .post("/api/conversations/desktop/refresh-prompt", json!({}))
        .await;
    assert_eq!(unchanged["status"], "unchanged", "{unchanged}");

    write_artifact(
        "refresh_prompt.json",
        &json!({
            "epochBefore": epoch_one,
            "epochAfter": epoch_two,
            "messagesKept": messages_before,
            "pendingCleared": after["pendingChanges"] == false,
        }),
    );
}

#[tokio::test]
async fn pending_poll_reflects_disk_prompt_edits_without_cache_invalidation() {
    let home = tempfile::tempdir().expect("temp home");
    let (api, _) = start(home.path()).await;

    api.turn("desktop", "Warm up.").await;
    let before = api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(before["pendingChanges"], false, "{before}");
    let user_path = home.path().join("USER.md");
    let original = std::fs::read(&user_path).expect("original user file");

    std::fs::write(&user_path, format!("# User\n\n{DISK_MARKER}\n")).expect("user md");
    let after = api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(after["epochId"], before["epochId"], "{after}");
    assert_eq!(after["pendingChanges"], true, "{after}");

    std::fs::write(&user_path, &original).expect("restore user file");
    let unchanged = api
        .post("/api/conversations/desktop/refresh-prompt", json!({}))
        .await;
    assert_eq!(unchanged["status"], "unchanged", "{unchanged}");
    let after_apply = api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(after_apply["pendingChanges"], false, "{after_apply}");

    std::fs::write(&user_path, "# User\n\nA second external change.\n").expect("edit again");
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        true
    );
    std::fs::write(&user_path, &original).expect("revert without applying");
    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
    let expired = api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(expired["pendingChanges"], false, "{expired}");
    assert_eq!(expired["epochId"], before["epochId"], "{expired}");
    write_artifact(
        "refresh_prompt_disk_revert.json",
        &json!({
            "pendingAfterEdit": after["pendingChanges"],
            "applyStatusAfterRevert": unchanged["status"],
            "pendingAfterUnchangedApply": after_apply["pendingChanges"],
            "pendingAfterCacheExpiry": expired["pendingChanges"],
            "epochUnchanged": expired["epochId"] == before["epochId"],
        }),
    );
}

#[tokio::test]
async fn refresh_prompt_guards_and_side_effects() {
    let home = tempfile::tempdir().expect("temp home");
    let (api, base) = start(home.path()).await;
    let pool = open_db(home.path()).await;

    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "Warm up.").await;
    upsert_skill(&api, LONG).await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        true
    );

    std::fs::write(
        home.path().join("IDENTITY.md"),
        "Custom identity for onboarding test",
    )
    .expect("identity");
    std::fs::write(home.path().join("BOOTSTRAP.md"), "# Bootstrap\n").expect("bootstrap");
    assert!(home.path().join("BOOTSTRAP.md").exists());

    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, conversation_id, session_id, title, provider, model, created_at, updated_at) \
         VALUES ('busy-run', 'assistant', 'running', 'desktop', 'desktop', 'busy', 'openai', 'gpt-4.1-mini', 'now', 'now')",
    )
    .execute(&pool)
    .await
    .expect("busy run");
    let (busy_status, _) = api
        .call(
            reqwest::Method::POST,
            "/api/conversations/desktop/refresh-prompt",
            Some(json!({})),
        )
        .await;
    assert_eq!(
        busy_status,
        StatusCode::CONFLICT,
        "refresh while run is live"
    );

    sqlx::query("DELETE FROM runtime_runs WHERE id = 'busy-run'")
        .execute(&pool)
        .await
        .expect("clear run");

    let unauth = reqwest::Client::new()
        .post(format!("{base}/api/conversations/desktop/refresh-prompt"))
        .header("content-type", "application/json")
        .body("{}")
        .send()
        .await
        .expect("unauth request");
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    sqlx::query(
        "INSERT INTO conversations (id, title, owner_id, source, kind, created_at, updated_at) \
         VALUES ('other-user', 'Remote', 'other-owner', 'mobile', 'user', 'now', 'now')",
    )
    .execute(&pool)
    .await
    .expect("foreign conversation");
    let (foreign_status, _) = api
        .call(
            reqwest::Method::POST,
            "/api/conversations/other-user/refresh-prompt",
            Some(json!({})),
        )
        .await;
    assert_eq!(foreign_status, StatusCode::NOT_FOUND);

    sqlx::query(
        "INSERT INTO conversations (id, title, owner_id, source, kind, created_at, updated_at) \
         VALUES ('missing-epoch', 'No binding', 'local', 'mobile', 'user', \
         '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z')",
    )
    .execute(&pool)
    .await
    .expect("conversation without epoch binding");
    let (no_binding_status, _) = api
        .call(
            reqwest::Method::POST,
            "/api/conversations/missing-epoch/refresh-prompt",
            Some(json!({})),
        )
        .await;
    assert_eq!(
        no_binding_status,
        StatusCode::OK,
        "refresh without binding should be unchanged"
    );

    sqlx::query(
        "INSERT INTO conversations (id, title, owner_id, source, kind, created_at, updated_at) \
         VALUES ('agent-only', 'Agent session', 'local', 'agent', 'agent', \
         '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z')",
    )
    .execute(&pool)
    .await
    .expect("non-user conversation");
    let (non_user_status, body) = api
        .call(
            reqwest::Method::POST,
            "/api/conversations/agent-only/refresh-prompt",
            Some(json!({})),
        )
        .await;
    assert_eq!(
        non_user_status,
        StatusCode::NOT_FOUND,
        "agent conversations are not listed as owned user chats: {body}"
    );

    let (unknown_status, _) = api
        .call(
            reqwest::Method::GET,
            "/api/conversations/does-not-exist?pending=true",
            None,
        )
        .await;
    assert_eq!(unknown_status, StatusCode::NOT_FOUND);

    api.post("/api/conversations/desktop/refresh-prompt", json!({}))
        .await;
    assert!(
        !home.path().join("BOOTSTRAP.md").exists(),
        "refresh did not retire BOOTSTRAP.md"
    );

    let first_pending = api.get("/api/conversations/desktop?pending=true").await;
    let second_pending = api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(
        first_pending["pendingChanges"], second_pending["pendingChanges"],
        "pending poll should stay stable while inputs are unchanged"
    );

    write_artifact(
        "refresh_prompt_guards.json",
        &json!({
            "busyStatus": busy_status.as_u16(),
            "unauthStatus": unauth.status().as_u16(),
            "foreignOwnerStatus": foreign_status.as_u16(),
            "nonUserStatus": non_user_status.as_u16(),
            "unknownConversationStatus": unknown_status.as_u16(),
            "bootstrapRetired": !home.path().join("BOOTSTRAP.md").exists(),
            "pendingAfterRefresh": first_pending["pendingChanges"],
        }),
    );
}
