use std::io::IsTerminal;

use colored::Colorize;
use dialoguer::{theme::ColorfulTheme, Confirm};
use rushdino_common::{asset_sync, init, AppConfig, AppError, Result};

/// Arguments for `rushdino init`.
#[derive(clap::Args, Debug)]
pub struct InitArgs {
    /// Host the browser workspace and publish it to your tailnet with `tailscale serve`
    /// (needs Tailscale installed and `tailscale up`)
    #[arg(long, conflicts_with = "no_web")]
    pub web: bool,

    /// Turn the browser workspace off
    #[arg(long)]
    pub no_web: bool,
}

fn install_agent_cli_skill(data_dir: &std::path::Path) -> rushdino_common::Result<()> {
    let skill_dir = data_dir.join("skills").join("agent-cli");
    std::fs::create_dir_all(&skill_dir)?;
    let dest = skill_dir.join("SKILL.md");
    if !dest.exists() {
        let content = include_str!("../../../agent/src/skills/agent-cli/SKILL.md");
        std::fs::write(&dest, content)?;
    }
    Ok(())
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

    install_agent_cli_skill(&home)?;

    // Sync remote bundled skills.
    // Uses version + hash manifest to detect updates and preserve user modifications.
    println!("{}", "Syncing bundled assets...".blue().bold());
    match asset_sync::sync_bundled_assets(&home).await {
        Ok(()) => println!("{} Bundled agents and skills synced", "✔".green()),
        Err(e) => println!(
            "{} Asset sync failed (you can retry by running `rushdino init` again): {e}",
            "⚠".yellow()
        ),
    }

    let config_path = home.join("config.toml");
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
    println!(
        "  Runs use the model picked in Main chat; run {} to let Jev pick per message.",
        "rushdino configure --typesafe-key <key> --model-selection auto".yellow()
    );
    println!("  Run {} to start the daemon.", "rushdino start".yellow());
    if let Some(url) = web_url {
        println!("  Then open {}", url.blue());
    }
    Ok(())
}

/// Applies the web choice to `config.toml`; returns the workspace URL when it is on.
///
/// The workspace has no login of its own, so it is only reachable through Tailscale:
/// turning it on needs this machine on a tailnet and publishes it with `tailscale serve`.
fn configure_web(args: &InitArgs, config_path: &std::path::Path) -> Result<Option<String>> {
    let terminal = std::io::stdin().is_terminal();
    let mut config = AppConfig::load_from_path(config_path)?;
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
    let name = crate::tailscale::dns_name()?;
    config.web.enabled = true;
    if !config.web.allowed_hosts.contains(&name) {
        config.web.allowed_hosts.push(name.clone());
    }
    config.save_to_path(config_path)?;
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
