use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use rushdino_desktop::client::backend::SERVER_BINARY_NAME;
use rushdino_desktop::client::{ApiClient, BackendProcess, Signer};
use rushdino_desktop::models::{ConversationSelection, ConversationSummary};

#[cfg(feature = "visual-snapshot")]
#[gpui::test]
fn open_file_navigates_to_space_page_and_rejects_parent_traversal(cx: &mut gpui::TestAppContext) {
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

    for bad in ["", "abc", "zzzz"] {
        assert!(Signer::decode_hex(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn backend_binary_discovery_resolves_override_bundled_sibling_path_and_install_dirs() {
    let dir = tempfile_dir("rushdino-desktop-backend-test");
    let app_dir = dir.join("App.app").join("Contents");
    let macos_dir = app_dir.join("MacOS");
    let resources_dir = app_dir.join("Resources");
    let path_dir = dir.join("bin");
    let sibling_dir = dir.join("sibling");
    for folder in [&macos_dir, &resources_dir, &path_dir, &sibling_dir] {
        fs::create_dir_all(folder).unwrap();
    }

    let make_exec = |path: &std::path::Path| {
        fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            let mut perms = fs::metadata(path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).unwrap();
        }
    };

    let own_exe = macos_dir.join("RushDino");
    let path_bin = path_dir.join(SERVER_BINARY_NAME);
    let override_bin = dir.join("custom-rushdino");
    for file in [&own_exe, &path_bin, &override_bin] {
        make_exec(file);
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
    make_exec(&res_bin);
    let bundled = BackendProcess::resolve_server_binary_from(
        None,
        Some(&own_exe),
        Some(path_dir.as_os_str()),
        &[],
    )
    .expect("bundled Resources/rushdino should resolve");
    assert_eq!(bundled, res_bin);

    // Sibling layout (e.g. Windows package): server beside desktop executable, no PATH install.
    let sibling_exe = sibling_dir.join(if cfg!(windows) {
        "rushdino-desktop.exe"
    } else {
        "rushdino-desktop"
    });
    let sibling_bin = sibling_dir.join(SERVER_BINARY_NAME);
    make_exec(&sibling_exe);
    make_exec(&sibling_bin);
    let found = BackendProcess::resolve_server_binary_from(None, Some(&sibling_exe), None, &[])
        .expect("the sibling server resolves");
    assert_eq!(found, sibling_bin);

    // Usual install dirs fallback after PATH (Finder / launchd short PATH on Unix).
    #[cfg(unix)]
    {
        use rushdino_desktop::client::backend::usual_install_dirs;

        let home = dir.join("home");
        let local_bin = home.join(".local/bin");
        let install_app_macos = dir.join("InstallApp.app/Contents/MacOS");
        fs::create_dir_all(&local_bin).unwrap();
        fs::create_dir_all(&install_app_macos).unwrap();
        let install_own = install_app_macos.join("RushDino");
        let installed = local_bin.join(SERVER_BINARY_NAME);
        make_exec(&install_own);
        make_exec(&installed);

        let install_dirs = usual_install_dirs(Some(&home));
        assert_eq!(install_dirs[0], local_bin);
        assert!(install_dirs.contains(&std::path::PathBuf::from("/opt/homebrew/bin")));
        let found = BackendProcess::resolve_server_binary_from(
            None,
            Some(&install_own),
            Some(std::ffi::OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin")),
            &install_dirs[..1],
        )
        .expect("the CLI in ~/.local/bin resolves");
        assert_eq!(found, installed);

        // PATH still takes precedence over usual install dirs.
        let found = BackendProcess::resolve_server_binary_from(
            None,
            Some(&install_own),
            Some(path_dir.as_os_str()),
            &install_dirs[..1],
        )
        .expect("PATH resolves");
        assert_eq!(found, path_bin);
    }

    let _ = fs::remove_dir_all(&dir);
    assert!(BackendProcess::free_port().unwrap() > 0);
}

/// The launched server's lifeline: the desktop opts it in and holds stdin open, so the
/// server ends once the desktop's end closes, however the desktop ended.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn server_command_exits_when_desktop_lifeline_stdin_closes() {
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
fn conversation_selection_prefers_desktop_or_first_existing_when_absent() {
    let desktop_only = vec![ConversationSummary {
        id: "desktop".to_owned(),
        title: None,
        owner_id: None,
        source: "desktop".to_owned(),
        kind: "user".to_owned(),
        created_at: None,
        updated_at: None,
        parent_id: None,
    }];
    assert_eq!(
        ConversationSelection::resolve(None, &desktop_only),
        "desktop"
    );
    assert_eq!(
        ConversationSelection::resolve(Some("missing"), &desktop_only),
        "desktop"
    );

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
    let server_bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/debug")
        .join(SERVER_BINARY_NAME);
    if !server_bin.is_file() {
        eprintln!(
            "skipping real-server integration test: {} not built",
            server_bin.display()
        );
        return;
    }

    // Configure only the child before it starts. Other test threads may read the environment.
    let Some(home) = std::env::var_os("RUSHDINO_TEST_LOCAL_CHILD_HOME") else {
        let desktop = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "backend_starts_and_fetches_live_endpoints_with_a_retired_web_section",
                "--nocapture",
            ])
            .env("RUSHDINO_TEST_LOCAL_CHILD_HOME", home.path())
            .env("RUSHDINO_HOME", home.path())
            .env("RUSHDINO_SERVER_BIN", &server_bin)
            .env(
                "RUSHDINO_DESKTOP_SERVERS_PATH",
                desktop.path().join("servers.json"),
            )
            .env_remove("RUSHDINO_URL")
            .env_remove("RUSH_DINO_API_SECRET")
            .status()
            .expect("run isolated local-server test");
        assert!(
            status.success(),
            "isolated local-server test failed: {status}"
        );
        return;
    };
    assert_eq!(std::env::var_os("RUSHDINO_HOME").as_ref(), Some(&home));
    let home = std::path::PathBuf::from(home);

    let occupied_web = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let occupied_port = occupied_web.local_addr().unwrap().port();
    fs::write(
        home.join("config.toml"),
        format!("[web]\nenabled = true\nhost = \"127.0.0.1\"\nport = {occupied_port}\n"),
    )
    .unwrap();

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
        let _agents = api.list_agents().await.expect("GET /api/bots");
        let primary = api.get_main_agent().await.expect("load primary bot");
        assert!(primary.is_main);
        assert_eq!(primary.slug, "main");
        assert_eq!(primary.id, "main");
        let previous_name = primary.name.clone();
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
            .update_agent_name("missing-peer", "Ghost")
            .await
            .expect_err("editing a missing peer must not create one");
        assert_eq!(missing.status_code, Some(404));
        let _profiles = api.list_profiles().await.expect("GET /api/profiles");
        let _config = api.get_config().await.expect("GET /api/config");
        let _creds = api.get_credentials().await.expect("GET /api/credentials");
        let _metrics = api.get_json("/api/metrics").await.expect("GET /api/metrics");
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

#[cfg(target_os = "macos")]
#[test]
fn every_font_resolves_and_rasterizes_nonzero_glyphs() {
    use gpui::PlatformTextSystem as _;

    let text_system = gpui_apple::AppleTextSystem::new();
    text_system
        .add_fonts(rushdino_desktop::platform::fonts::embedded_font_bytes())
        .expect("embedded RushDino fonts should register");

    let mut ui_font_ids = std::collections::HashSet::new();
    let mut display_font_ids = std::collections::HashSet::new();
    let mut tabular_ui_font = rushdino_desktop::platform::fonts::ui_font(gpui::FontWeight::NORMAL);
    tabular_ui_font.features = rushdino_desktop::platform::fonts::ui_tabular_features();

    enum Kind {
        Ui,
        Display,
        Other,
    }

    for (kind, descriptor) in [
        (
            Kind::Ui,
            rushdino_desktop::platform::fonts::ui_font(gpui::FontWeight::NORMAL),
        ),
        (
            Kind::Ui,
            rushdino_desktop::platform::fonts::ui_font(gpui::FontWeight::MEDIUM),
        ),
        (
            Kind::Ui,
            rushdino_desktop::platform::fonts::ui_font(gpui::FontWeight::SEMIBOLD),
        ),
        (
            Kind::Ui,
            rushdino_desktop::platform::fonts::ui_italic_font(),
        ),
        (
            Kind::Display,
            rushdino_desktop::platform::fonts::display_font(gpui::FontWeight::MEDIUM),
        ),
        (
            Kind::Display,
            rushdino_desktop::platform::fonts::display_font(gpui::FontWeight::SEMIBOLD),
        ),
        (Kind::Other, tabular_ui_font),
        (
            Kind::Other,
            rushdino_desktop::platform::fonts::mono_font(gpui::FontWeight::NORMAL),
        ),
        (
            Kind::Other,
            rushdino_desktop::platform::fonts::mono_font(gpui::FontWeight::MEDIUM),
        ),
    ] {
        let font_id = text_system
            .font_id(&descriptor)
            .expect("font family should resolve");
        match kind {
            Kind::Ui => {
                assert!(
                    ui_font_ids.insert(font_id),
                    "each UI face (Regular/Medium/SemiBold/Italic) must resolve to a face of its own"
                );
            }
            Kind::Display => {
                assert!(
                    display_font_ids.insert(font_id),
                    "each display face (Medium/SemiBold) must resolve to a face of its own"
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
