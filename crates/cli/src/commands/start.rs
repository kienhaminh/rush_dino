use rushdino_common::{config::TlsMode, init, AppConfig, AppError, Result};

/// Serialize desktop service registration for this data home. The server owns a separate
/// lifetime lock; this lock only protects the short install/start operation.
pub fn desktop_service() -> Result<()> {
    let home = init::ensure_rushdino_dir()?;
    let _lock = lock_desktop_service(&home)?;
    let config = AppConfig::load()?;
    let credentials_path = home.join("credentials.toml");
    let secret =
        rushdino_common::config::CredentialsConfig::ensure_api_secret_at(&credentials_path)?;
    let secret_hex = if hex::decode(&secret).is_ok() {
        secret
    } else {
        hex::encode(secret)
    };
    let scheme = match config.security.tls_mode {
        TlsMode::Native => "https",
        TlsMode::Proxy => "http",
    };
    let host = match config.host.as_str() {
        "0.0.0.0" | "::" | "127.0.0.1" | "localhost" => "127.0.0.1",
        "::1" => "[::1]",
        _ => {
            return Err(AppError::Validation(
                "local service must listen on a loopback or wildcard address".into(),
            ));
        }
    };
    let home_id = rushdino_common::server_lifetime::home_id(&home)?;
    let manager = crate::service::detect()?;
    if !manager.is_running() {
        if let Some(reason) = legacy_database_blocker(&config.db_path) {
            println!("{}", serde_json::json!({ "blocked_reason": reason }));
            return Ok(());
        }
        let binary = std::env::current_exe()
            .map_err(|e| AppError::Agent(format!("cannot find binary: {e}")))?;
        let log = home.join("logs/rushdino.log");
        if let Err(error) =
            manager.install_and_start(&binary.to_string_lossy(), &log.to_string_lossy())
        {
            eprintln!("Local user service unavailable: {error}");
            println!("{}", serde_json::json!({ "unavailable": true }));
            return Ok(());
        }
    }
    println!(
        "{}",
        serde_json::json!({ "base_url": format!("{scheme}://{host}:{}", config.port), "secret_hex": secret_hex, "home_id": home_id })
    );
    Ok(())
}

fn lock_desktop_service(home: &std::path::Path) -> Result<std::fs::File> {
    let service_dir = home.join("service");
    std::fs::create_dir_all(&service_dir)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(service_dir.join("desktop-start.lock"))?;
    lock.lock()
        .map_err(|e| AppError::Agent(format!("cannot lock desktop service startup: {e}")))?;
    Ok(lock)
}

/// Old servers predate the home lock. Refuse an uncertain migration instead of starting
/// another scheduler. An existing managed service is authenticated separately by Desktop.
fn legacy_database_blocker(db: &std::path::Path) -> Option<&'static str> {
    if !db.is_absolute() {
        return Some("Cannot safely verify a relative database path. Configure an absolute database path before starting the local service.");
    }
    match db.try_exists() {
        Ok(false) => return None,
        Ok(true) => {}
        Err(_) => return Some("Cannot inspect the configured database path. Check access and close older RushDino servers before retrying."),
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        classify_legacy_probe(run_lsof(db))
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let result = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(db);
        classify_windows_probe(result)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        Some("Cannot verify whether an older RushDino server is using this data on this platform. Close older Desktop windows and servers, then start the service with `rushdino start` and retry.")
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_lsof(db: &std::path::Path) -> std::io::Result<std::process::Output> {
    #[cfg(target_os = "macos")]
    const PATHS: &[&str] = &["/usr/sbin/lsof"];
    #[cfg(target_os = "linux")]
    const PATHS: &[&str] = &["/usr/sbin/lsof", "/usr/bin/lsof", "/sbin/lsof", "/bin/lsof"];
    for path in PATHS {
        match std::process::Command::new(path)
            .args(["-t", "--"])
            .arg(db)
            .output()
        {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            result => return result,
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "lsof unavailable",
    ))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn classify_legacy_probe(output: std::io::Result<std::process::Output>) -> Option<&'static str> {
    match output {
            Ok(output) if !output.stdout.is_empty() => Some("The local data is open by another process. Close older RushDino Desktop windows and servers, then retry."),
            Ok(output) if output.stderr.is_empty() && matches!(output.status.code(), Some(0 | 1)) => None,
            _ => Some("Could not verify whether an older RushDino server has the local data open. Close older Desktop windows and servers, then retry."),
        }
}

#[cfg(windows)]
fn classify_windows_probe(result: std::io::Result<std::fs::File>) -> Option<&'static str> {
    match result {
        Ok(_) => None,
        Err(error) if error.raw_os_error() == Some(32) => Some("The local data is open by another process. Close older RushDino Desktop windows and servers, then retry."),
        Err(_) => Some("Could not verify whether an older RushDino server has the local data open. Close older Desktop windows and servers, then retry."),
    }
}

/// `api_secret` is the operator secret taken from the environment for a foreground server;
/// `parent_lifeline` makes that server shut down once its parent's end of stdin closes.
pub async fn run(
    foreground: bool,
    api_secret: Option<String>,
    parent_lifeline: bool,
) -> Result<()> {
    init::ensure_rushdino_dir()?;

    if foreground {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "info".into()),
            )
            .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
            .try_init();
        println!("Running in foreground mode...");
        if parent_lifeline {
            rushdino_server::parent_lifeline::watch_stdin();
        }
        return rushdino_server::run_server(api_secret).await;
    }

    let config = AppConfig::load()?;
    let home = init::default_home_dir();
    let log_path = home.join("logs/rushdino.log");

    let scheme = match config.security.tls_mode {
        TlsMode::Native => "https",
        TlsMode::Proxy => "http",
    };
    println!("\n🦕 Starting RushDino Server");
    println!(
        "🌐 API Endpoint: {scheme}://{}:{}",
        config.host, config.port
    );
    println!("🧠 Provider profiles: {}", config.profiles.len());

    let binary =
        std::env::current_exe().map_err(|e| AppError::Agent(format!("cannot find binary: {e}")))?;

    let manager = crate::service::detect()?;
    manager.install_and_start(
        binary.to_str().unwrap_or("rushdino"),
        log_path.to_str().unwrap_or(""),
    )?;

    println!("\n🚀 RushDino started as system service!");
    println!("Log: {}", log_path.display());
    Ok(())
}

#[cfg(test)]
mod desktop_service_tests {
    use super::*;

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn legacy_probe_rejects_active_and_ambiguous_owners() {
        use std::os::unix::process::ExitStatusExt;
        let output = |code: i32, stdout: &[u8], stderr: &[u8]| std::process::Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: stdout.to_vec(),
            stderr: stderr.to_vec(),
        };
        assert!(classify_legacy_probe(Ok(output(1, b"", b""))).is_none());
        assert!(classify_legacy_probe(Ok(output(0, b"123\n", b""))).is_some());
        assert!(classify_legacy_probe(Ok(output(1, b"", b"permission denied"))).is_some());
        assert!(classify_legacy_probe(Err(std::io::Error::other("missing probe"))).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn windows_probe_detects_a_shared_database_handle() {
        let home = tempfile::tempdir().unwrap();
        let db = home.path().join("data.db");
        std::fs::write(&db, b"data").unwrap();
        assert!(legacy_database_blocker(&db).is_none());
        let owner = std::fs::File::open(&db).unwrap();
        assert!(legacy_database_blocker(&db).is_some());
        drop(owner);
        assert!(legacy_database_blocker(&db).is_none());
        assert!(classify_windows_probe(Err(std::io::Error::from_raw_os_error(5))).is_some());
    }

    #[test]
    fn registration_worker() {
        let Some(home) = std::env::var_os("RUSHDINO_TEST_REGISTRATION_HOME") else {
            return;
        };
        let home = std::path::PathBuf::from(home);
        let _guard = lock_desktop_service(&home).unwrap();
        let marker = home.join("fake-running-service");
        if !marker.exists() {
            std::thread::sleep(std::time::Duration::from_millis(150));
            std::fs::write(&marker, b"first installation").unwrap();
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(home.join("registrations"))
                .unwrap();
            use std::io::Write as _;
            writeln!(file, "registered").unwrap();
        }
    }

    #[test]
    fn simultaneous_registrations_and_upgrade_reuse_running_service() {
        let home = tempfile::tempdir().unwrap();
        let launch = || {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "commands::start::desktop_service_tests::registration_worker",
                ])
                .env("RUSHDINO_TEST_REGISTRATION_HOME", home.path())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        };
        let mut first = launch();
        let mut second = launch();
        assert!(first.wait().unwrap().success());
        assert!(second.wait().unwrap().success());
        assert!(launch().wait().unwrap().success());
        assert_eq!(
            std::fs::read_to_string(home.path().join("registrations"))
                .unwrap()
                .lines()
                .count(),
            1
        );
    }
}
