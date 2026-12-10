use serde_json::json;

use super::connectors::{ConnectorState, display_name, parse_connectors, parse_presets};
#[test]
fn parses_each_connector_state_from_the_server_tag() {
    let list = parse_connectors(&json!([
        { "name": "github", "status": { "kind": "connected" }, "tool_count": 12 },
        { "name": "linear", "status": { "kind": "connecting" }, "tool_count": 0 },
        { "name": "slack", "status": { "kind": "error", "message": "spawn failed" }, "tool_count": 1 },
    ]))
    .expect("valid list");
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].state, ConnectorState::Connected);
    assert_eq!(list[0].tools_label(), "12 tools");
    assert_eq!(list[1].state, ConnectorState::Connecting);
    assert_eq!(
        list[2].state,
        ConnectorState::Error("spawn failed".to_owned())
    );
    assert_eq!(list[2].tools_label(), "1 tool");
}

#[test]
fn state_labels_match_the_web() {
    assert_eq!(ConnectorState::Connecting.label(), "Connecting…");
    assert_eq!(ConnectorState::Connected.label(), "Connected");
    assert_eq!(
        ConnectorState::SignInRequired(String::new()).label(),
        "Sign-in needed"
    );
    assert_eq!(ConnectorState::Error(String::new()).label(), "Unavailable");
}

#[test]
fn an_oauth_connector_keeps_its_sign_in_and_scopes() {
    let list = parse_connectors(&json!([
        { "name": "drive", "url": "https://drivemcp.googleapis.com/mcp/v1", "oauth": true,
          "signed_in": false, "scopes": ["s1", "s2"], "bots": ["writer"],
          "status": { "kind": "sign_in_required", "message": "Sign in to drive." }, "tool_count": 0 },
        { "name": "github", "url": "https://example.com/mcp", "status": { "kind": "connected" },
          "tool_count": 3 },
    ]))
    .expect("valid list");
    let drive = &list[0];
    assert_eq!(
        drive.state,
        ConnectorState::SignInRequired("Sign in to drive.".to_owned())
    );
    assert!(drive.oauth && !drive.signed_in);
    assert_eq!(drive.scopes, ["s1", "s2"]);
    assert!(!list[1].oauth);
}

#[test]
fn presets_say_whether_their_client_is_saved() {
    let presets = parse_presets(&json!([
        { "id": "gmail", "label": "Gmail", "description": "Mail", "name": "gmail",
          "url": "https://gmailmcp.googleapis.com/mcp/v1", "scopes": ["a", "b"],
          "client_setup": { "issuer": "https://accounts.google.com",
                            "url": "https://console.cloud.google.com/x", "client_saved": false } },
        { "id": "wiki", "label": "Wiki", "description": "", "name": "wiki",
          "url": "https://wiki.example.com/mcp", "scopes": [] },
        { "label": "No id, dropped" },
    ]));
    assert_eq!(presets.len(), 2);
    assert_eq!(
        presets[0].client_setup_url.as_deref(),
        Some("https://console.cloud.google.com/x")
    );
    assert!(!presets[0].client_saved);
    assert_eq!(presets[1].client_setup_url, None);
    assert!(presets[1].client_saved);
    assert!(parse_presets(&json!({ "oops": true })).is_empty());
}

#[test]
fn a_connector_made_from_a_preset_goes_by_the_preset_label() {
    let presets = parse_presets(&json!([
        { "id": "gmail", "label": "Gmail", "name": "gmail", "url": "https://g/mcp", "scopes": ["a", "b"] },
        { "id": "gmail_readonly", "label": "Gmail (read only)", "name": "gmail", "url": "https://g/mcp", "scopes": ["a"] },
    ]));
    let list = parse_connectors(&json!([
        { "name": "gmail", "url": "https://g/mcp", "scopes": ["a"], "status": { "kind": "connected" } },
        { "name": "mail2", "url": "https://g/mcp", "scopes": ["c"], "status": { "kind": "connected" } },
    ]))
    .expect("valid list");
    assert_eq!(display_name(&list[0], &presets), "Gmail (read only)");
    assert_eq!(display_name(&list[1], &presets), "mail2");
}

#[test]
fn a_malformed_list_is_an_error_not_an_empty_list() {
    assert!(parse_connectors(&json!({ "oops": true })).is_err());
    assert!(
        parse_connectors(&json!([]))
            .expect("empty is valid")
            .is_empty()
    );
    // An unknown state kind is shown as unavailable rather than dropped.
    let list = parse_connectors(&json!([
        { "name": "x", "status": { "kind": "sleeping" }, "tool_count": 2 }
    ]))
    .expect("valid list");
    assert!(matches!(list[0].state, ConnectorState::Error(_)));
}
