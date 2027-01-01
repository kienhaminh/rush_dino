use serde_json::json;

use super::connectors::mcp_servers::{host, own_servers, server_detail};
use super::connectors::{
    ConnectorState, SEARCH_FROM, client_body, connector_detail, display_name, is_ready_made,
    key_header, matches_search, offers, package_of, packages, parse_connectors, parse_presets,
    row_detail, shown_name, shows_search,
};

#[test]
fn parse_connectors_maps_server_status_and_tool_count_pluralization() {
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
fn parse_connectors_preserves_oauth_flags_scopes_and_sign_in_state() {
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
fn parse_presets_extracts_client_setup_and_drops_entries_without_id() {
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
    assert_eq!(
        presets[0].client_setup_issuer.as_deref(),
        Some("https://accounts.google.com")
    );
    assert!(!presets[0].client_saved);
    assert_eq!(presets[1].client_setup_url, None);
    assert_eq!(presets[1].client_setup_issuer, None);
    assert!(presets[1].client_saved);
    assert!(parse_presets(&json!({ "oops": true })).is_empty());
}

#[test]
fn display_name_matches_preset_variant_by_url_and_scopes() {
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
fn parse_connectors_errors_on_malformed_root_and_degrades_unknown_status() {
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

fn google_presets() -> serde_json::Value {
    json!([
        { "id": "gmail", "label": "Gmail", "description": "Read, search, label and draft mail.",
          "name": "gmail", "url": "https://gmailmcp.googleapis.com/mcp/v1", "scopes": ["a", "b"] },
        { "id": "gmail_readonly", "label": "Gmail (read only)", "description": "Read and search mail.",
          "name": "gmail", "url": "https://gmailmcp.googleapis.com/mcp/v1", "scopes": ["a"] },
        { "id": "drive", "label": "Google Drive", "description": "Search and read your files.",
          "name": "drive", "url": "https://drivemcp.googleapis.com/mcp/v1", "scopes": ["d"] },
    ])
}

#[test]
fn packages_groups_presets_sharing_connector_name() {
    let packages = packages(&parse_presets(&google_presets()));
    assert_eq!(packages.len(), 2);
    assert_eq!(packages[0].name, "gmail");
    assert_eq!(packages[0].label, "Gmail");
    assert_eq!(
        packages[0].description,
        "Read, search, label and draft mail."
    );
    let variants: Vec<&str> = packages[0].variants.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(variants, ["gmail", "gmail_readonly"]);
    assert_eq!(packages[1].label, "Google Drive");
    assert_eq!(packages[1].variants.len(), 1);
}

#[test]
fn offers_excludes_installed_packages_and_package_of_matches_by_url() {
    let presets = parse_presets(&google_presets());
    let packages = packages(&presets);
    let none = parse_connectors(&json!([])).expect("valid list");
    assert_eq!(offers(&none, &packages), ["gmail", "drive"]);

    let list = parse_connectors(&json!([
        { "name": "wiki", "url": "https://wiki.example.com/mcp", "status": { "kind": "connected" } },
        { "name": "drive", "url": "https://drivemcp.googleapis.com/mcp/v1", "oauth": true,
          "status": { "kind": "sign_in_required" } },
    ]))
    .expect("valid list");
    assert_eq!(offers(&list, &packages), ["gmail"]);
    // Logos follow the package a connector was made from, found by its address.
    assert_eq!(package_of(&list[1], &presets), Some("drive"));
    assert_eq!(package_of(&list[0], &presets), None);
}

#[test]
fn connector_detail_and_row_detail_format_state_and_pending_signin() {
    let list = parse_connectors(&json!([
        { "name": "gmail", "status": { "kind": "connected" }, "tool_count": 30 },
        { "name": "drive", "oauth": true, "status": { "kind": "sign_in_required" } },
        { "name": "wiki", "status": { "kind": "error", "message": "Server exited" } },
        { "name": "slow", "status": { "kind": "connecting" } },
    ]))
    .expect("valid list");
    assert_eq!(
        connector_detail(&list[0], false).as_deref(),
        Some("30 tools")
    );
    assert_eq!(
        connector_detail(&list[1], false).as_deref(),
        Some("Sign in to use it.")
    );
    assert_eq!(
        connector_detail(&list[1], true).as_deref(),
        Some("Finish signing in in your browser.")
    );
    assert_eq!(
        connector_detail(&list[2], false).as_deref(),
        Some("Server exited")
    );
    assert_eq!(connector_detail(&list[3], false), None);
    // A row always has a line: with nothing more to say, the state.
    assert_eq!(row_detail(&list[0], false), "30 tools");
    assert_eq!(row_detail(&list[3], false), "Connecting…");
}

#[test]
fn matches_search_requires_all_words_and_shows_search_respects_query() {
    let words = ["Google Drive", "Read files; edit the ones it made."];
    assert!(matches_search("", &words));
    assert!(matches_search("  drive ", &words));
    assert!(matches_search("GOOGLE files", &words));
    assert!(!matches_search("drive mail", &words));

    assert!(!shows_search(SEARCH_FROM - 1, ""));
    assert!(shows_search(SEARCH_FROM, ""));
    // Stays while a search is typed, so the last match can be cleared.
    assert!(shows_search(1, "gm"));
    assert!(!shows_search(1, "  "));
}

#[test]
fn shown_name_sentence_cases_custom_servers_and_keeps_preset_labels() {
    let presets = parse_presets(&google_presets());
    let list = parse_connectors(&json!([
        { "name": "github", "url": "https://api.githubcopilot.com/mcp/", "status": { "kind": "connected" } },
        { "name": "gmail", "url": "https://gmailmcp.googleapis.com/mcp/v1", "scopes": ["a"],
          "status": { "kind": "connected" } },
    ]))
    .expect("valid list");
    assert_eq!(shown_name(&list[0], &presets), "Github");
    assert_eq!(shown_name(&list[1], &presets), "Gmail (read only)");
}

#[test]
fn client_body_parses_json_id_or_id_and_secret() {
    assert_eq!(
        client_body(" {\"installed\": {}} "),
        json!({ "client_json": "{\"installed\": {}}" })
    );
    assert_eq!(client_body("abc.apps"), json!({ "client_id": "abc.apps" }));
    assert_eq!(
        client_body("Ov23liABC\n0123secret\n"),
        json!({ "client_id": "Ov23liABC", "client_secret": "0123secret" })
    );
    // More than two words is no ID and secret; the server refuses it as an ID.
    assert_eq!(client_body("a b c"), json!({ "client_id": "a b c" }));
}

// Failure cases: a connector whose tools changed since its first listing looks like any other,
// or the note grows past one line.
#[test]
fn tools_label_summarizes_changed_tool_names() {
    let list = parse_connectors(&json!([
        { "name": "gmail", "status": { "kind": "connected" }, "tool_count": 12,
          "tools_changed": ["search"] },
        { "name": "drive", "status": { "kind": "connected" }, "tool_count": 9,
          "tools_changed": ["read", "list"] },
        { "name": "github", "status": { "kind": "connected" }, "tool_count": 40,
          "tools_changed": ["a", "b", "c", "d"] },
    ]))
    .expect("valid list");
    assert_eq!(list[0].tools_label(), "12 tools (search changed)");
    assert_eq!(list[1].tools_label(), "9 tools (read and list changed)");
    assert_eq!(list[2].tools_label(), "40 tools (a and 3 more changed)");
    assert_eq!(row_detail(&list[0], false), "12 tools (search changed)");
}

#[test]
fn own_servers_excludes_preset_connectors() {
    let presets = parse_presets(&google_presets());
    let list = parse_connectors(&json!([
        { "name": "drive", "url": "https://drivemcp.googleapis.com/mcp/v1", "oauth": true,
          "status": { "kind": "connected" }, "tool_count": 4 },
        { "name": "wiki", "url": "https://wiki.example.com/mcp", "header": true,
          "status": { "kind": "connected" }, "tool_count": 3 },
        { "name": "figma", "url": "http://127.0.0.1:3845/mcp", "status": { "kind": "connecting" } },
    ]))
    .expect("valid list");
    assert!(is_ready_made(&list[0], &presets));
    assert!(!is_ready_made(&list[1], &presets));
    let own: Vec<&str> = own_servers(&list, &presets)
        .into_iter()
        .map(|server| server.name.as_str())
        .collect();
    assert_eq!(own, ["wiki", "figma"]);
    assert!(list[1].header);
    assert!(!list[2].header);
}

#[test]
fn server_detail_formats_host_tools_and_status() {
    assert_eq!(host("https://wiki.example.com/mcp"), "wiki.example.com");
    assert_eq!(host("http://127.0.0.1:3845/mcp"), "127.0.0.1:3845");
    assert_eq!(host("not a url"), "not a url");
    let list = parse_connectors(&json!([
        { "name": "wiki", "url": "https://wiki.example.com/mcp",
          "status": { "kind": "connected" }, "tool_count": 3, "tools_changed": ["search"] },
        { "name": "figma", "url": "http://127.0.0.1:3845/mcp",
          "status": { "kind": "error", "message": "Connection refused" } },
        { "name": "notes", "url": "https://notes.example.com/mcp", "oauth": true,
          "status": { "kind": "sign_in_required", "message": "Sign in." } },
    ]))
    .expect("valid list");
    assert_eq!(
        server_detail(&list[0], false),
        "3 tools (search changed), wiki.example.com"
    );
    assert_eq!(server_detail(&list[1], false), "Connection refused");
    assert_eq!(server_detail(&list[2], false), "notes.example.com");
    assert_eq!(
        server_detail(&list[2], true),
        "Finish signing in in your browser."
    );
}

#[test]
fn key_header_prepends_bearer_unless_scheme_is_present() {
    assert_eq!(key_header("  sk-123 "), Some("Bearer sk-123".to_owned()));
    assert_eq!(
        key_header("Bearer sk-123"),
        Some("Bearer sk-123".to_owned())
    );
    assert_eq!(key_header("token abc"), Some("token abc".to_owned()));
    assert_eq!(
        key_header("Basic dXNlcjpwYXNz"),
        Some("Basic dXNlcjpwYXNz".to_owned())
    );
    // A key with a space that is not a scheme is still the key.
    assert_eq!(key_header("my key"), Some("Bearer my key".to_owned()));
    assert_eq!(key_header("   "), None);
}
