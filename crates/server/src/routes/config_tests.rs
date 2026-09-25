use rushdino_common::{AppConfig, CredentialsConfig};

use super::{
    execution_runtime_reload_required_from_config,
    execution_runtime_reload_required_from_credentials, mask_credentials_for_response,
    validate_security_config,
};

#[test]
fn config_reload_triggers_for_default_profile_change() {
    let current = AppConfig::default();
    let mut updated = AppConfig::default();
    updated.default_profile_id = Some("profile-1".to_owned());

    assert!(execution_runtime_reload_required_from_config(
        &current, &updated
    ));
}

#[test]
fn security_validation_rejects_dashboard_auth_with_hmac() {
    let mut config = AppConfig::default();
    config.security.dashboard_auth_enabled = true;
    config.security.hmac_auth_enabled = true;

    let error = validate_security_config(&config).expect_err("config should be rejected");
    assert!(
        error.to_string().contains("dashboard auth"),
        "error should mention dashboard auth conflict"
    );
}

#[test]
fn get_credentials_response_masks_all_secret_fields() {
    use serde_json::Value;

    let creds = CredentialsConfig {
        openai_api_key: Some("sk-real-openai".to_owned()),
        anthropic_api_key: Some("sk-ant-real".to_owned()),
        brave_api_key: Some("brave-real".to_owned()),
        gemini_api_key: Some("gemini-real".to_owned()),
        api_secret: Some("deadbeef".to_owned()),
        ..CredentialsConfig::default()
    };

    let masked = mask_credentials_for_response(&creds);

    let check = |field: &str| {
        let v = masked.get(field).and_then(Value::as_str).unwrap_or("");
        assert_eq!(v, "***", "field {field} should be masked");
    };

    check("openai_api_key");
    check("anthropic_api_key");
    check("brave_api_key");
    check("gemini_api_key");
    check("api_secret");
}

#[test]
fn credentials_reload_triggers_for_profile_secret_changes() {
    let current = CredentialsConfig::default();
    let mut updated = CredentialsConfig::default();
    updated.profiles.insert(
        "profile-1".to_owned(),
        rushdino_common::config::ProfileSecrets {
            api_key: Some("sk-test".to_owned()),
            ..rushdino_common::config::ProfileSecrets::default()
        },
    );

    assert!(execution_runtime_reload_required_from_credentials(
        &current, &updated
    ));
}
