use std::fs;

use colored::Colorize;

use rushdino_common::{init, Result};

#[derive(clap::Args, Debug)]
pub struct ResetArgs {
    /// Skip interactive confirmation prompt
    #[arg(short = 'y', long)]
    pub yes: bool,
}

pub async fn run(args: ResetArgs) -> Result<()> {
    let home = init::default_home_dir();
    super::confirm_destructive(
        &format!("Delete all RushDino local state at {}?", home.display()),
        args.yes,
    )?;

    println!(
        "{} {}",
        "⚠️".bold(),
        "Resetting RushDino state".red().bold()
    );
    println!("{}", "========================================".dimmed());

    if let Ok(manager) = crate::service::detect() {
        if let Err(e) = manager.stop() {
            println!(
                "{} Failed to stop background service cleanly: {e}",
                "!".yellow()
            );
        }
    }

    if home.exists() {
        fs::remove_dir_all(&home)?;
        println!(
            "{} Successfully removed local state at {}",
            "✔".green(),
            home.display()
        );
        println!(
            "{} Run `rushdino init` to reinstall configurations",
            "i".yellow()
        );
    } else {
        println!(
            "{} Nothing to reset. Directory {} does not exist.",
            "i".yellow(),
            home.display()
        );
    }

    Ok(())
}
