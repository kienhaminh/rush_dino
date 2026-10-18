use super::*;

fn manifest(json: &str) -> Result<Manifest> {
    Manifest::parse(json)
}

#[test]
fn accepts_minimal_manifest_without_permissions() {
    let parsed = manifest(r#"{"schema":1,"name":"Music studio","entry":"index.html"}"#).unwrap();
    assert_eq!(parsed.name, "Music studio");
    assert_eq!(parsed.entry, "index.html");
    assert_eq!(parsed.permissions, Permissions::default());
}

#[test]
fn rejects_unknown_schema_fields_and_permissions() {
    for (json, expected) in [
        (
            r#"{"schema":2,"name":"A","entry":"index.html"}"#,
            "schema must be 1",
        ),
        (
            r#"{"schema":1,"name":"","entry":"index.html"}"#,
            "name must be",
        ),
        (
            r#"{"schema":1,"name":"A","entry":"../index.html"}"#,
            "must be relative",
        ),
        (
            r#"{"schema":1,"name":"A","entry":"index.html","extra":true}"#,
            "unknown field",
        ),
        (
            r#"{"schema":1,"name":"A","entry":"index.html","permissions":{"bash":true}}"#,
            "unknown field",
        ),
        (
            r#"{"schema":1,"name":"A","entry":"index.html","permissions":{"network":["*.example.com"]}}"#,
            "plain host name",
        ),
        (
            r#"{"schema":1,"name":"A","entry":"index.html","permissions":{"network":["http://example.com"]}}"#,
            "plain host name",
        ),
        (
            r#"{"schema":1,"name":"A","entry":"index.html","permissions":{"network":["localhost"]}}"#,
            "plain host name",
        ),
        ("not json", "studio.json is invalid"),
    ] {
        match manifest(json) {
            Err(AppError::Validation(message)) => {
                assert!(message.contains(expected), "{json}: {message}")
            }
            other => panic!("{json} should be refused, got {other:?}"),
        }
    }
}

#[test]
fn normalizes_network_domains() {
    let parsed = manifest(
        r#"{"schema":1,"name":"A","entry":"index.html","permissions":{"network":["CDN.jsdelivr.net","cdn.jsdelivr.net","api.example.com"]}}"#,
    )
    .unwrap();
    assert_eq!(
        parsed.permissions.network,
        vec!["api.example.com", "cdn.jsdelivr.net"]
    );
}

#[test]
fn widening_is_any_domain_outside_the_approved_set() {
    let approved = Permissions {
        network: vec!["a.example.com".into(), "b.example.com".into()],
    };
    assert!(Permissions::default().within(&approved));
    assert!(Permissions {
        network: vec!["b.example.com".into()]
    }
    .within(&approved));
    assert!(!Permissions {
        network: vec!["c.example.com".into()]
    }
    .within(&approved));
    assert_eq!(
        approved
            .union(&Permissions {
                network: vec!["c.example.com".into(), "a.example.com".into()]
            })
            .network,
        vec!["a.example.com", "b.example.com", "c.example.com"]
    );
}

#[test]
fn policy_is_sandboxed_and_offline_without_network() {
    let policy = Permissions::default().content_security_policy();
    assert!(policy.starts_with("sandbox allow-scripts;"));
    assert!(policy.contains("connect-src 'none'"));
    assert!(policy.contains("frame-src 'none'"));
    assert!(policy.contains("form-action 'none'"));
    assert!(!policy.contains("https://"));
}

#[test]
fn policy_admits_only_approved_domains() {
    let policy = Permissions {
        network: vec!["cdn.jsdelivr.net".into()],
    }
    .content_security_policy();
    assert!(policy.contains("connect-src https://cdn.jsdelivr.net;"));
    assert!(policy.contains("script-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net;"));
}

#[test]
fn bundle_paths_are_plain_relative_segments() {
    for ok in ["index.html", "src/app.js", "assets/icon-1.svg"] {
        assert!(validate_path(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "/index.html",
        "../x",
        "a//b",
        "a/./b",
        ".hidden",
        "a/.git/config",
        "a\\b",
        "a b.js",
        "a%2e.js",
    ] {
        assert!(validate_path(bad).is_err(), "{bad:?}");
    }
}
