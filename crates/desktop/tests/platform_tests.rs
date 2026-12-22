use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use rushdino_desktop::client::backend::SERVER_BINARY_NAME;
use rushdino_desktop::client::{ApiClient, BackendProcess, Credential, Signer};
use rushdino_desktop::models::{
    ConversationSelection, ConversationSummary, ConversationUpdates, InputRequest, QuotaCredits,
    QuotaWindow, SubscriptionMetrics,
};

#[cfg(feature = "visual-snapshot")]
#[gpui::test]
fn a_file_opens_as_a_page_of_the_main_window(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;
    use rushdino_desktop::state::{AppState, NavSection};
    use rushdino_desktop::views::file_page::{FilePlace, FileRequest};

    let state = cx.update(|app| app.new(|_| AppState::new_idle()));
    let asked = |cx: &mut gpui::TestAppContext, path: &str| {
        cx.update(|app| {
            state.update(app, |state, cx| {
                state.open_file("space", path, cx);
                state.file_request.take()
            })
        })
    };
    let Some(FileRequest::Open(place)) = asked(cx, "Notes.md") else {
        panic!("a document opens as a page");
    };
    assert_eq!(
        (place.path.as_str(), place.from),
        ("Notes.md", NavSection::Chat)
    );
    cx.update(|app| {
        assert!(app.windows().is_empty(), "no window of its own");
        state.update(app, |state, _| {
            assert_eq!(state.active_section, NavSection::Spaces);
            state.file_page = Some(place.clone());
        });
    });
    // The same file again stays as it is; another one still goes Back to the chat.
    assert_eq!(asked(cx, "Notes.md"), None);
    assert_eq!(
        asked(cx, "Theme.song"),
        Some(FileRequest::Open(FilePlace {
            path: "Theme.song".into(),
            ..place
        }))
    );
    // The file has the window without the sidebar, which every other page keeps.
    cx.update(|app| {
        state.update(app, |state, cx| {
            state.navigate(NavSection::Chat, cx);
            assert!(state.sidebar.visible());
            state.navigate(NavSection::Spaces, cx);
            assert!(!state.sidebar.visible());
            state.navigate(NavSection::Chat, cx);
            assert!(state.sidebar.visible());
        })
    });
    // A path that leaves the Space opens nothing.
    assert_eq!(asked(cx, "../secrets.md"), None);
}

#[test]
fn signer_canonical_covers_query_and_matches_expected_hmac() {
    let secret =
        Signer::decode_hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
            .expect("valid secret hex");
    assert_eq!(secret.len(), 32);

    // API version 3: the signature covers the query string, so a changed query breaks it.
    let canonical_with_query = Signer::canonical_message(
        1_700_000_000,
        "nonce123",
        "GET",
        "/api/conversations/desktop/updates?cursor=abc&limit=50",
        b"",
    );
    assert_eq!(
        canonical_with_query,
        "1700000000:nonce123:GET:/api/conversations/desktop/updates?cursor=abc&limit=50:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let canonical_no_query = Signer::canonical_message(
        1_700_000_000,
        "nonce123",
        "GET",
        "/api/conversations/desktop/updates",
        b"",
    );
    assert_ne!(canonical_with_query, canonical_no_query);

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
        "/api/conversations/desktop/updates?cursor=abd",
        b"",
        1_700_000_000,
        "nonce123",
    );
    assert_ne!(h1, h2);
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
fn conversation_updates_and_input_requests_deserialize() {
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
            "epochId": "epoch-1"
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
            assert_eq!(state.unwrap().epoch_id.as_deref(), Some("epoch-1"));
        }
        ConversationUpdates::Delta { .. } => panic!("expected snapshot"),
    }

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
        rushdino_desktop::state::SettingsSectionKind::Server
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
        &[],
    )
    .expect("should find PATH rushdino without picking own executable");
    assert_eq!(found, path_bin);

    // Override wins over everything when executable.
    let overridden = BackendProcess::resolve_server_binary_from(
        Some(override_bin.clone()),
        Some(&own_exe),
        Some(path_dir.as_os_str()),
        &[],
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
        &[],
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
    let own_exe = dir.join(if cfg!(windows) {
        "rushdino-desktop.exe"
    } else {
        "rushdino-desktop"
    });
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
    let found = BackendProcess::resolve_server_binary_from(None, Some(&own_exe), None, &[])
        .expect("the sibling server resolves");
    assert_eq!(found, sibling);
    let _ = fs::remove_dir_all(&dir);
}

/// An app opened from the Finder gets launchd's short PATH: the CLI that `install.sh` put in
/// `~/.local/bin` is still found there, after PATH.
#[cfg(unix)]
#[test]
fn backend_binary_discovery_finds_the_cli_in_the_usual_install_folders() {
    use rushdino_desktop::client::backend::usual_install_dirs;

    let dir = tempfile_dir("rushdino-desktop-install-dirs-test");
    let home = dir.join("home");
    let local_bin = home.join(".local/bin");
    let path_dir = dir.join("path");
    let app_macos = dir.join("RushDino.app/Contents/MacOS");
    for folder in [&local_bin, &path_dir, &app_macos] {
        fs::create_dir_all(folder).unwrap();
    }
    let own_exe = app_macos.join("RushDino");
    let installed = local_bin.join(SERVER_BINARY_NAME);
    for file in [&own_exe, &installed] {
        fs::write(file, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let install_dirs = usual_install_dirs(Some(&home));
    assert_eq!(install_dirs[0], local_bin);
    assert!(install_dirs.contains(&std::path::PathBuf::from("/opt/homebrew/bin")));
    let found = BackendProcess::resolve_server_binary_from(
        None,
        Some(&own_exe),
        Some(std::ffi::OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin")),
        &install_dirs[..1],
    )
    .expect("the CLI in ~/.local/bin resolves");
    assert_eq!(found, installed);

    // A rushdino on PATH still comes first.
    let on_path = path_dir.join(SERVER_BINARY_NAME);
    fs::write(&on_path, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&on_path, fs::Permissions::from_mode(0o755)).unwrap();
    let found = BackendProcess::resolve_server_binary_from(
        None,
        Some(&own_exe),
        Some(path_dir.as_os_str()),
        &install_dirs[..1],
    )
    .expect("PATH resolves");
    assert_eq!(found, on_path);
    let _ = fs::remove_dir_all(&dir);
}

/// The launched server's lifeline: the desktop opts it in and holds stdin open, so the
/// server ends once the desktop's end closes, however the desktop ended.
#[cfg(all(unix, not(target_os = "macos")))]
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
    // Environment changes stay in this test-only process and never inspect the caller's secret.
    if std::env::var_os("RUSHDINO_TEST_LOCAL_CHILD").is_none() {
        let desktop = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "backend_starts_and_fetches_live_endpoints_with_a_retired_web_section",
                "--nocapture",
            ])
            .env("RUSHDINO_TEST_LOCAL_CHILD", "1")
            .env(
                "RUSHDINO_DESKTOP_SERVERS_PATH",
                desktop.path().join("servers.json"),
            )
            .env_remove("RUSHDINO_URL")
            .env_remove("RUSH_DINO_API_SECRET")
            .env_remove("RUSHDINO_HOME")
            .env_remove("RUSHDINO_SERVER_BIN")
            .status()
            .expect("run isolated local-server test");
        assert!(
            status.success(),
            "isolated local-server test failed: {status}"
        );
        return;
    }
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
        #[cfg(target_os = "macos")]
        prev_url: Option<std::ffi::OsString>,
        #[cfg(target_os = "macos")]
        prev_secret: Option<std::ffi::OsString>,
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
                #[cfg(target_os = "macos")]
                {
                    match &self.prev_url {
                        Some(v) => std::env::set_var("RUSHDINO_URL", v),
                        None => std::env::remove_var("RUSHDINO_URL"),
                    }
                    match &self.prev_secret {
                        Some(v) => std::env::set_var("RUSH_DINO_API_SECRET", v),
                        None => std::env::remove_var("RUSH_DINO_API_SECRET"),
                    }
                }
            }
            let _ = fs::remove_dir_all(&self.home);
        }
    }

    let _guard = EnvGuard {
        prev_home: std::env::var_os("RUSHDINO_HOME"),
        prev_bin: std::env::var_os("RUSHDINO_SERVER_BIN"),
        #[cfg(target_os = "macos")]
        prev_url: std::env::var_os("RUSHDINO_URL"),
        #[cfg(target_os = "macos")]
        prev_secret: std::env::var_os("RUSH_DINO_API_SECRET"),
        home: home.clone(),
    };
    unsafe {
        std::env::set_var("RUSHDINO_HOME", &home);
        std::env::set_var("RUSHDINO_SERVER_BIN", &server_bin);
        #[cfg(target_os = "macos")]
        {
            std::env::remove_var("RUSHDINO_URL");
            std::env::remove_var("RUSH_DINO_API_SECRET");
        }
    }

    #[cfg(target_os = "macos")]
    struct LocalServerFixture(std::process::Child);
    #[cfg(target_os = "macos")]
    impl Drop for LocalServerFixture {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    #[cfg(target_os = "macos")]
    let mut fixture = {
        let api_port = BackendProcess::free_port().unwrap();
        fs::write(home.join("config.toml"), format!("host = \"127.0.0.1\"\nport = {api_port}\n[web]\nenabled = true\nhost = \"127.0.0.1\"\nport = {occupied_port}\n")).unwrap();
        let child = std::process::Command::new(&server_bin)
            .args(["start", "--foreground"])
            .env("RUSHDINO_HOME", &home)
            .env_remove("RUSHDINO_HOST")
            .env_remove("RUSHDINO_PORT")
            .env_remove("RUSHDINO_URL")
            .env_remove("RUSH_DINO_API_SECRET")
            .env_remove("RUSHDINO_PARENT_LIFELINE")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("start disposable foreground CLI");
        LocalServerFixture(child)
    };

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        #[cfg(not(target_os = "macos"))]
        let (mut backend, health) = {
        // `BackendProcess::free_port` releases its port before the server binds it, so on a busy
        // machine another process can take it in between; only that bind failure is retried.
        let mut attempts = 0;
        loop {
            attempts += 1;
            // Exercise the app-owned fallback directly: this test must never install a native
            // service on the host running the test suite.
            match BackendProcess::start_app_bound(&server_bin).await {
                Ok(started) => break started,
                Err(err)
                    if attempts < 3 && format!("{err:#}").contains("Address already in use") =>
                {
                    eprintln!("retrying backend start after a port race: {err:#}");
                }
                Err(err) => panic!(
                    "managed backend should start with an old [web] section on a busy port: {err:#}"
                ),
            }
        }
        };
        #[cfg(target_os = "macos")]
        let (mut backend, health) = {
            let mut found = None;
            for _ in 0..200 {
                if let Some(url) = BackendProcess::discover_local().await {
                    found = Some(url);
                    break;
                }
                if let Some(status) = fixture.0.try_wait().unwrap() {
                    panic!("disposable foreground CLI exited before discovery: {status}");
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            let url = found.expect("disposable foreground CLI did not become discoverable");
            let home_id = BackendProcess::local_identity().expect("local home identity");
            BackendProcess::connect_existing_local(&url, &home_id).await
                .expect("connect to disposable foreground CLI")
        };
        assert_eq!(health.status, "ok");

        let api = ApiClient::with_credential(backend.base_url.clone(), backend.credential.clone());
        let _agents = api.list_agents().await.expect("GET /api/agents");
        let face =
            serde_json::json!({ "shape": "triangle", "expression": "happy", "color": "red" });
        let primary = api.get_main_agent().await.expect("load primary bot");
        assert!(primary.is_main);
        assert_eq!(primary.slug, "main");
        uuid::Uuid::parse_str(&primary.id).expect("Main has a UUID");
        api.update_agent_avatar(&primary.id, &face)
            .await
            .expect("save Dino's avatar");
        let dino = api.get_main_agent().await.expect("read back Dino's avatar");
        assert_eq!(dino.avatar.as_ref(), Some(&face));
        let previous_name = dino.name.clone();
        let renamed = api.rename_main_bot("Nova").await.expect("rename main bot");
        assert_eq!(renamed.id, primary.id);
        assert_eq!(renamed.name, "Nova");
        assert_eq!(
            api.get_main_agent()
                .await
                .expect("GET renamed main bot")
                .name,
            "Nova"
        );
        api.rename_main_bot(&previous_name)
            .await
            .expect("restore main bot name");
        assert_eq!(
            api.get_main_agent()
                .await
                .expect("GET restored main bot")
                .name,
            previous_name
        );
        let missing = api
            .update_agent_avatar("missing-peer", &face)
            .await
            .expect_err("editing a missing peer must not create one");
        assert_eq!(missing.status_code, Some(404));
        upload_round_trip(&api).await;
        space_round_trip(&api, &home).await;
        device_round_trip(&backend.base_url, &api, &backend.credential).await;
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
        #[cfg(target_os = "macos")]
        {
            assert!(fixture.0.try_wait().unwrap().is_none(), "stopping the desktop backend stopped the independent CLI");
            drop(backend);
            assert!(fixture.0.try_wait().unwrap().is_none(), "dropping the desktop backend stopped the independent CLI");
        }
    });
    drop(occupied_web);
}

/// Device keys against the real server: a connect code registers a new desktop once, the
/// operator secret moves an old desktop to a key of its own, and revoking stops a key at once.
async fn device_round_trip(base_url: &str, operator: &ApiClient, operator_credential: &Credential) {
    use rushdino_desktop::client::pairing::{connect_with_code, register_device_key};

    let made: serde_json::Value = operator
        .post_json("/api/devices/connect-codes", Some(&serde_json::json!({})))
        .await
        .expect("POST /api/devices/connect-codes");
    let token = made["token"].as_str().expect("a token").to_owned();

    let connected = connect_with_code(base_url, &token, None, "Live laptop")
        .await
        .expect("a connect code registers this desktop");
    assert!(connected.credential.is_device());
    let laptop = ApiClient::with_credential(base_url, connected.credential.clone());
    assert!(laptop.uses_device_key());
    laptop
        .get_config()
        .await
        .expect("the device key signs requests");
    let reused = connect_with_code(base_url, &token, None, "Second laptop")
        .await
        .expect_err("a connect code works once");
    assert!(reused.contains("can't be used"), "{reused}");
    assert!(!reused.contains("connect_code_invalid"), "{reused}");

    let upgraded = register_device_key(base_url, operator_credential, "Old desktop")
        .await
        .expect("the operator secret registers a key");
    let old_desktop = ApiClient::with_credential(base_url, upgraded);
    old_desktop.get_config().await.expect("the new key works");

    let listed = laptop
        .get_json("/api/devices")
        .await
        .expect("GET /api/devices");
    let devices = listed["devices"].as_array().expect("a device list");
    assert_eq!(devices.len(), 2);
    let laptop_id = devices
        .iter()
        .find(|d| d["current"] == serde_json::Value::Bool(true))
        .and_then(|d| d["id"].as_str())
        .expect("the caller is marked current")
        .to_owned();

    let _: serde_json::Value = operator
        .post_json(
            &format!("/api/devices/{laptop_id}/revoke"),
            Some(&serde_json::json!({})),
        )
        .await
        .expect("revoke the laptop");
    let refused = laptop
        .get_config()
        .await
        .expect_err("a revoked key stops working");
    assert_eq!(refused.status_code, Some(401));
    assert_eq!(refused.code.as_deref(), Some("device_unknown"));
    old_desktop
        .get_config()
        .await
        .expect("other devices keep working");
}

/// Chat uploads go to the server, while imports remain in the desktop folder.
async fn upload_round_trip(api: &ApiClient) {
    let local = tempfile_dir("rushdino-desktop-live-upload");
    let folder = local.join("Brief");
    std::fs::create_dir_all(folder.join("refs")).unwrap();
    std::fs::write(folder.join("refs/notes.md"), "# Notes").unwrap();
    let big: Vec<u8> = (0..2_300_000u32).map(|n| (n % 253) as u8).collect();
    let photo = local.join("photo.bin");
    std::fs::write(&photo, &big).unwrap();

    let paths = api
        .upload_chat_attachments(vec![folder.clone(), photo.clone()])
        .await
        .expect("chat upload");
    assert_eq!(paths.len(), 2, "{paths:?}");
    assert!(paths[0].ends_with("/work/uploads/Brief"), "{paths:?}");
    assert_eq!(
        std::fs::read(std::path::Path::new(&paths[1])).unwrap(),
        big,
        "the server holds the same bytes"
    );

    let space = api.personal_space().await.expect("open My Space");
    assert!(space.is_personal());
    let placed = api
        .import_local_space(&space.id, "", &[photo])
        .await
        .expect("Space import");
    assert_eq!(placed, vec!["photo.bin".to_owned()]);
    let back = fs::read(api.local_space_path(&space.id, &placed[0]).unwrap()).unwrap();
    assert_eq!(back, big);
    let _ = std::fs::remove_dir_all(&local);
}

async fn space_round_trip(api: &ApiClient, home: &std::path::Path) {
    use rushdino_desktop::models::song::Song;
    use rushdino_desktop::models::spaces::{FileKind, NewFileKind};

    let folder = home.canonicalize().unwrap().join("space");
    let space = api.personal_space().await.unwrap();
    assert_eq!(api.list_spaces().await.unwrap(), vec![space.clone()]);
    assert_eq!(std::path::Path::new(&space.path), folder);
    api.space_new_folder(&space.id, "", "notes")
        .await
        .expect("create folder");
    api.space_new_file(&space.id, "notes", "Plan.md", NewFileKind::Doc)
        .await
        .expect("create doc");
    api.space_new_file(&space.id, "", "Theme.song", NewFileKind::Song)
        .await
        .expect("create song");
    api.space_new_file(&space.id, "", "App.canvas", NewFileKind::Canvas)
        .await
        .expect("create canvas");

    let tree = api.space_tree(&space.id).await.expect("GET tree");
    let kind = |path: &str| tree.entries.iter().find(|e| e.path == path).map(|e| e.kind);
    assert_eq!(kind("notes"), Some(FileKind::Folder));
    assert_eq!(kind("notes/Plan.md"), Some(FileKind::Doc));
    assert_eq!(kind("Theme.song"), Some(FileKind::Song));
    assert_eq!(kind("App.canvas"), Some(FileKind::Canvas));

    // A doc saves, and a save against an old version is refused.
    let doc = api
        .space_read_file(&space.id, "notes/Plan.md")
        .await
        .expect("GET file");
    assert!(
        doc.file.modified_at.is_some(),
        "the desktop reads the file version inside `file`"
    );
    let saved = api
        .space_write_file(
            &space.id,
            "notes/Plan.md",
            "# Plan\n".to_owned(),
            doc.file.modified_at.clone(),
        )
        .await
        .expect("PUT file");
    assert!(
        saved.get("modifiedAt").and_then(|v| v.as_str()).is_some(),
        "{saved}"
    );
    let stale = api
        .space_write_file(
            &space.id,
            "notes/Plan.md",
            "# Old\n".to_owned(),
            Some("2000-01-01T00:00:00.000Z".to_owned()),
        )
        .await
        .expect_err("a stale save is refused");
    assert_eq!(stale.status_code, Some(409));

    // A new song is a RushDino song the window can read and write back.
    let song_file = api
        .space_read_file(&space.id, "Theme.song")
        .await
        .expect("GET song");
    let mut song =
        Song::parse(song_file.file.content.as_deref().unwrap_or("")).expect("template parses");
    if !song.tracks.is_empty() {
        song.set_track_mute(0, true);
    }
    api.space_write_file(
        &space.id,
        "Theme.song",
        song.to_text(),
        song_file.file.modified_at,
    )
    .await
    .expect("PUT song");

    let canvas = api
        .space_canvas(&space.id, "App.canvas")
        .await
        .expect("GET canvas");
    assert_eq!(canvas.path, "App.canvas");

    let opened = api
        .space_open_file(&space.id, "App.canvas")
        .await
        .expect("POST files/open");
    assert!(!opened.file.conversation_id.is_empty());
    let detail = api
        .space_file_detail(&space.id, "App.canvas")
        .await
        .expect("GET files/detail");
    assert_eq!(detail.file.id, opened.file.id);

    api.space_presence(&space.id).await.expect("GET presence");
    api.space_delete_entry(&space.id, "notes/Plan.md")
        .await
        .expect("DELETE entries");
    let moved = folder.with_extension("moved");
    fs::rename(&folder, &moved).unwrap();
    api.space_tree(&space.id)
        .await
        .expect_err("folder moved after registration");
    assert!(!folder.exists());
    assert!(moved.join("Theme.song").is_file());
    assert!(
        !home.join("space-files").exists(),
        "backend created a second file root"
    );
    let _ = fs::remove_dir_all(moved);
}

#[cfg(target_os = "macos")]
#[test]
fn embedded_fonts_register_layout_and_rasterize_nonzero_glyphs() {
    use gpui::PlatformTextSystem as _;

    let text_system = gpui_apple::AppleTextSystem::new();
    text_system
        .add_fonts(rushdino_desktop::fonts::embedded_font_bytes())
        .expect("embedded RushDino fonts should register");

    let mut ui_font_ids = std::collections::HashSet::new();
    let mut display_font_ids = std::collections::HashSet::new();
    let mut tabular_ui_font = rushdino_desktop::fonts::ui_font(gpui::FontWeight::NORMAL);
    tabular_ui_font.features = rushdino_desktop::fonts::ui_tabular_features();

    enum Kind {
        Ui,
        Display,
        Other,
    }

    for (kind, descriptor) in [
        (
            Kind::Ui,
            rushdino_desktop::fonts::ui_font(gpui::FontWeight::NORMAL),
        ),
        (
            Kind::Ui,
            rushdino_desktop::fonts::ui_font(gpui::FontWeight::MEDIUM),
        ),
        (
            Kind::Ui,
            rushdino_desktop::fonts::ui_font(gpui::FontWeight::SEMIBOLD),
        ),
        (Kind::Ui, rushdino_desktop::fonts::ui_italic_font()),
        (
            Kind::Display,
            rushdino_desktop::fonts::display_font(gpui::FontWeight::MEDIUM),
        ),
        (
            Kind::Display,
            rushdino_desktop::fonts::display_font(gpui::FontWeight::SEMIBOLD),
        ),
        (Kind::Other, tabular_ui_font),
        (
            Kind::Other,
            rushdino_desktop::fonts::mono_font(gpui::FontWeight::NORMAL),
        ),
        (
            Kind::Other,
            rushdino_desktop::fonts::mono_font(gpui::FontWeight::MEDIUM),
        ),
    ] {
        let font_id = text_system
            .font_id(&descriptor)
            .expect("embedded font family should resolve");
        match kind {
            Kind::Ui => {
                assert!(
                    ui_font_ids.insert(font_id),
                    "each Inter UI font face (Regular/Medium/SemiBold/Italic) must resolve to a distinct face"
                );
            }
            Kind::Display => {
                assert!(
                    display_font_ids.insert(font_id),
                    "each Inter Display font face (Medium/SemiBold) must resolve to a distinct face"
                );
                assert!(
                    !ui_font_ids.contains(&font_id),
                    "Inter Display must resolve distinctly from Inter"
                );
            }
            Kind::Other => {}
        }

        for (sample, probe_ch) in [("RushDino", 'R'), ("Tiếng Việt — ế ộ ử ắ ữ", 'ế')]
        {
            let glyph_id = text_system
                .glyph_for_char(font_id, probe_ch)
                .unwrap_or_else(|| panic!("font should contain glyph for '{probe_ch}'"));

            let line = text_system.layout_line(
                sample,
                gpui::px(14.0),
                &[gpui::FontRun {
                    font_id,
                    len: sample.len(),
                }],
            );
            assert!(line.width > gpui::px(0.0), "line width should be > 0");
            assert!(
                !line.runs.is_empty(),
                "line layout should produce glyph runs"
            );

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
}

fn tempfile_dir(prefix: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&path).unwrap();
    path
}
