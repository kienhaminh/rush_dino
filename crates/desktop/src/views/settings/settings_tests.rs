use serde_json::json;

use crate::models::{HealthResponse, ProviderProfileSummary};
use crate::state::ServerStatus;

use super::components::DotTone;
use super::providers::{
    account_status, accounts, chat_blocker_copy, credential_is_set, profile_api_key_set,
};
use super::server::connection_line;
use super::{count_noun, profile_key_provider, should_reload_on_settings_observe};

fn oauth_profile(id: &str, name: &str, kind: &str, model: &str) -> ProviderProfileSummary {
    ProviderProfileSummary {
        id: id.to_owned(),
        name: name.to_owned(),
        provider_kind: kind.to_owned(),
        auth_method: Some("oauth".to_owned()),
        base_url: None,
        default_model: model.to_owned(),
    }
}

#[test]
fn accounts_group_oauth_subscriptions_and_api_keys() {
    let profiles = [
        oauth_profile("codex-oauth", "OpenAI Codex", "openai", "gpt-5"),
        oauth_profile("claude-work", "Work", "anthropic", "claude-sonnet"),
        ProviderProfileSummary {
            id: "or-1".to_owned(),
            name: "OpenRouter".to_owned(),
            provider_kind: "openrouter".to_owned(),
            auth_method: Some("apikey".to_owned()),
            base_url: None,
            default_model: String::new(),
        },
    ];
    let rows = accounts(&profiles, &["openrouter_api_key", "vercel_api_key"]);
    let names: Vec<&str> = rows.subscriptions.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["ChatGPT subscription", "Claude subscription, Work"]);
    assert_eq!(
        account_status(&rows.subscriptions[0]),
        (DotTone::Ok, "Ready", Some("gpt-5".to_owned()))
    );
    assert_eq!(
        rows.keys
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>(),
        ["OpenRouter", "Vercel AI Gateway"]
    );
    assert_eq!(
        account_status(&rows.keys[0]),
        (DotTone::Ok, "Ready", Some("API key".to_owned()))
    );

    let creds = json!({
        "tinyfish_api_key": "***",
        "gemini_api_key": null,
        "profiles": {
            "p-oauth": { "access_token": "***" },
            "p-or": { "api_key": "***" }
        }
    });
    assert!(credential_is_set(Some(&creds), "tinyfish_api_key"));
    assert!(!credential_is_set(Some(&creds), "gemini_api_key"));
    assert!(profile_api_key_set(Some(&creds), "p-or"));
    assert!(!profile_api_key_set(Some(&creds), "p-oauth"));

    let plain = "Chat needs a model. Sign in to ChatGPT or Claude, or add an OpenRouter key.";
    assert_eq!(chat_blocker_copy(None), plain);
    assert_eq!(
        chat_blocker_copy(Some(
            "Connect your ChatGPT or Claude subscription in Settings → Providers to enable chat on this server."
        )),
        plain
    );
    assert_eq!(
        chat_blocker_copy(Some("model gpt-x is not available")),
        "Chat can't start: model gpt-x is not available"
    );
}

#[test]
fn connection_line_and_change_classification() {
    use super::{ConnectionChange, classify_connection_change};
    use crate::state::ServerIdentity;

    let health: HealthResponse = serde_json::from_value(json!({ "status": "ok" })).unwrap();
    let ready = ServerStatus::Ready(health);
    assert_eq!(
        connection_line(&ready, Some(true)),
        (DotTone::Ok, "Connected", Some("Chat ready".to_owned()))
    );
    assert_eq!(
        connection_line(&ready, Some(false)).2.as_deref(),
        Some("Chat needs a model")
    );
    let error = ServerStatus::Error("connection refused".to_owned());
    assert_eq!(
        connection_line(&error, Some(true)),
        (
            DotTone::Bad,
            "Can't connect",
            Some("connection refused".to_owned())
        )
    );
    assert_eq!(
        connection_line(&ServerStatus::Unconfigured, None),
        (DotTone::Idle, "Not connected", None)
    );

    let server_a: ServerIdentity = serde_json::from_value(json!({
        "profile_id": "a", "kind": "remote", "endpoint": "https://a.example",
    }))
    .unwrap();
    let server_b: ServerIdentity = serde_json::from_value(json!({
        "profile_id": "b", "kind": "remote", "endpoint": "https://b.example",
    }))
    .unwrap();
    for (g1, g2, prev, next, expected) in [
        (
            1,
            1,
            Some(&server_a),
            Some(&server_a),
            ConnectionChange::None,
        ),
        (
            1,
            2,
            Some(&server_a),
            Some(&server_a),
            ConnectionChange::ReconnectedSameServer,
        ),
        (
            1,
            2,
            Some(&server_a),
            Some(&server_b),
            ConnectionChange::SwitchedServer,
        ),
        (
            1,
            1,
            None,
            Some(&server_a),
            ConnectionChange::SwitchedServer,
        ),
        (
            1,
            2,
            Some(&server_a),
            None,
            ConnectionChange::SwitchedServer,
        ),
    ] {
        assert_eq!(classify_connection_change(g1, g2, prev, next), expected);
    }
}

#[test]
fn settings_observation_reloads_on_entry_and_generation_change() {
    for (api_ready, on_settings, was_open, loaded_gen, cur_gen, loading, expected) in [
        (true, true, false, None, 1, false, true),
        (true, true, true, Some(1), 1, false, false),
        (true, true, false, Some(1), 1, false, true),
        (true, true, true, None, 2, false, true),
        (true, true, true, Some(1), 2, false, true),
        (true, true, false, Some(1), 1, true, false),
        (true, true, true, None, 2, true, false),
        (false, true, false, None, 1, false, false),
        (true, false, false, None, 1, false, false),
    ] {
        assert_eq!(
            should_reload_on_settings_observe(
                api_ready,
                on_settings,
                was_open,
                loaded_gen,
                cur_gen,
                loading,
            ),
            expected
        );
    }
}

#[test]
fn wanted_dialog_prioritizes_client_form_over_open_panel() {
    use super::connectors::{ClientForm, Panel};
    use super::dialogs::{SettingsDialog, wanted_dialog};

    assert_eq!(wanted_dialog(None, None), None);
    assert_eq!(
        wanted_dialog(Some(&Panel::Key("gemini_api_key")), None),
        Some(SettingsDialog::Key("gemini_api_key"))
    );
    assert_eq!(
        wanted_dialog(Some(&Panel::Package("gmail".to_owned())), None),
        Some(SettingsDialog::Package("gmail".to_owned()))
    );
    assert_eq!(
        wanted_dialog(Some(&Panel::Edit("wiki".to_owned())), None),
        Some(SettingsDialog::Edit("wiki".to_owned()))
    );
    let client = ClientForm {
        connector: "github".to_owned(),
        setup_url: None,
        issuer: None,
    };
    assert_eq!(
        wanted_dialog(Some(&Panel::Custom), Some(&client)),
        Some(SettingsDialog::Client {
            connector: "github".to_owned(),
            setup_url: None,
            issuer: None,
        })
    );
}

#[test]
fn copy_and_key_helpers_format_cleanly() {
    assert_eq!(count_noun(1, "profile", "profiles"), "1 profile");
    assert_eq!(count_noun(3, "profile", "profiles"), "3 profiles");
    assert_eq!(
        profile_key_provider("openrouter_api_key"),
        Some(("openrouter", "OpenRouter"))
    );
    assert_eq!(
        profile_key_provider("vercel_api_key"),
        Some(("vercel", "Vercel"))
    );
    assert_eq!(profile_key_provider("gemini_api_key"), None);
}

#[test]
fn dream_model_helpers_format_selection_and_patch_payload() {
    use std::collections::HashMap;

    use super::server::{dream_model_choice, dream_model_label, dream_model_patch};
    use crate::models::AvailableModel;

    let profiles = vec![
        oauth_profile("p1", "OpenRouter", "openrouter", ""),
        oauth_profile("p2", "Anthropic", "anthropic", ""),
    ];
    let mut models = HashMap::new();
    models.insert(
        "p1".to_owned(),
        vec![AvailableModel {
            id: "anthropic/claude-haiku-4.5".to_owned(),
            name: Some("Claude Haiku 4.5".to_owned()),
            ..AvailableModel::default()
        }],
    );

    assert_eq!(dream_model_choice(None), None);
    assert_eq!(dream_model_label(None, &profiles, &models), "Same as Chat");

    let cfg = json!({
        "dream_model_choice": {
            "profile_id": "p1",
            "model": "anthropic/claude-haiku-4.5"
        }
    });
    assert_eq!(
        dream_model_choice(Some(&cfg)),
        Some(("p1".to_owned(), "anthropic/claude-haiku-4.5".to_owned()))
    );
    assert_eq!(
        dream_model_label(Some(&cfg), &profiles, &models),
        "Claude Haiku 4.5 (OpenRouter)"
    );
    assert_eq!(
        dream_model_label(Some(&cfg), &profiles[..1], &models),
        "Claude Haiku 4.5"
    );
    assert_eq!(
        dream_model_patch(Some(("p1", "m1"))),
        json!({ "dream_model_choice": { "profile_id": "p1", "model": "m1" } })
    );
    assert_eq!(
        dream_model_patch(None),
        json!({ "dream_model_choice": null })
    );
}
