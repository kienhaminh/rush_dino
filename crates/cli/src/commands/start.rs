use rushdino_common::{init, AppConfig, AppError, CredentialsConfig, Result};

pub async fn run(foreground: bool) -> Result<()> {
    init::ensure_rushdino_dir()?;

    if foreground {
        println!("Running in foreground mode...");
        return rushdino_server::run_server().await;
    }

    let config = AppConfig::load()?;
    let home = init::default_home_dir();
    let log_path = home.join("logs/rushdino.log");

    println!("\n🦕 Starting RushDino Server");
    println!("🌐 API Endpoint: http://{}:{}", config.host, config.port);
    let credentials =
        CredentialsConfig::load_from_path(&home.join("credentials.toml"))?.with_env_fallbacks();
    println!(
        "🧠 Provider profiles: {}; model selection: {}",
        config.profiles.len(),
        super::configure::selection_summary(&config, &credentials)
    );

    let binary =
        std::env::current_exe().map_err(|e| AppError::Agent(format!("cannot find binary: {e}")))?;

    let manager = crate::service::detect()?;
    manager.install_and_start(
        binary.to_str().unwrap_or("rushdino"),
        log_path.to_str().unwrap_or(""),
    )?;

    println!("\n🚀 RushDino started as system service!");
    if config.web.enabled {
        println!("Web UI: http://{}:{}", config.web.host, config.web.port);
        for host in &config.web.allowed_hosts {
            println!("        https://{host}/");
        }
    }
    println!("Log: {}", log_path.display());
    Ok(())
}
