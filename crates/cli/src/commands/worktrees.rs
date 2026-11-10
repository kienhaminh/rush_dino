use super::{client, print_json};
use clap::Subcommand;
use rushdino_common::Result;

#[derive(clap::Args, Debug)]
pub struct WorktreeArgs {
    #[command(subcommand)]
    action: WorktreeAction,
}

#[derive(Subcommand, Debug)]
enum WorktreeAction {
    /// List retained delegation worktrees for a project folder
    List {
        #[arg(long)]
        project: String,
        #[arg(long)]
        folder: String,
        #[arg(long)]
        json: bool,
    },
    /// Remove an unchanged, inactive delegation worktree; its branch stays
    Rm {
        assignment: String,
        #[arg(long)]
        project: String,
        #[arg(long)]
        folder: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: WorktreeArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        WorktreeAction::List {
            project,
            folder,
            json,
        } => {
            let data = client
                .get(&format!(
                    "/api/projects/{project}/folders/{folder}/delegation-worktrees"
                ))
                .await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().into_iter().flatten();
            if data["items"].as_array().is_some_and(Vec::is_empty) {
                println!("No delegation worktrees.");
            }
            for item in items {
                println!(
                    "{}  {}  {}  {}  {}  {}",
                    item["worktree"]["owner"]
                        .as_str()
                        .filter(|owner| !owner.is_empty())
                        .unwrap_or("-"),
                    item["worktree"]["assignment_id"].as_str().unwrap_or("-"),
                    item["worktree"]["branch"].as_str().unwrap_or("-"),
                    if item["dirty"].as_bool() == Some(true) {
                        "dirty"
                    } else {
                        "clean"
                    },
                    if item["merged"].as_bool() == Some(true) {
                        "merged"
                    } else {
                        "unmerged"
                    },
                    item["worktree"]["path"].as_str().unwrap_or("-")
                );
            }
        }
        WorktreeAction::Rm {
            assignment,
            project,
            folder,
            json,
        } => {
            let data = client
                .delete(&format!(
                    "/api/projects/{project}/folders/{folder}/delegation-worktrees/{assignment}"
                ))
                .await?;
            if json {
                return print_json(&data);
            }
            println!("Removed worktree for assignment {assignment}; branch kept.");
        }
    }
    Ok(())
}
