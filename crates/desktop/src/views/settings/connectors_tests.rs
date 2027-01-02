use serde_json::json;

use super::connectors::mcp_servers::{host, own_servers, server_detail};
use super::connectors::{
    ConnectorState, SEARCH_FROM, client_body, connector_detail, display_name, is_ready_made,
    key_header, matches_search, offers, package_of, packages, parse_connectors, parse_presets,
    row_detail, shown_name, shows_search,
};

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
fn parse_connectors_and_presets_preserve_status_oauth_and_error_degradation() {
    let list = parse_connectors(&json!([
        { "name": "github", "url": "https://example.com/mcp", "status": { "kind": "connected" }, "tool_count": 12 },
        { "name": "linear", "status": { "kind": "connecting" }, "tool_count": 0 },
        { "name": "slack", "status": { "kind": "error", "message": "spawn failed" }, "tool_count": 1 },
        { "name": "drive", "url": "https://drivemcp.googleapis.com/mcp/v1", "oauth": true,
          "signed_in": false, "scopes": ["s1", "s2"], "bots": ["writer"],
          "status": { "kind": "sign_in_required", "message": "Sign in to drive." }, "tool_count": 0 },
    ]))
    .expect("valid list");
    assert_eq!(list.len(), 4);
    assert_eq!(list[0].state, ConnectorState::Connected);
    assert_eq!(list[0].tools_label(), "12 tools");
    assert!(!list[0].oauth);
    assert_eq!(list[1].state, ConnectorState::Connecting);
    assert_eq!(
        list[2].state,
        ConnectorState::Error("spawn failed".to_owned())
    );
    assert_eq!(list[2].tools_label(), "1 tool");
    assert_eq!(
        list[3].state,
        ConnectorState::SignInRequired("Sign in to drive.".to_owned())
    );
    assert!(list[3].oauth && !list[3].signed_in);
    assert_eq!(list[3].scopes, ["s1", "s2"]);

    assert!(parse_connectors(&json!({ "oops": true })).is_err());
    assert!(
        parse_connectors(&json!([]))
            .expect("empty is valid")
            .is_empty()
    );
    let unknown = parse_connectors(&json!([
        { "name": "x", "status": { "kind": "sleeping" }, "tool_count": 2 }
    ]))
    .expect("valid list");
    assert!(matches!(unknown[0].state, ConnectorState::Error(_)));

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
fn packages_offers_own_servers_and_names_group_presets_and_variants() {
    let presets = parse_presets(&google_presets());
    let pkgs = packages(&presets);
    assert_eq!(pkgs.len(), 2);
    assert_eq!(pkgs[0].name, "gmail");
    assert_eq!(pkgs[0].label, "Gmail");
    assert_eq!(pkgs[0].description, "Read, search, label and draft mail.");
    let variants: Vec<&str> = pkgs[0].variants.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(variants, ["gmail", "gmail_readonly"]);
    assert_eq!(pkgs[1].label, "Google Drive");
    assert_eq!(pkgs[1].variants.len(), 1);

    let none = parse_connectors(&json!([])).expect("valid list");
    assert_eq!(offers(&none, &pkgs), ["gmail", "drive"]);

    let list = parse_connectors(&json!([
        { "name": "drive", "url": "https://drivemcp.googleapis.com/mcp/v1", "oauth": true,
          "status": { "kind": "sign_in_required" }, "tool_count": 4 },
        { "name": "wiki", "url": "https://wiki.example.com/mcp", "header": true,
          "status": { "kind": "connected" }, "tool_count": 3 },
        { "name": "figma", "url": "http://127.0.0.1:3845/mcp", "status": { "kind": "connecting" } },
    ]))
    .expect("valid list");
    assert_eq!(offers(&list, &pkgs), ["gmail"]);
    assert_eq!(package_of(&list[0], &presets), Some("drive"));
    assert_eq!(package_of(&list[1], &presets), None);
    assert!(is_ready_made(&list[0], &presets));
    assert!(!is_ready_made(&list[1], &presets));
    let own: Vec<&str> = own_servers(&list, &presets)
        .into_iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(own, ["wiki", "figma"]);
    assert!(list[1].header && !list[2].header);

    let named = parse_connectors(&json!([
        { "name": "gmail", "url": "https://gmailmcp.googleapis.com/mcp/v1", "scopes": ["a"], "status": { "kind": "connected" } },
        { "name": "mail2", "url": "https://gmailmcp.googleapis.com/mcp/v1", "scopes": ["c"], "status": { "kind": "connected" } },
        { "name": "github", "url": "https://api.githubcopilot.com/mcp/", "status": { "kind": "connected" } },
    ]))
    .expect("valid list");
    assert_eq!(display_name(&named[0], &presets), "Gmail (read only)");
    assert_eq!(display_name(&named[1], &presets), "mail2");
    assert_eq!(shown_name(&named[0], &presets), "Gmail (read only)");
    assert_eq!(shown_name(&named[2], &presets), "Github");
}

#[test]
fn connector_and_server_details_format_status_tools_changed_and_hosts() {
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
    assert_eq!(row_detail(&list[0], false), "30 tools");
    assert_eq!(row_detail(&list[3], false), "Connecting…");

    let changed = parse_connectors(&json!([
        { "name": "gmail", "status": { "kind": "connected" }, "tool_count": 12, "tools_changed": ["search"] },
        { "name": "drive", "status": { "kind": "connected" }, "tool_count": 9, "tools_changed": ["read", "list"] },
        { "name": "github", "status": { "kind": "connected" }, "tool_count": 40, "tools_changed": ["a", "b", "c", "d"] },
    ]))
    .expect("valid list");
    assert_eq!(changed[0].tools_label(), "12 tools (search changed)");
    assert_eq!(changed[1].tools_label(), "9 tools (read and list changed)");
    assert_eq!(changed[2].tools_label(), "40 tools (a and 3 more changed)");
    assert_eq!(row_detail(&changed[0], false), "12 tools (search changed)");

    assert_eq!(host("https://wiki.example.com/mcp"), "wiki.example.com");
    assert_eq!(host("http://127.0.0.1:3845/mcp"), "127.0.0.1:3845");
    assert_eq!(host("not a url"), "not a url");
    let servers = parse_connectors(&json!([
        { "name": "wiki", "url": "https://wiki.example.com/mcp",
          "status": { "kind": "connected" }, "tool_count": 3, "tools_changed": ["search"] },
        { "name": "figma", "url": "http://127.0.0.1:3845/mcp",
          "status": { "kind": "error", "message": "Connection refused" } },
        { "name": "notes", "url": "https://notes.example.com/mcp", "oauth": true,
          "status": { "kind": "sign_in_required", "message": "Sign in." } },
    ]))
    .expect("valid list");
    assert_eq!(
        server_detail(&servers[0], false),
        "3 tools (search changed), wiki.example.com"
    );
    assert_eq!(server_detail(&servers[1], false), "Connection refused");
    assert_eq!(server_detail(&servers[2], false), "notes.example.com");
    assert_eq!(
        server_detail(&servers[2], true),
        "Finish signing in in your browser."
    );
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
    assert!(shows_search(1, "gm"));
    assert!(!shows_search(1, "  "));
}

#[test]
fn client_body_and_key_header_normalize_credentials() {
    assert_eq!(
        client_body(" {\"installed\": {}} "),
        json!({ "client_json": "{\"installed\": {}}" })
    );
    assert_eq!(client_body("abc.apps"), json!({ "client_id": "abc.apps" }));
    assert_eq!(
        client_body("Ov23liABC\n0123secret\n"),
        json!({ "client_id": "Ov23liABC", "client_secret": "0123secret" })
    );
    assert_eq!(client_body("a b c"), json!({ "client_id": "a b c" }));

    for (raw, expected) in [
        ("  sk-123 ", Some("Bearer sk-123")),
        ("Bearer sk-123", Some("Bearer sk-123")),
        ("token abc", Some("token abc")),
        ("Basic dXNlcjpwYXNz", Some("Basic dXNlcjpwYXNz")),
        ("my key", Some("Bearer my key")),
        ("   ", None),
    ] {
        assert_eq!(key_header(raw).as_deref(), expected, "{raw:?}");
    }
}
