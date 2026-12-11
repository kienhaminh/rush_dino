use std::fs;

use colored::Colorize;

use rushdino_common::{init, Result};

#[derive(clap::Args, Debug)]
pub struct UninstallArgs {
    /// Skip interactive confirmation prompt
    #[arg(short = 'y', long)]
    pub yes: bool,
}

pub async fn run(args: UninstallArgs) -> Result<()> {
    let home = init::default_home_dir();
    super::confirm_destructive(
        &format!(
            "Stop RushDino and delete all local state at {}?",
            home.display()
        ),
        args.yes,
    )?;

    println!(
        "{} {}",
        "🗑️".bold(),
        "Uninstalling RushDino Data".red().bold()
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
            "{} Successfully purged local state at {}",
            "✔".green(),
            home.display()
        );
        println!(
            "{} Note: CLI binary remains. To fully remove, delete the executable from your PATH.",
            "i".yellow()
        );
    } else {
        println!(
            "{} Nothing to uninstall. Directory {} does not exist.",
            "i".yellow(),
            home.display()
        );
    }

    Ok(())
}
