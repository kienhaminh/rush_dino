use std::io::IsTerminal;

use colored::Colorize;
use dialoguer::{theme::ColorfulTheme, Confirm};
use rushdino_common::{asset_sync, init, AppConfig, AppError, Result};

#[derive(clap::Args, Debug)]
pub struct InitArgs {
    /// Host the browser workspace and publish it to your tailnet with `tailscale serve`
    /// (needs Tailscale installed and `tailscale up`)
    #[arg(long, conflicts_with = "no_web")]
    pub web: bool,

    /// Turn the browser workspace off
    #[arg(long)]
    pub no_web: bool,

    /// Configure as a private remote RushDino server (browser workspace off)
    #[arg(long, conflicts_with = "web")]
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

    let config_path = home.join("config.toml");
    if args.remote {
        let remote_url = configure_remote(&args, &config_path)?;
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
        return Ok(());
    }

    let web_url = configure_web(&args, &config_path)?;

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
    if let Some(url) = web_url {
        println!(
            "  Then run {} to open {} (or {} for a link to use on another device).",
            "rushdino open".yellow(),
            url.blue(),
            "rushdino open --tailnet --print".yellow()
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
    let mut config = AppConfig::load_from_path(config_path)?;
    config.web.enabled = false;
    config.save_to_path(config_path)?;
    let api_port = config.port;
    drop(lock);

    let Some(name) = name else {
        println!("{} Configured as remote server (browser workspace off)", "✔".green());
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

/// Applies the web choice to `config.toml`; returns the workspace URL when it is on.
///
/// The workspace is only reachable through Tailscale, and a browser needs a launch link from
/// `rushdino open` (ADR 0063):
/// turning it on needs this machine on a tailnet and publishes it with `tailscale serve`.
fn configure_web(args: &InitArgs, config_path: &std::path::Path) -> Result<Option<String>> {
    let terminal = std::io::stdin().is_terminal();
    let config = AppConfig::load_from_path(config_path)?;
    let enable = if args.web {
        true
    } else if args.no_web {
        false
    } else if terminal {
        Confirm::with_theme(&ColorfulTheme::default())
            .with_prompt("Host the browser workspace on your tailnet (needs Tailscale)?")
            .default(config.web.enabled)
            .interact()
            .map_err(|e| AppError::Validation(format!("could not read the answer: {e}")))?
    } else {
        return Ok(web_url(&config));
    };

    // Network checks and interactive input must not hold the config lock.
    let name = if enable {
        Some(crate::tailscale::dns_name()?)
    } else {
        None
    };
    let lock = rushdino_common::config::lock_config(config_path)?;
    let mut config = AppConfig::load_from_path(config_path)?;

    if !enable {
        let was_enabled = config.web.enabled;
        config.web.enabled = false;
        config.save_to_path(config_path)?;
        if was_enabled {
            println!("{} Browser workspace turned off", "✔".green());
            if !config.web.allowed_hosts.is_empty() {
                println!(
                    "{} Stop publishing it with {}",
                    "i".yellow(),
                    "sudo tailscale serve --https=443 off".yellow()
                );
            }
        }
        return Ok(None);
    }

    // Fails before anything is saved when Tailscale is missing or not connected.
    let name = name.expect("enabled web has a Tailscale name");
    config.web.enabled = true;
    if !config.web.allowed_hosts.contains(&name) {
        config.web.allowed_hosts.push(name.clone());
    }
    config.save_to_path(config_path)?;
    drop(lock);
    match crate::tailscale::serve(config.web.port) {
        Ok(()) => println!(
            "{} Browser workspace published to your tailnet as https://{name}/",
            "✔".green()
        ),
        Err(manual) => println!(
            "{} Browser workspace on, but `tailscale serve` did not finish. Make sure HTTPS \
             certificates are enabled for your tailnet, then run:\n    {}",
            "⚠".yellow(),
            manual.yellow()
        ),
    }
    Ok(web_url(&config))
}

fn web_url(config: &AppConfig) -> Option<String> {
    if !config.web.enabled {
        return None;
    }
    Some(match config.web.allowed_hosts.first() {
        Some(host) => format!("https://{host}/"),
        None => format!("http://127.0.0.1:{}/", config.web.port),
    })
}
