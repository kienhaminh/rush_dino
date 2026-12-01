use colored::Colorize;
use rushdino_common::{asset_sync, init, AppConfig, Result};

#[derive(clap::Args, Debug)]
pub struct InitArgs {
    /// Configure as a private remote RushDino server
    #[arg(long)]
    pub remote: bool,

    /// Publish the remote API listener on HTTPS 443 with `tailscale serve`
    #[arg(long, requires = "remote")]
    pub tailnet: bool,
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
    {
        let _lock = rushdino_common::config::lock_config(&home.join("config.toml"))?;
        rushdino_common::CredentialsConfig::ensure_api_secret_at(&home.join("credentials.toml"))?;
    }
    println!("{} Operator API secret in credentials.toml", "✔".green());

    asset_sync::ensure_bundled_core_skills(&home)?;
    println!("{} Bundled skills installed", "✔".green());

    let remote_url = if args.remote {
        configure_remote(&args, &home.join("config.toml"))?
    } else {
        None
    };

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
    println!("  Run {} to start the daemon.", "rushdino start".yellow());
    if let Some(url) = remote_url {
        println!(
            "  In RushDino Desktop, connect to {}, then approve the code with {}.",
            url.blue(),
            "rushdino pair approve <CODE>".yellow()
        );
    }
    Ok(())
}

fn configure_remote(args: &InitArgs, config_path: &std::path::Path) -> Result<Option<String>> {
    // Network checks must not hold the config lock.
    let name = if args.tailnet {
        Some(crate::tailscale::dns_name()?)
    } else {
        None
    };

    let lock = rushdino_common::config::lock_config(config_path)?;
    let config = AppConfig::load_from_path(config_path)?;
    let api_port = config.port;
    drop(lock);

    let Some(name) = name else {
        println!("{} Configured as remote server", "✔".green());
        return Ok(None);
    };

    match crate::tailscale::serve(api_port) {
        Ok(()) => println!(
            "{} Private API published to your tailnet as https://{name}",
            "✔".green()
        ),
        Err(manual) => println!(
            "{} Remote server configured, but `tailscale serve` did not finish. Make sure HTTPS \
             certificates are enabled for your tailnet, then run:\n    {}",
            "⚠".yellow(),
            manual.yellow()
        ),
    }
    Ok(Some(format!("https://{name}")))
}
