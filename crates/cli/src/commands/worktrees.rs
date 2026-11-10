use super::{client, print_json};
use clap::Subcommand;
use rushdino_common::Result;
use serde_json::Value;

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
    /// Remove merged, clean, inactive delegation worktrees; their branches stay
    Gc {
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
            let items: Vec<rushdino_agent::delegation_worktrees::DelegationWorktreeStatus> =
                serde_json::from_value(data["items"].clone()).unwrap_or_default();
            if items.is_empty() {
                println!("No delegation worktrees.");
            }
            for item in &items {
                println!(
                    "{}",
                    rushdino_agent::delegation_worktrees::format_list_line(item)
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
        WorktreeAction::Gc {
            project,
            folder,
            json,
        } => {
            let data = client
                .post(
                    &format!("/api/projects/{project}/folders/{folder}/delegation-worktrees/gc"),
                    Value::Null,
                )
                .await?;
            if json {
                return print_json(&data);
            }
            let removed = data["removed"].as_array().into_iter().flatten();
            if data["removed"].as_array().is_some_and(Vec::is_empty) {
                println!("No delegation worktrees to remove.");
            }
            for item in removed {
                println!(
                    "Removed worktree for assignment {} ({}) at {}; branch kept.",
                    item["assignment_id"].as_str().unwrap_or("-"),
                    item["branch"].as_str().unwrap_or("-"),
                    item["path"].as_str().unwrap_or("-")
                );
            }
        }
    }
    Ok(())
}
