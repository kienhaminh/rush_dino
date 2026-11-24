use rushdino_common::{init, AppConfig, AppError, Result};

/// `api_secret` is the operator secret taken from the environment for a foreground server.
pub async fn run(foreground: bool, api_secret: Option<String>) -> Result<()> {
    init::ensure_rushdino_dir()?;

    if foreground {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "info".into()),
            )
            .try_init();
        println!("Running in foreground mode...");
        let spaces: Vec<std::sync::Arc<dyn rushdino_space::Space>> = vec![std::sync::Arc::new(
            rushdino_space_coding::CodingSpace::new(),
        )];
        return rushdino_server::run_server(api_secret, spaces).await;
    }

    let config = AppConfig::load()?;
    let home = init::default_home_dir();
    let log_path = home.join("logs/rushdino.log");

    println!("\n🦕 Starting RushDino Server");
    println!("🌐 API Endpoint: http://{}:{}", config.host, config.port);
    println!("🧠 Provider profiles: {}", config.profiles.len());

    let binary =
        std::env::current_exe().map_err(|e| AppError::Agent(format!("cannot find binary: {e}")))?;

    let manager = crate::service::detect()?;
    manager.install_and_start(
        binary.to_str().unwrap_or("rushdino"),
        log_path.to_str().unwrap_or(""),
    )?;

    println!("\n🚀 RushDino started as system service!");
    if config.web.enabled {
        println!("Web UI: run `rushdino open` (`rushdino open --tailnet --print` for a link to use on another device)");
    }
    println!("Log: {}", log_path.display());
    Ok(())
}
