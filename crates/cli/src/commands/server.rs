//! `rushdino start|stop|restart|status` — server lifecycle and health inspection.
use rushdino_common::{AppError, CredentialsConfig, Result, init};
use serde_json::{Value, json};
use tracing_subscriber::EnvFilter;

use crate::{
    client::ApiClient,
    constants::{DEFAULT_LOG_FILTER, LOG_REL_PATH},
    service,
};

pub async fn start(foreground: bool, api_secret: Option<String>) -> Result<()> {
    let home = init::ensure_rushdino_dir()?;
    if foreground {
        init_tracing();
        return rushdino_server::run_server(api_secret).await;
    }

    let _ = CredentialsConfig::ensure_api_secret_at(&home.join("credentials.toml"))?;
    let binary = std::env::current_exe()
        .map_err(|e| AppError::Agent(format!("cannot determine rushdino binary path: {e}")))?;
    let log = home.join(LOG_REL_PATH);
    let working_dir = dirs::home_dir().unwrap_or_else(|| home.clone());

    let mgr = service::detect()?;
    mgr.install_and_start(
        &binary.display().to_string(),
        &log.display().to_string(),
        &working_dir,
        &home,
    )?;
    println!("RushDino service started ({})", mgr.status_line());
    Ok(())
}

pub async fn dev(fresh: bool, api_secret: Option<String>) -> Result<()> {
    let _home = init::ensure_rushdino_dir()?;
    init_tracing();
    rushdino_server::run_dev(api_secret, fresh).await
}

pub fn stop() -> Result<()> {
    let mgr = service::detect()?;
    mgr.stop()?;
    println!("RushDino service stopped");
    Ok(())
}

pub async fn restart() -> Result<()> {
    let mgr = service::detect()?;
    let _ = mgr.stop();
    start(false, None).await
}

pub async fn status(url_override: Option<&str>, as_json: bool) -> Result<()> {
    let service_info = service::detect()
        .ok()
        .map(|mgr| (mgr.is_running(), mgr.status_line()));

    let client = ApiClient::from_config(url_override)?;
    let health = client.get_unsigned("/healthz").await;

    if as_json {
        let payload = json!({
            "url": client.base_url(),
            "service_running": service_info.as_ref().map(|(running, _)| *running),
            "service": service_info.as_ref().map(|(_, line)| line.as_str()),
            "reachable": health.is_ok(),
            "health": health.as_ref().ok(),
            "error": health.as_ref().err().map(ToString::to_string),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into())
        );
        return Ok(());
    }

    if let Some((_, line)) = service_info {
        println!("Service: {line}");
    }
    match health {
        Ok(body) => print_health_summary(client.base_url(), &body),
        Err(err) => println!("Server:  unreachable at {} ({err})", client.base_url()),
    }
    Ok(())
}

fn print_health_summary(url: &str, body: &Value) {
    let version = body
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let provider = body
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("unavailable");
    let chat_ready = body
        .get("chat_ready")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    println!("Server:  ok at {url} (v{version}, provider={provider}, chat_ready={chat_ready})");
}

fn init_tracing() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_LOG_FILTER));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}
