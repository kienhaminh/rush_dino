use colored::Colorize;
use rushdino_common::{asset_sync, config::RemoteMode, init, AppConfig, AppError, Result};

#[derive(clap::Args, Debug)]
pub struct InitArgs {
    /// Configure as a remote RushDino server that desktops on other computers reach: its remote
    /// port serves HTTPS on 28843 with a certificate it makes, pinned by connect codes
    #[arg(long)]
    pub remote: bool,

    /// The address desktops reach the remote port at, such as https://rushdino.example.com:28843
    /// (default: this machine's address)
    #[arg(long, requires = "remote")]
    pub url: Option<String>,
}

pub async fn run(args: InitArgs) -> Result<()> {
    println!(
        "\n{} {}",
        "🦕".bold(),
        "Initializing RushDino".blue().bold()
    );
    println!("{}", "========================================".dimmed());

    println!("{}", "System Check...".blue().bold());
    let home = init::ensure_rushdino_dir()?;
    println!("{} Created directories at {}", "✔".green(), home.display());
    rushdino_common::CredentialsConfig::ensure_api_secret_at(&home.join("credentials.toml"))?;
    println!("{} Operator API secret in credentials.toml", "✔".green());

    asset_sync::ensure_bundled_core_skills(&home)?;
    match asset_sync::sync_skills_online(&home).await {
        Ok(report) => println!(
            "{} Synced shipped skills (installed: {}, updated: {})",
            "✔".green(),
            report.installed,
            report.updated
        ),
        Err(err) => println!(
            "{} Could not sync skills online ({err}); run `rushdino skills sync` later",
            "⚠".yellow()
        ),
    }

    if args.remote {
        let port = configure_remote(&home.join("config.toml"), args.url.as_deref())?;
        println!(
            "{} Remote port: HTTPS on port {port}, with a certificate the server makes on its \
             first start. Open TCP {port} in this machine's firewall.",
            "✔".green()
        );
    }

    println!("\n{}", "========================================".dimmed());
    println!(
        "{} {}",
        "🚀".bold(),
        "RushDino successfully initialized!".green().bold()
    );
    println!(
        "{} Location: {}",
        "📂".bold(),
        home.display().to_string().blue()
    );
    println!("\n{}", "Next steps:".bold());
    println!(
        "  Run {} to add a model provider.",
        "rushdino configure".yellow()
    );
    println!("  Run {} to start the server.", "rushdino start".yellow());
    if args.remote {
        println!(
            "  Then run {} and paste the code into RushDino Desktop.",
            "rushdino connect-code".yellow()
        );
    }
    Ok(())
}

fn configure_remote(config_path: &std::path::Path, url: Option<&str>) -> Result<u16> {
    let _lock = rushdino_common::config::lock_config(config_path)?;
    let mut config = AppConfig::load_from_path(config_path)?;
    config.remote.mode = RemoteMode::Tls;
    if let Some(url) = url {
        let url = url.trim().trim_end_matches('/');
        if !url.starts_with("https://") {
            return Err(AppError::Validation(
                "--url must be the https:// address desktops reach the remote port at".into(),
            ));
        }
        config.remote.public_url = Some(url.to_owned());
    }
    config.save_to_path(config_path)?;
    Ok(config.remote.port)
}
