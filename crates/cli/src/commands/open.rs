//! `rushdino open`: a one-time launch link into the web workspace (ADR 0063).
use clap::Args;
use rushdino_common::{AppConfig, AppError, Result};

#[derive(Args, Debug)]
pub struct OpenArgs {
    /// Print the link instead of opening a browser
    #[arg(long)]
    pub print: bool,
    /// Link to the workspace's tailnet address (`web.allowed_hosts`) instead of loopback
    #[arg(long, conflicts_with = "url")]
    pub tailnet: bool,
    /// Link to this web origin instead, such as the loopback dev gateway
    #[arg(long)]
    pub url: Option<String>,
}

pub async fn run(args: OpenArgs) -> Result<()> {
    let config = AppConfig::load()?;
    let base = base_url(&config, &args)?;
    let client = super::client()?;
    let issued = client
        .post("/api/web/launch-tokens", serde_json::json!({}))
        .await?;
    let token = issued["token"]
        .as_str()
        .ok_or_else(|| AppError::Agent("the server returned no launch token".into()))?;
    let link = format!("{base}/?launch={token}");
    let minutes = issued["expiresInSecs"].as_u64().unwrap_or(120) / 60;
    if args.print || !open_browser(&link) {
        println!("{link}");
        println!("The link works once, within {minutes} minutes.");
    } else {
        println!("Opened the web workspace in your browser.");
    }
    Ok(())
}

fn base_url(config: &AppConfig, args: &OpenArgs) -> Result<String> {
    if let Some(url) = &args.url {
        return Ok(url.trim_end_matches('/').to_owned());
    }
    if !config.web.enabled {
        return Err(AppError::Validation(
            "the web workspace is off; enable it with `rushdino init --web`, or pass --url".into(),
        ));
    }
    if args.tailnet {
        return config
            .web
            .allowed_hosts
            .iter()
            .map(|host| host.trim())
            .find(|host| !host.is_empty())
            .map(|host| format!("https://{host}"))
            .ok_or_else(|| AppError::Validation("web.allowed_hosts names no tailnet host".into()));
    }
    Ok(format!("http://127.0.0.1:{}", config.web.port))
}

fn open_browser(link: &str) -> bool {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener)
        .arg(link)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
