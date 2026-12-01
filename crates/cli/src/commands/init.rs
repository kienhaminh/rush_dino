use colored::Colorize;
use rushdino_common::{asset_sync, init, Result};

#[derive(clap::Args, Debug)]
pub struct InitArgs {}

pub async fn run(_args: InitArgs) -> Result<()> {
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
    Ok(())
}
