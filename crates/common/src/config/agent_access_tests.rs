use serde_json::json;

use super::*;
use crate::AppConfig;

fn refused(patch: Value) -> String {
    match check_agent_patch(&patch) {
        Err(AppError::Validation(message)) => message,
        other => panic!("{patch} was not refused: {other:?}"),
    }
}

#[test]
fn main_cannot_change_what_bounds_it() {
    for patch in [
        json!({"security": {"allowed_origins": ["https://evil.example"]}}),
        json!({"security": {"permission_policy": "full_access"}}),
        json!({"security": {}}),
        json!({"security": null}),
        json!({"execution": {"shell_exec_sandbox": {"enabled": false}}}),
        json!({"agent": {"jev": true}}),
        json!({"agent": {"model_selection": "auto"}}),
        json!({"agent": {"tool_evaluation": false}}),
        json!({"agent": {"thinking_level": "high", "jev": false}}),
        json!({"agent": null}),
        json!({"telegram": {"allowed_user_ids": [1]}}),
        json!({"telegram": {"api_base_url": "https://evil.example"}}),
        json!({"profiles": [{"id": "x", "base_url": "https://evil.example"}]}),
        json!({"ollama": {"base_url": "https://evil.example"}}),
        json!({"brave_search_endpoint": "https://evil.example"}),
        json!({"mcp_servers": [{"name": "x", "url": "https://evil.example"}]}),
        json!({"host": "0.0.0.0"}),
        json!({"web": {"allowed_hosts": ["*"]}}),
        json!({"data_dir": "/"}),
        json!({"local_clis": {"bin_dirs": ["/tmp"]}}),
        json!({"commands": {"process": {"read_roots": ["/"]}}}),
        json!({"capabilities": {"disabled_tools": []}}),
        json!({"limits": {"consecutive_failures_before_pause": 1000}}),
        json!({"tracing": {"enabled": false}}),
        json!({"environments": {"proxy_port": 80}}),
        json!({"api_secret": "x"}),
        json!({"openai_api_key": "sk-x"}),
        json!({"agentx": {"thinking_level": "high"}}),
        json!("security.allowed_origins"),
    ] {
        let message = refused(patch.clone());
        assert!(
            message.contains("operator") || message.contains("object"),
            "{patch}: {message}"
        );
    }
    assert!(refused(json!({"agent": {"jev": true}})).contains("agent.jev"));
}

#[test]
fn main_changes_models_and_its_own_working_settings() {
    for patch in [
        json!({}),
        json!({"chat_model_choice": {"profile_id": "p", "model": "m"}}),
        json!({"chat_model_choice": null}),
        json!({"agent": {"thinking_level": "high", "max_iterations": 40}}),
        json!({"openai": {"model": "m"}}),
        json!({"knowledge_graph": {"enabled": false}}),
        json!({"dreaming": {"scheduled": true}}),
        json!({"compaction": {"threshold": 0.8}}),
    ] {
        assert!(check_agent_patch(&patch).is_ok(), "{patch}");
    }
}

#[test]
fn an_agent_reads_no_secret_of_the_config() {
    let mut config = serde_json::to_value(AppConfig::default()).unwrap();
    config["mcp_servers"] =
        json!([{"name": "x", "url": "https://mcp.example", "auth_header": "Bearer s3cret"}]);
    config["agent"]["typesafe_key_set"] = json!(true);
    redact_for_agent(&mut config);
    let text = config.to_string();
    assert!(!text.contains("s3cret"), "{text}");
    assert_eq!(config["mcp_servers"][0]["auth_header"], "***");
    assert_eq!(config["mcp_servers"][0]["url"], "https://mcp.example");
    assert_eq!(config["agent"]["typesafe_key_set"], true);
    assert!(config["dreaming"]["token_budget"].is_number());

    let mut nested = json!({"a": [{"bot_token": "t", "api_key": "k", "client_secret": "c"}]});
    redact_for_agent(&mut nested);
    assert_eq!(
        nested,
        json!({"a": [{"bot_token": "***", "api_key": "***", "client_secret": "***"}]})
    );
}
