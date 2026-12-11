use rushdino_agent::tool_registry::Tool;
use rushdino_common::{config::Provider, AppConfig, CredentialsConfig};
use serde_json::{json, Value};

use super::CapabilitiesTool;

#[tokio::test]
async fn capabilities_tool_reports_layers_and_clis() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    let credentials_path = dir.path().join("credentials.toml");
    AppConfig::default().save_to_path(&config_path).unwrap();
    CredentialsConfig::default()
        .save_to_path(&credentials_path)
        .unwrap();

    let tool = CapabilitiesTool::new(
        config_path,
        credentials_path,
        Some("openai-sub".to_owned()),
        Some(Provider::OpenAI),
    );
    assert_eq!(tool.name(), "capabilities");
    assert!(tool.concurrency_safe());
    assert_eq!(tool.parameters()["additionalProperties"], false);

    let out = tool.execute(json!({})).await.unwrap();
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["effective_profile_id"], "openai-sub");
    assert_eq!(parsed["active_provider"], "openai");
    let clis = parsed["local_clis"].as_array().expect("local CLI list");
    let codex = clis.iter().find(|cli| cli["id"] == "codex").unwrap();
    assert!(codex["available"].is_boolean());
    let hint = codex["usage_hint"].as_str().unwrap();
    assert!(hint.contains("codex exec"));
    assert!(!hint.contains("danger-full-access"));
    assert_eq!(parsed["layers"]["layer_a"]["id"], "layer_a_llm_provider");
    assert_eq!(parsed["layers"]["layer_b"]["id"], "layer_b_cli_tool");
}
