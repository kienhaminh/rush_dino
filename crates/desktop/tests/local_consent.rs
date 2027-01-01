//! Native consent flow against a disposable, recording local server.
//! Run from crates/desktop: cargo test --features visual-snapshot --test local_consent
#[cfg(target_os = "macos")]
mod native {
    use gpui::{AppContext as _, VisualTestAppContext};
    use rushdino_desktop::{
        client::{BackendProcess, ServerKind},
        state::{AppState, ServerStatus},
        theme::assets::RushAssets,
    };
    use std::{
        io::{Read, Write},
        net::TcpListener,
        path::Path,
        process::Command,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        time::{Duration, Instant},
    };

    fn wait(
        cx: &mut VisualTestAppContext,
        condition: impl Fn(&mut VisualTestAppContext) -> bool,
        label: &str,
    ) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            cx.run_until_parked();
            if condition(cx) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {label}");
            cx.advance_clock(Duration::from_millis(200));
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn child(root: &Path) {
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(
            home.join("config.toml"),
            format!("host = \"127.0.0.1\"\nport = {port}\n"),
        )
        .unwrap();
        std::fs::write(
            home.join("credentials.toml"),
            format!("api_secret = \"{}\"\n", "ab".repeat(32)),
        )
        .unwrap();
        let home_id = BackendProcess::local_identity().unwrap();
        let mut cx = VisualTestAppContext::with_asset_source(
            gpui_platform::current_platform(false),
            Arc::new(RushAssets),
        );
        let state = cx.update(|app| app.new(AppState::new));
        // The first discovery times out while the fixture is not yet accepting connections.
        let initial = Instant::now() + Duration::from_millis(800);
        while Instant::now() < initial {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        cx.update(|app| {
            let s = state.read(app);
            assert!(matches!(s.server_status, ServerStatus::Unconfigured));
            assert!(s.local_discovered.is_none());
        });
        let auth_count = Arc::new(AtomicUsize::new(0));
        let reject = Arc::new(AtomicBool::new(true));
        let count = auth_count.clone();
        let reject_request = reject.clone();
        std::thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let count = count.clone();
                let reject = reject_request.clone();
                let home_id = home_id.clone();
                std::thread::spawn(move || {
                    let mut socket = socket;
                    let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut data = [0u8; 8192];
                    let Ok(n) = socket.read(&mut data) else {
                        return;
                    };
                    let request = String::from_utf8_lossy(&data[..n]);
                    let path = request.split_whitespace().nth(1).unwrap_or("");
                    let (status, body, header) = if path == "/healthz" {
                        (
                            "200 OK",
                            "{\"status\":\"ok\",\"service\":\"rushdino\",\"apiVersion\":3}",
                            String::new(),
                        )
                    } else if path == "/api/config" {
                        count.fetch_add(1, Ordering::SeqCst);
                        if reject.load(Ordering::SeqCst) {
                            ("401 Unauthorized", "{}", String::new())
                        } else {
                            ("200 OK", "{}", format!("X-RushDino-Home-Id: {home_id}\r\n"))
                        }
                    } else {
                        ("200 OK", "{}", String::new())
                    };
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{header}\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(response.as_bytes());
                });
            }
        });
        wait(
            &mut cx,
            |cx| cx.update(|app| state.read(app).local_discovered.is_some()),
            "late discovery",
        );
        cx.update(|app| {
            let s = state.read(app);
            assert!(matches!(s.server_status, ServerStatus::Unconfigured));
            assert!(s.active_server.is_none());
        });
        assert_eq!(
            auth_count.load(Ordering::SeqCst),
            0,
            "discovery authenticated before consent"
        );
        assert!(!root.join("servers.json").exists());
        // The same action as the local-server button. A rejected credential leaves the chooser intact.
        cx.update(|app| state.update(app, |s, cx| s.use_local_server(cx)));
        wait(
            &mut cx,
            |cx| cx.update(|app| state.read(app).last_error.is_some()),
            "failed authentication",
        );
        cx.update(|app| {
            let s = state.read(app);
            assert!(matches!(s.server_status, ServerStatus::Unconfigured));
            assert!(s.active_server.is_none());
        });
        assert!(
            !root.join("servers.json").exists(),
            "failed auth saved consent"
        );
        assert_eq!(auth_count.load(Ordering::SeqCst), 1);
        reject.store(false, Ordering::SeqCst);
        cx.update(|app| state.update(app, |s, cx| s.use_local_server(cx)));
        wait(
            &mut cx,
            |cx| cx.update(|app| state.read(app).server_status.is_ready()),
            "approved connection",
        );
        cx.update(|app| {
            let s = state.read(app);
            assert_eq!(
                s.active_server.as_ref().map(|server| server.kind),
                Some(ServerKind::Local)
            );
            assert!(s.saved_servers.local_home_id.is_some());
        });
        assert!(auth_count.load(Ordering::SeqCst) >= 2);
        assert!(root.join("servers.json").exists());

        // The saved address was approved, but the CLI now uses a different port.
        let next_port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        std::fs::write(home.join("config.toml"), format!("port = {next_port}\n")).unwrap();
        cx.update(|app| state.update(app, |s, cx| s.boot(cx)));
        wait(
            &mut cx,
            |cx| {
                cx.update(|app| {
                    let s = state.read(app);
                    s.show_server_connect
                        && s.active_server.is_none()
                        && s.server_status == ServerStatus::Unconfigured
                })
            },
            "chooser after the saved local endpoint changed",
        );
    }

    pub fn run() {
        let mut args = std::env::args_os().skip(1);
        if args.next().as_deref() == Some(std::ffi::OsStr::new("--consent-fixture")) {
            child(Path::new(&args.next().expect("fixture directory")));
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let status = Command::new(std::env::current_exe().unwrap())
            .arg("--consent-fixture")
            .arg(root)
            .env("RUSHDINO_HOME", root.join("home"))
            .env("RUSHDINO_DESKTOP_SERVERS_PATH", root.join("servers.json"))
            .env("RUSHDINO_DESKTOP_DEV_STATE", root.join("dev-state.json"))
            .env_remove("RUSHDINO_URL")
            .env_remove("RUSH_DINO_API_SECRET")
            .status()
            .unwrap();
        assert!(status.success(), "consent test child failed");
    }
}
#[cfg(target_os = "macos")]
fn main() {
    native::run();
}
#[cfg(not(target_os = "macos"))]
fn main() {}
