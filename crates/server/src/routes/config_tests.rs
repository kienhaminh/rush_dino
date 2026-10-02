use rushdino_common::CredentialsConfig;

use super::mask_credentials_for_response;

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
