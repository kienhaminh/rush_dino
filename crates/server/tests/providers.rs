mod common;

use axum::http::{Method, StatusCode};
use common::{MockModel, send_json, signed_request, test_app, text_chunk};
use rushdino_agent::provider::types::ThinkingLevel;
use serde_json::json;

#[tokio::test]
async fn profiles_credentials_and_config_hot_reload_without_restart() {
    let (app, _state, _tmp) = test_app(None).await;

    // Initially no provider configured -> chat_ready is false.
    let (status, health) = send_json(&app, signed_request(Method::GET, "/healthz", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["chat_ready"], false);

    // Create an OpenRouter profile with an API key -> hot-reloads immediately.
    let (status, created) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/profiles",
            Some(json!({
                "name": "OpenRouter",
                "provider_kind": "openrouter",
                "auth_method": "apikey",
                "api_key": "sk-or-live-test-key",
                "default_model": "openai/gpt-5"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let profile_id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["connected"], true);

    let (_, health_after) = send_json(&app, signed_request(Method::GET, "/healthz", None)).await;
    assert_eq!(health_after["chat_ready"], true);

    // Credentials endpoint masks the saved key.
    let (_, creds) = send_json(&app, signed_request(Method::GET, "/api/credentials", None)).await;
    assert_eq!(creds["profiles"][&profile_id]["api_key"], "***");

    // PATCH /api/config updates chat_model_choice & thinking_level, rejecting invalid effort.
    let (status, patched_cfg) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            "/api/config",
            Some(json!({
                "chat_model_choice": {
                    "profile_id": profile_id,
                    "model": "anthropic/claude-sonnet-4-5"
                },
                "thinking_level": "high"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched_cfg["agent"]["thinking_level"], "high");
    assert_eq!(
        patched_cfg["chat_model_choice"]["model"],
        "anthropic/claude-sonnet-4-5"
    );

    let (bad_status, _) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            "/api/config",
            Some(json!({ "thinking_level": "turbo" })),
        ),
    )
    .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);

    // PATCH /api/credentials can clear the profile key and ignores redacted/api_secret fields.
    let (status, cleared) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            "/api/credentials",
            Some(json!({
                "api_secret": "attacker-secret",
                "profiles": {
                    &profile_id: { "api_key": null }
                }
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(cleared["profiles"][&profile_id]["api_key"].is_null());

    // Without a key, hot-reload marks chat_ready false again.
    let (_, health_cleared) = send_json(&app, signed_request(Method::GET, "/healthz", None)).await;
    assert_eq!(health_cleared["chat_ready"], false);

    // DELETE /api/profiles/:id removes profile and clears chat_model_choice.
    let (status, deleted) = send_json(
        &app,
        signed_request(Method::DELETE, &format!("/api/profiles/{profile_id}"), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deleted["deleted"], true);

    let (_, profiles) = send_json(&app, signed_request(Method::GET, "/api/profiles", None)).await;
    assert!(profiles.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn per_bot_reasoning_effort_overrides_default_and_clears_back_to_config() {
    let model = MockModel::new(vec![text_chunk("high reply"), text_chunk("minimal reply")]);
    let (app, _state, _tmp) = test_app(Some(model.clone())).await;

    // Invalid effort is rejected with 400.
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            "/api/bots/main",
            Some(json!({ "effort": "turbo" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Set bot-specific reasoning effort to "high".
    let (status, bot) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            "/api/bots/main",
            Some(json!({ "effort": "high" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bot["effort"], "high");

    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "first" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        model.recorded_requests()[0].thinking_level,
        Some(ThinkingLevel::High)
    );

    // Clear bot effort ("") and set server default thinking_level to "minimal".
    let (status, bot) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            "/api/bots/main",
            Some(json!({ "effort": "" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(bot["effort"].is_null());

    let (status, _) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            "/api/config",
            Some(json!({ "thinking_level": "minimal" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "second" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        model.recorded_requests()[1].thinking_level,
        Some(ThinkingLevel::Minimal)
    );
}

#[tokio::test]
async fn oauth_starts_polls_and_validates_anthropic_openai_and_openrouter() {
    let (app, _state, _tmp) = test_app(None).await;

    // 1) Anthropic OAuth start + status poll
    let (status, anth) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/oauth",
            Some(json!({ "provider": "anthropic" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let sid = anth["session_id"].as_str().unwrap();
    assert!(
        anth["auth_url"]
            .as_str()
            .unwrap()
            .starts_with("https://claude.ai/oauth/authorize")
    );
    assert_eq!(anth["callback_listening"], false);

    let (status, poll) = send_json(
        &app,
        signed_request(Method::GET, &format!("/api/oauth/{sid}"), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(poll["status"], "waiting");

    // 2) OpenAI Codex OAuth start creates/reuses an OpenAI profile
    let (status, oai) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/oauth",
            Some(json!({ "provider": "openai", "name": "Work Codex" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        oai["auth_url"]
            .as_str()
            .unwrap()
            .starts_with("https://auth.openai.com/oauth/authorize")
    );

    // 3) Subscription /api/oauth rejects non-subscription providers like openrouter
    let (rejected, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/oauth",
            Some(json!({ "provider": "openrouter" })),
        ),
    )
    .await;
    assert_eq!(rejected, StatusCode::BAD_REQUEST);

    // 4) OpenRouter PKCE API-key exchange uses its dedicated /api/openrouter/auth route
    let (status, or) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/openrouter/auth",
            Some(json!({
                "callback_url": "http://localhost:43210/openrouter/callback",
                "state": "nonce-123"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let or_sid = or["session_id"].as_str().unwrap();
    assert!(
        or["auth_url"]
            .as_str()
            .unwrap()
            .starts_with("https://openrouter.ai/auth")
    );

    let (bad_status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            &format!("/api/openrouter/auth/{or_sid}"),
            Some(
                json!({ "redirect_url": "http://localhost:43210/openrouter/callback?state=wrong" }),
            ),
        ),
    )
    .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);

    // 5) Model catalog returns array with reasoning_efforts (static fallback when offline)
    let oai_profile = oai["profile_id"].as_str().unwrap();
    let (status, models) = send_json(
        &app,
        signed_request(
            Method::GET,
            &format!("/api/profiles/{oai_profile}/models"),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list = models.as_array().unwrap();
    assert!(!list.is_empty());
    assert!(list[0]["reasoning_efforts"].is_array());
}

#[tokio::test]
async fn resolve_for_bot_exposes_model_context_window_for_compaction_budget() {
    let (app, state, _tmp) = test_app(None).await;

    // Create an Anthropic API-key profile using the curated 1M-context default model.
    let (status, created) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/profiles",
            Some(json!({
                "name": "Anthropic",
                "provider_kind": "anthropic",
                "auth_method": "apikey",
                "api_key": "sk-ant-test-key",
                "default_model": "claude-opus-5-5"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let profile_id = created["id"].as_str().unwrap().to_owned();

    let resolved = state
        .providers
        .resolve_for_bot(Some(&profile_id), None, None)
        .unwrap();
    assert_eq!(resolved.context_window, Some(1_000_000));
    // Platform clamps 1M models down to the 500k cap -> 80% compaction threshold = 400k.
    assert_eq!(
        rushdino_agent::session::CompactionConfig::threshold_for_window(resolved.context_window),
        400_000
    );

    // Default resolution without explicit profile also surfaces context_window.
    let default_resolved = state.providers.resolve_for_bot(None, None, None).unwrap();
    assert_eq!(default_resolved.context_window, Some(1_000_000));
}
