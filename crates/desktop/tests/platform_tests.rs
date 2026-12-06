use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use rushdino_desktop::client::backend::SERVER_BINARY_NAME;
use rushdino_desktop::client::{ApiClient, BackendProcess, Signer};
use rushdino_desktop::models::{
    AgentListResponse, ConversationSelection, ConversationSummary, ConversationUpdates,
    InputRequest, QuotaCredits, QuotaWindow, SpaceView, SubscriptionMetrics,
};

#[test]
fn signer_canonical_strips_query_and_matches_expected_hmac() {
    let secret = Signer::decode_hex(
        "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
    )
    .expect("valid secret hex");
    assert_eq!(secret.len(), 32);

    let canonical_with_query = Signer::canonical_message(
        1_700_000_000,
        "nonce123",
        "GET",
        "/api/conversations/desktop/updates?cursor=abc&limit=50",
        b"",
    );
    let canonical_no_query = Signer::canonical_message(
        1_700_000_000,
        "nonce123",
        "GET",
        "/api/conversations/desktop/updates",
        b"",
    );
    assert_eq!(canonical_with_query, canonical_no_query);
    assert_eq!(
        canonical_with_query,
        "1700000000:nonce123:GET:/api/conversations/desktop/updates:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );

    let h1 = Signer::authorization_with_params(
        &secret,
        "GET",
        "/api/conversations/desktop/updates?cursor=abc",
        b"",
        1_700_000_000,
        "nonce123",
    );
    let h2 = Signer::authorization_with_params(
        &secret,
        "GET",
        "/api/conversations/desktop/updates",
        b"",
        1_700_000_000,
        "nonce123",
    );
    assert_eq!(h1, h2);
    assert!(h1.starts_with("HMAC-SHA256 1700000000.nonce123."));
    assert!(!h1.contains('='));
}

#[test]
fn signer_decode_hex_rejects_empty_odd_and_non_hex() {
    assert!(Signer::decode_hex("").is_err());
    assert!(Signer::decode_hex("abc").is_err());
    assert!(Signer::decode_hex("zzzz").is_err());
}

#[test]
fn signer_random_secret_hex_is_64_lowercase_hex_chars() {
    let a = Signer::random_secret_hex();
    let b = Signer::random_secret_hex();
    assert_eq!(a.len(), 64);
    assert_ne!(a, b);
    assert!(a.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
}

#[test]
fn agent_summary_deserializes_space_id_and_space_lead_variants() {
    let payload = r#"{
        "items": [
            {
                "id": "builder",
                "name": "Builder",
                "emoji": "🔨",
                "workspace": "/tmp/agents/builder",
                "description": "Builds code",
                "inboxEnabled": true,
                "dataCapable": false,
                "spaceId": "build",
                "spaceLead": true,
                "mood": "focused",
                "pendingInboxCount": 2,
                "pendingApprovalCount": 0,
                "consecutiveFailures": 0,
                "failingRunIds": []
            },
            {
                "id": "researcher",
                "name": "Researcher",
                "space_id": "research",
                "is_space_lead": true
            }
        ]
    }"#;

    let parsed: AgentListResponse = serde_json::from_str(payload).expect("valid AgentListResponse");
    assert_eq!(parsed.items.len(), 2);
    assert_eq!(parsed.items[0].space_id.as_deref(), Some("build"));
    assert!(parsed.items[0].space_lead);
    assert_eq!(parsed.items[1].space_id.as_deref(), Some("research"));
    assert!(parsed.items[1].space_lead);
}

#[test]
fn subscription_metrics_deserializes_credits_and_computes_is_using_credits() {
    let payload = r#"{
        "profileId": "prof-1",
        "profileName": "Claude Max",
        "provider": "anthropic",
        "planType": "max",
        "status": "available",
        "windows": [
            {
                "id": "anthropic.five_hour",
                "label": "5-hour",
                "usedPercent": 45.0,
                "windowDurationMins": 300,
                "resetsAt": "2026-11-29T15:00:00Z"
            },
            {
                "id": "anthropic.seven_day",
                "label": "7-day",
                "usedPercent": 100.0,
                "windowDurationMins": 10080,
                "resetsAt": "2026-12-03T00:00:00Z"
            }
        ],
        "credits": {
            "hasCredits": true,
            "unlimited": false,
            "balance": 12.5,
            "used": 7.5,
            "limit": 20.0,
            "unit": "usd"
        }
    }"#;

    let sub: SubscriptionMetrics =
        serde_json::from_str(payload).expect("valid SubscriptionMetrics");
    assert!(sub.is_using_credits());
    assert_eq!(sub.min_remaining_percent(), Some(0.0));
    assert_eq!(sub.split_quota(), Some((55.0, 0.0)));
    assert_eq!(
        sub.credits.as_ref().and_then(|c| c.remaining_percent()),
        Some(62.5)
    );

    let not_exhausted = SubscriptionMetrics {
        windows: vec![QuotaWindow {
            id: "anthropic.seven_day".to_owned(),
            label: "7-day".to_owned(),
            used_percent: 80.0,
            window_duration_mins: Some(10080),
            resets_at: None,
        }],
        ..sub.clone()
    };
    assert!(!not_exhausted.is_using_credits());

    let no_credits = SubscriptionMetrics {
        credits: Some(QuotaCredits {
            has_credits: false,
            unlimited: false,
            balance: Some(0.0),
            used: Some(20.0),
            limit: Some(20.0),
            unit: Some("usd".to_owned()),
        }),
        ..sub
    };
    assert!(!no_credits.is_using_credits());
}

#[test]
fn conversation_updates_and_space_view_deserialize() {
    let snap = r#"{
        "kind": "snapshot",
        "id": "desktop",
        "cursor": "cur-1",
        "messages": [
            {
                "message": {
                    "id": "m1",
                    "role": "assistant",
                    "content": "hello",
                    "created_at": "2026-11-29T12:00:00Z"
                },
                "order": {
                    "createdAtText": "2026-11-29T12:00:00Z",
                    "stream": 0,
                    "position": "42"
                }
            }
        ],
        "olderCursor": null,
        "state": {
            "activeRun": null,
            "pendingInputRequests": [],
            "latestMetrics": {
                "model": "claude-sonnet-4-6",
                "promptTokens": 100,
                "completionTokens": 50,
                "cacheReadTokens": 25,
                "contextTokens": 500,
                "limitTokens": 1000
            }
        }
    }"#;

    let updates: ConversationUpdates = serde_json::from_str(snap).expect("valid snapshot");
    match updates {
        ConversationUpdates::Snapshot {
            cursor,
            messages,
            state,
            ..
        } => {
            assert_eq!(cursor, "cur-1");
            assert_eq!(messages.len(), 1);
            assert_eq!(messages[0].order.row_id(), 42);
            let metrics = state.unwrap().latest_metrics.unwrap();
            assert_eq!(metrics.cache_hit_ratio(), Some(0.25));
            assert_eq!(metrics.context_fraction(), Some(0.5));
        }
        ConversationUpdates::Delta { .. } => panic!("expected snapshot"),
    }

    let space_json = r#"{
        "id": "build",
        "version": "0.4.0",
        "description": "Build Space",
        "installed": true,
        "enabled": true,
        "screens": [{"id": "board", "label": "Board", "route": "/spaces/build", "icon": "folder"}],
        "leadBot": "architect",
        "bots": [{"id": "architect", "name": "Architect", "lead": true}],
        "error": null
    }"#;
    let space: SpaceView = serde_json::from_str(space_json).expect("valid SpaceView");
    assert_eq!(space.lead_bot.as_deref(), Some("architect"));
    assert_eq!(space.bots.len(), 1);
    assert!(space.bots[0].lead);

    let input_req_json = r#"{
        "requestId": "req-1",
        "sessionId": "sess-1",
        "conversationId": "desktop",
        "payload": {
            "spec": {
                "title": "Choose a target",
                "fields": []
            }
        }
    }"#;
    let req: InputRequest = serde_json::from_str(input_req_json).expect("valid InputRequest");
    assert_eq!(req.request_id, "req-1");
    assert_eq!(req.payload.spec.title, "Choose a target");
    let legacy_section: rushdino_desktop::state::SettingsSectionKind =
        serde_json::from_str("\"security\"").expect("legacy security section alias");
    assert_eq!(
        legacy_section,
        rushdino_desktop::state::SettingsSectionKind::General
    );

    let convs = vec![ConversationSummary {
        id: "desktop".to_owned(),
        title: None,
        owner_id: None,
        source: "desktop".to_owned(),
        kind: "user".to_owned(),
        created_at: None,
        updated_at: None,
        parent_id: None,
    }];
    assert_eq!(ConversationSelection::resolve(None, &convs), "desktop");
    assert_eq!(
        ConversationSelection::resolve(Some("missing"), &convs),
        "desktop"
    );
}

#[test]
fn backend_binary_discovery_avoids_own_exe_and_honors_override() {
    let dir = tempfile_dir("rushdino-desktop-backend-test");
    let app_dir = dir.join("App.app").join("Contents");
    let macos_dir = app_dir.join("MacOS");
    let resources_dir = app_dir.join("Resources");
    let path_dir = dir.join("bin");
    fs::create_dir_all(&macos_dir).unwrap();
    fs::create_dir_all(&resources_dir).unwrap();
    fs::create_dir_all(&path_dir).unwrap();

    let own_exe = macos_dir.join("RushDino");
    let path_bin = path_dir.join(SERVER_BINARY_NAME);
    let override_bin = dir.join("custom-rushdino");

    fs::write(&own_exe, "#!/bin/sh\nexit 0\n").unwrap();
    fs::write(&path_bin, "#!/bin/sh\nexit 0\n").unwrap();
    fs::write(&override_bin, "#!/bin/sh\nexit 0\n").unwrap();

    #[cfg(unix)]
    for file in [&own_exe, &path_bin, &override_bin] {
        let mut perms = fs::metadata(file).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(file, perms).unwrap();
    }

    // Without Resources/rushdino, MacOS/rushdino resolves to own_exe on case-insensitive APFS
    // and must be skipped in favor of PATH's rushdino.
    let found = BackendProcess::resolve_server_binary_from(
        None,
        Some(&own_exe),
        Some(path_dir.as_os_str()),
    )
    .expect("should find PATH rushdino without picking own executable");
    assert_eq!(found, path_bin);

    // Override wins over everything when executable.
    let overridden = BackendProcess::resolve_server_binary_from(
        Some(override_bin.clone()),
        Some(&own_exe),
        Some(path_dir.as_os_str()),
    )
    .expect("override should resolve");
    assert_eq!(overridden, override_bin);

    // Resources/rushdino wins over PATH.
    let res_bin = resources_dir.join(SERVER_BINARY_NAME);
    fs::write(&res_bin, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&res_bin).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&res_bin, perms).unwrap();
    }
    let bundled = BackendProcess::resolve_server_binary_from(
        None,
        Some(&own_exe),
        Some(path_dir.as_os_str()),
    )
    .expect("bundled Resources/rushdino should resolve");
    assert_eq!(bundled, res_bin);

    let _ = fs::remove_dir_all(&dir);
    assert!(BackendProcess::free_port().unwrap() > 0);
}

/// The Windows package: `rushdino-desktop.exe` with the server beside it, no PATH install.
#[test]
fn backend_binary_discovery_finds_the_server_beside_the_desktop_executable() {
    let dir = tempfile_dir("rushdino-desktop-sibling-test");
    fs::create_dir_all(&dir).unwrap();
    let own_exe = dir.join(if cfg!(windows) { "rushdino-desktop.exe" } else { "rushdino-desktop" });
    let sibling = dir.join(SERVER_BINARY_NAME);
    for file in [&own_exe, &sibling] {
        fs::write(file, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            let mut perms = fs::metadata(file).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(file, perms).unwrap();
        }
    }
    let found = BackendProcess::resolve_server_binary_from(None, Some(&own_exe), None)
        .expect("the sibling server resolves");
    assert_eq!(found, sibling);
    let _ = fs::remove_dir_all(&dir);
}

/// The launched server's lifeline: the desktop opts it in and holds stdin open, so the
/// server ends once the desktop's end closes, however the desktop ended.
#[cfg(unix)]
#[test]
fn launched_server_holds_a_lifeline_the_desktop_keeps_open() {
    use std::time::{Duration, Instant};

    let dir = tempfile_dir("rushdino-desktop-lifeline-test");
    fs::create_dir_all(&dir).unwrap();
    let fake_server = dir.join("rushdino");
    // Exits 3 without the opt-in; otherwise blocks until stdin reaches EOF.
    fs::write(
        &fake_server,
        "#!/bin/sh\n[ \"$RUSHDINO_PARENT_LIFELINE\" = 1 ] || exit 3\ncat >/dev/null\nexit 0\n",
    )
    .unwrap();
    let mut perms = fs::metadata(&fake_server).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&fake_server, perms).unwrap();

    let mut child = BackendProcess::server_command(&fake_server, 1, "00")
        .spawn()
        .expect("spawn fake server");
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        child.try_wait().unwrap().is_none(),
        "server did not hold the lifeline open: {:?}",
        child.try_wait()
    );

    drop(child.stdin.take());
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("server kept running after the lifeline closed");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "{status}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn conversation_selection_prefers_first_existing_when_desktop_absent() {
    let existing = vec![
        ConversationSummary {
            id: "web-conv-1".to_owned(),
            title: Some("First web chat".to_owned()),
            owner_id: Some("local".to_owned()),
            source: "session".to_owned(),
            kind: "user".to_owned(),
            created_at: None,
            updated_at: None,
            parent_id: None,
        },
        ConversationSummary {
            id: "web-conv-2".to_owned(),
            title: None,
            owner_id: None,
            source: "desktop".to_owned(),
            kind: "user".to_owned(),
            created_at: None,
            updated_at: None,
            parent_id: None,
        },
    ];
    assert_eq!(
        ConversationSelection::resolve(None, &existing),
        "web-conv-1"
    );
    assert_eq!(
        ConversationSelection::resolve(Some("missing"), &existing),
        "web-conv-1"
    );
    assert_eq!(
        ConversationSelection::resolve(Some("web-conv-2"), &existing),
        "web-conv-2"
    );
}

#[test]
fn backend_starts_and_fetches_live_endpoints_with_a_retired_web_section() {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let server_bin = manifest_dir
        .join("../..")
        .join("target/debug")
        .join(SERVER_BINARY_NAME);
    if !server_bin.is_file() {
        eprintln!(
            "skipping real-server integration test: {} not built",
            server_bin.display()
        );
        return;
    }

    let occupied_web = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let occupied_port = occupied_web.local_addr().unwrap().port();
    let home = tempfile_dir("rushdino-desktop-live-e2e");
    fs::write(
        home.join("config.toml"),
        format!("[web]\nenabled = true\nhost = \"127.0.0.1\"\nport = {occupied_port}\n"),
    )
    .unwrap();

    struct EnvGuard {
        prev_home: Option<std::ffi::OsString>,
        prev_bin: Option<std::ffi::OsString>,
        home: std::path::PathBuf,
    }
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            unsafe {
                match &self.prev_home {
                    Some(v) => std::env::set_var("RUSHDINO_HOME", v),
                    None => std::env::remove_var("RUSHDINO_HOME"),
                }
                match &self.prev_bin {
                    Some(v) => std::env::set_var("RUSHDINO_SERVER_BIN", v),
                    None => std::env::remove_var("RUSHDINO_SERVER_BIN"),
                }
            }
            let _ = fs::remove_dir_all(&self.home);
        }
    }

    let _guard = EnvGuard {
        prev_home: std::env::var_os("RUSHDINO_HOME"),
        prev_bin: std::env::var_os("RUSHDINO_SERVER_BIN"),
        home: home.clone(),
    };
    unsafe {
        std::env::set_var("RUSHDINO_HOME", &home);
        std::env::set_var("RUSHDINO_SERVER_BIN", &server_bin);
    }

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let (mut backend, health) = BackendProcess::start()
            .await
            .expect("managed backend should start with an old [web] section on a busy port");
        assert_eq!(health.status, "ok");

        let api = ApiClient::new(backend.base_url.clone(), &backend.secret_hex)
            .expect("valid backend secret");
        let _agents = api.list_agents().await.expect("GET /api/agents");
        let face = serde_json::json!({ "shape": "triangle", "expression": "happy", "color": "red" });
        api.update_agent_avatar("main", &face).await.expect("save Dino's avatar");
        let dino = api.get_main_agent().await.expect("read back Dino's avatar");
        assert_eq!(dino.avatar.as_ref(), Some(&face));
        let missing = api.update_agent_avatar("missing-peer", &face).await
            .expect_err("editing a missing peer must not create one");
        assert_eq!(missing.status_code, Some(404));
        let _spaces = api.list_spaces().await.expect("GET /api/spaces");
        let catalog = api
            .list_space_catalog()
            .await
            .expect("GET /api/spaces/catalog");
        assert!(!catalog.is_empty(), "bundled space catalog should load");
        let _profiles = api.list_profiles().await.expect("GET /api/profiles");
        let _config = api.get_config().await.expect("GET /api/config");
        let _creds = api.get_credentials().await.expect("GET /api/credentials");
        let _usage = api
            .get_provider_usage()
            .await
            .expect("GET /api/providers/usage");
        if health.chat_ready == Some(true) {
            let convs = api
                .list_conversations()
                .await
                .expect("GET /api/conversations");
            let conv_id = convs
                .items
                .first()
                .map(|c| c.id.as_str())
                .unwrap_or(ConversationSelection::DESKTOP_DEFAULT_ID);
            let _updates = api
                .conversation_updates(conv_id, None)
                .await
                .expect("GET /api/conversations/:id/updates");
        } else {
            let err = api
                .list_conversations()
                .await
                .expect_err("empty home without provider returns 502 for conversations");
            assert_eq!(err.status_code, Some(502));
        }

        backend.stop();
    });
    drop(occupied_web);
}

#[cfg(target_os = "macos")]
#[test]
fn embedded_fonts_register_layout_and_rasterize_nonzero_glyphs() {
    use gpui::PlatformTextSystem as _;

    let text_system = gpui_apple::AppleTextSystem::new();
    text_system
        .add_fonts(rushdino_desktop::fonts::embedded_font_bytes())
        .expect("embedded RushDino fonts should register");

    for descriptor in [
        rushdino_desktop::fonts::ui_font(gpui::FontWeight::NORMAL),
        rushdino_desktop::fonts::ui_font(gpui::FontWeight::MEDIUM),
        rushdino_desktop::fonts::ui_font(gpui::FontWeight::SEMIBOLD),
        rushdino_desktop::fonts::mono_font(gpui::FontWeight::NORMAL),
        rushdino_desktop::fonts::mono_font(gpui::FontWeight::MEDIUM),
    ] {
        let font_id = text_system
            .font_id(&descriptor)
            .expect("embedded font family should resolve");
        let glyph_id = text_system
            .glyph_for_char(font_id, 'R')
            .expect("font should contain glyph for 'R'");

        let line = text_system.layout_line(
            "RushDino",
            gpui::px(14.0),
            &[gpui::FontRun { font_id, len: 8 }],
        );
        assert!(line.width > gpui::px(0.0), "line width should be > 0");
        assert!(!line.runs.is_empty(), "line layout should produce glyph runs");

        let params = gpui::RenderGlyphParams {
            font_id,
            glyph_id,
            font_size: gpui::px(14.0),
            subpixel_variant: gpui::Point::default(),
            scale_factor: 2.0,
            is_emoji: false,
            subpixel_rendering: false,
            dilation: 0,
        };
        let bounds = text_system
            .glyph_raster_bounds(&params)
            .expect("raster bounds should compute");
        assert!(
            bounds.size.width.0 > 0 && bounds.size.height.0 > 0,
            "glyph raster bounds must be non-empty"
        );
        let (bitmap_size, bytes) = text_system
            .rasterize_glyph(&params, bounds)
            .expect("glyph should rasterize");
        assert!(bitmap_size.width.0 > 0 && bitmap_size.height.0 > 0);
        assert!(
            bytes.iter().any(|&b| b > 0),
            "rasterized glyph bitmap must contain non-zero alpha pixels"
        );
    }
}

fn tempfile_dir(prefix: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&path).unwrap();
    path
}
