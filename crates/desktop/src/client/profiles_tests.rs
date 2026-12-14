use super::*;

#[test]
fn normalize_server_url_enforces_https_for_remote_and_allows_loopback_http() {
    assert_eq!(
        normalize_server_url("rushdino.tail123.ts.net/"),
        Ok("https://rushdino.tail123.ts.net".to_owned())
    );
    assert_eq!(
        normalize_server_url("HTTPS://Box.Tailnet.ts.net:8443/"),
        Ok("https://box.tailnet.ts.net:8443".to_owned())
    );
    assert_eq!(
        normalize_server_url("127.0.0.1:28847"),
        Ok("http://127.0.0.1:28847".to_owned())
    );
    assert_eq!(
        normalize_server_url("http://localhost:28847/"),
        Ok("http://localhost:28847".to_owned())
    );
    assert_eq!(
        normalize_server_url("http://[::1]:28847"),
        Ok("http://[::1]:28847".to_owned())
    );

    assert!(normalize_server_url("").is_err());
    assert!(normalize_server_url("http://rushdino.tail123.ts.net").is_err());
    assert!(normalize_server_url("https://user:pass@rushdino.ts.net").is_err());
    assert!(normalize_server_url("https://rushdino.ts.net/api").is_err());
    assert!(normalize_server_url("https://rushdino.ts.net:0").is_err());
}

#[test]
fn saved_servers_round_trip_deduplicates_remote_and_reuses_local() {
    let dir = std::env::temp_dir().join(format!(
        "rushdino-desktop-profiles-{}",
        uuid::Uuid::new_v4()
    ));
    let path = dir.join("servers.json");

    let mut servers = SavedServers::default();
    let first = servers.upsert_remote(
        "My Railway".to_owned(),
        "https://rushdino.tail.ts.net".to_owned(),
        None,
    );
    assert_eq!(
        servers.active_profile_id.as_deref(),
        Some(first.id.as_str())
    );

    let pin = "WNKUWbITCi4VElLUCLlebaxCTFZAYuuRHMdkQMuSbKA".to_owned();
    let updated = servers.upsert_remote(
        "Railway Prod".to_owned(),
        "https://rushdino.tail.ts.net".to_owned(),
        Some(pin.clone()),
    );
    assert_eq!(updated.id, first.id);
    assert_eq!(updated.cert_sha256.as_deref(), Some(pin.as_str()));
    assert_eq!(servers.profiles.len(), 1);

    let local = servers.ensure_local_at(None);
    assert_eq!(local.kind, ServerKind::Local);
    assert_eq!(servers.ensure_local_at(None).id, local.id);
    assert_eq!(servers.profiles.len(), 2);

    save_saved_servers_to(&path, &servers).expect("save servers");
    let raw = std::fs::read_to_string(&path).expect("read json");
    assert!(!raw.contains("apiSecret"));
    assert!(!raw.contains("api_secret"));

    let loaded = load_saved_servers_from(&path);
    assert_eq!(loaded, servers);

    let mut loaded = loaded;
    assert!(loaded.remove(&local.id));
    assert_eq!(loaded.active_profile_id.as_deref(), Some(first.id.as_str()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn local_approval_requires_recorded_endpoint_and_same_home() {
    let legacy = r#"{ "activeProfileId": "local", "profiles": [
        { "id": "local", "name": "This computer", "kind": "local" }
    ] }"#;
    let mut servers: SavedServers = serde_json::from_str(legacy).unwrap();
    let mut local = servers.active_profile().unwrap().clone();
    assert!(!servers.local_is_confirmed(&local, Some("home-a")));
    local.api_url = Some("http://127.0.0.1:28847".into());
    assert!(!servers.local_is_confirmed(&local, Some("home-a")));
    servers.local_home_id = Some("home-a".into());
    assert!(servers.local_is_confirmed(&local, Some("home-a")));
    assert!(!servers.local_is_confirmed(&local, Some("home-b")));
    assert!(!servers.local_is_confirmed(&local, None));
}
