use super::resolve_inspect_path;

#[test]
fn resolves_builtin_aliases() {
    assert_eq!(
        resolve_inspect_path("summary", &[]).unwrap(),
        "/api/system/summary"
    );
    assert_eq!(
        resolve_inspect_path("Prompt-Cache", &[]).unwrap(),
        "/api/metrics/prompt-cache"
    );
    assert_eq!(resolve_inspect_path("logs", &[]).unwrap(), "/api/logs");
    assert_eq!(resolve_inspect_path("mcp", &[]).unwrap(), "/api/mcp/status");
    assert_eq!(
        resolve_inspect_path("profiles", &[]).unwrap(),
        "/api/profiles"
    );
}

#[test]
fn accepts_raw_api_paths_and_appends_encoded_query_params() {
    assert_eq!(
        resolve_inspect_path("/api/traces/abc-123", &[]).unwrap(),
        "/api/traces/abc-123"
    );
    assert_eq!(
        resolve_inspect_path(
            "logs",
            &["level=error".into(), "q=prompt cache & hit".into()]
        )
        .unwrap(),
        "/api/logs?level=error&q=prompt%20cache%20%26%20hit"
    );
    assert_eq!(
        resolve_inspect_path("/api/traces?status=ok", &["limit=10".into()]).unwrap(),
        "/api/traces?status=ok&limit=10"
    );
}

#[test]
fn rejects_invalid_paths_traversals_and_malformed_queries() {
    for bad in [
        "",
        "/healthz",
        "/api/",
        "http://evil.example/api/logs",
        "etc/passwd",
        "/api/../healthz",
        "/api/logs/..",
        "/api/logs\nX-Injected: 1",
        "/api/logs#frag",
        "/api/logs with-space",
    ] {
        assert!(
            resolve_inspect_path(bad, &[]).is_err(),
            "{bad:?} should be rejected"
        );
    }

    for bad_query in ["missing_equals", "=empty_key"] {
        assert!(
            resolve_inspect_path("logs", &[bad_query.into()]).is_err(),
            "{bad_query:?} should be rejected"
        );
    }
}
