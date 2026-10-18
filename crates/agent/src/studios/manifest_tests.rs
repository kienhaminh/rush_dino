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
        ..Permissions::default()
    };
    assert!(Permissions::default().within(&approved));
    assert!(Permissions {
        network: vec!["b.example.com".into()],
        ..Permissions::default()
    }
    .within(&approved));
    assert!(!Permissions {
        network: vec!["c.example.com".into()],
        ..Permissions::default()
    }
    .within(&approved));
    assert_eq!(
        approved
            .union(&Permissions {
                network: vec!["c.example.com".into(), "a.example.com".into()],
                ..Permissions::default()
            })
            .network,
        vec!["a.example.com", "b.example.com", "c.example.com"]
    );
}

#[test]
fn bridge_permissions_default_off_and_widen_when_asked() {
    let parsed = manifest(
        r#"{"schema":1,"name":"A","entry":"index.html","permissions":{"storage":true,"agent":true}}"#,
    )
    .unwrap();
    assert!(parsed.permissions.storage);
    assert!(parsed.permissions.agent);

    let none = Permissions::default();
    assert!(!none.storage && !none.agent);
    let storage = Permissions {
        storage: true,
        ..Permissions::default()
    };
    let agent = Permissions {
        agent: true,
        ..Permissions::default()
    };
    assert!(!storage.within(&none), "storage widens");
    assert!(!agent.within(&storage), "agent widens");
    assert!(none.within(&storage), "dropping storage narrows");
    let both = storage.union(&agent);
    assert!(both.storage && both.agent);
    assert!(storage.within(&both) && agent.within(&both));
}

#[test]
fn approved_sets_stored_before_bridge_fields_still_parse() {
    let stored: Permissions = serde_json::from_str(r#"{"network":["a.example.com"]}"#).unwrap();
    assert!(!stored.storage && !stored.agent);
    let empty: Permissions = serde_json::from_str("{}").unwrap();
    assert_eq!(empty, Permissions::default());
}

#[test]
fn accepts_declared_actions() {
    let parsed = manifest(
        r#"{"schema":1,"name":"A","entry":"index.html","actions":[
            {"name":"addTrack","description":"Add a track","input":{"type":"object","properties":{"name":{"type":"string"}}}},
            {"name":"clear"}
        ]}"#,
    )
    .unwrap();
    assert_eq!(parsed.actions.len(), 2);
    assert_eq!(parsed.actions[0].name, "addTrack");
    assert_eq!(
        parsed.actions[0].description.as_deref(),
        Some("Add a track")
    );
    assert_eq!(parsed.actions[0].input["type"], "object");
    assert_eq!(
        parsed.actions[1].input,
        serde_json::json!({"type": "object"})
    );
    assert!(parsed.action("clear").is_some());
    assert!(parsed.action("missing").is_none());
}

#[test]
fn rejects_malformed_actions() {
    let many: Vec<String> = (0..41).map(|i| format!(r#"{{"name":"a{i}"}}"#)).collect();
    let many = format!(
        r#"{{"schema":1,"name":"A","entry":"index.html","actions":[{}]}}"#,
        many.join(",")
    );
    for json in [
        r#"{"schema":1,"name":"A","entry":"index.html","actions":[{"name":""}]}"#,
        r#"{"schema":1,"name":"A","entry":"index.html","actions":[{"name":"add track"}]}"#,
        r#"{"schema":1,"name":"A","entry":"index.html","actions":[{"name":"1add"}]}"#,
        r#"{"schema":1,"name":"A","entry":"index.html","actions":[{"name":"a"},{"name":"a"}]}"#,
        r#"{"schema":1,"name":"A","entry":"index.html","actions":[{"name":"a","run":"x"}]}"#,
        r#"{"schema":1,"name":"A","entry":"index.html","actions":[{"name":"a","input":{"type":"string"}}]}"#,
        r#"{"schema":1,"name":"A","entry":"index.html","actions":[{"name":"a","input":3}]}"#,
        &many,
    ] {
        assert!(manifest(json).is_err(), "{json} should be refused");
    }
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
        ..Permissions::default()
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

#[test]
fn project_files_is_read_or_readwrite() {
    let parse = |access: &str| {
        manifest(&format!(
            r#"{{"schema":1,"name":"A","entry":"index.html","permissions":{{"projectFiles":{access}}}}}"#
        ))
    };
    assert_eq!(
        parse(r#""read""#).unwrap().permissions.project_files,
        Some(ProjectFiles::Read)
    );
    assert_eq!(
        parse(r#""readwrite""#).unwrap().permissions.project_files,
        Some(ProjectFiles::ReadWrite)
    );
    for refused in [r#""write""#, r#""READ""#, "true", r#""""#] {
        assert!(parse(refused).is_err(), "{refused} should be refused");
    }
    assert_eq!(
        manifest(r#"{"schema":1,"name":"A","entry":"index.html"}"#)
            .unwrap()
            .permissions
            .project_files,
        None
    );
}

#[test]
fn project_files_widens_from_none_to_read_to_readwrite() {
    let at = |access| Permissions {
        project_files: access,
        ..Permissions::default()
    };
    let none = at(None);
    let read = at(Some(ProjectFiles::Read));
    let readwrite = at(Some(ProjectFiles::ReadWrite));
    assert!(!read.within(&none), "read widens");
    assert!(!readwrite.within(&read), "readwrite widens read");
    assert!(read.within(&readwrite), "read narrows readwrite");
    assert!(none.within(&read));
    assert_eq!(
        read.union(&readwrite).project_files,
        readwrite.project_files
    );
    assert_eq!(none.union(&read).project_files, read.project_files);
    assert_eq!(
        serde_json::to_value(&readwrite).unwrap()["projectFiles"],
        "readwrite"
    );
    assert!(serde_json::to_value(&none)
        .unwrap()
        .get("projectFiles")
        .is_none());
}
