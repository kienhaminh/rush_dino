//! `rushdino repo`: repository context for any folder, answered in the CLI process from the
//! agent crate's domain functions, with no server (ADR 0059).
use std::path::PathBuf;

use clap::Subcommand;
use colored::Colorize;

use rushdino_agent::{
    repo_git::{self, FileGroup, GitStatus},
    repo_map::{self, MapOptions},
};
use rushdino_common::Result;

use super::print_json;

#[derive(clap::Args, Debug)]
pub struct RepoArgs {
    #[command(subcommand)]
    pub action: RepoAction,
}

#[derive(Subcommand, Debug)]
pub enum RepoAction {
    /// Outline a folder's code within a token budget: folders, then files with their symbols
    ///
    /// Lists what git tracks plus untracked files it does not ignore (or walks the folder
    /// outside a repository), skipping build output and dependencies. Files matching
    /// --query, changed in the working tree or recent commits, and entry points come first;
    /// each shows its top-level functions, types and methods with line numbers (Rust,
    /// TypeScript/JavaScript, Python, Go, Swift).
    Map {
        /// Folder to outline (default: the current folder)
        #[arg(long)]
        dir: Option<String>,
        /// Words that rank matching paths and symbols first
        #[arg(long)]
        query: Option<String>,
        /// Tokens to spend (default 2000, at most 32000)
        #[arg(long)]
        budget: Option<usize>,
        #[arg(long)]
        json: bool,
    },
    /// Find where a symbol is defined, and with --refs where it is used
    ///
    /// NAME is an identifier, or `Type::method` / `Type.method` to narrow definitions to one
    /// type. References are whole-word matches in text files, definitions excluded.
    Symbol {
        name: String,
        /// Folder to search (default: the current folder)
        #[arg(long)]
        dir: Option<String>,
        /// Also list references
        #[arg(long)]
        refs: bool,
        #[arg(long)]
        json: bool,
    },
    /// Show the git state: branch, upstream, changed files, diff stat and recent commits
    Status {
        /// A folder inside the repository (default: the current folder)
        #[arg(long)]
        dir: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Show the diff of the working tree, or of one path, bounded to 64 KB
    ///
    /// Unstaged changes by default, staged ones with --staged; an untracked file is shown as
    /// added. PATH is relative to --dir.
    Diff {
        path: Option<String>,
        /// Show staged changes
        #[arg(long)]
        staged: bool,
        /// A folder inside the repository (default: the current folder)
        #[arg(long)]
        dir: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

fn folder(dir: Option<String>) -> Result<PathBuf> {
    Ok(match dir {
        Some(dir) => PathBuf::from(dir),
        None => std::env::current_dir()?,
    })
}

pub fn run(args: RepoArgs) -> Result<()> {
    match args.action {
        RepoAction::Map {
            dir,
            query,
            budget,
            json,
        } => {
            let found = repo_map::map(&folder(dir)?, &MapOptions { query, budget })?;
            if json {
                return print_json(&serde_json::to_value(&found).unwrap_or_default());
            }
            print!("{}", found.render());
        }
        RepoAction::Symbol {
            name,
            dir,
            refs,
            json,
        } => {
            let found = repo_map::find_symbol(&folder(dir)?, &name, refs)?;
            if json {
                return print_json(&serde_json::to_value(&found).unwrap_or_default());
            }
            print!("{}", found.render());
        }
        RepoAction::Status { dir, json } => {
            let status = repo_git::status(&folder(dir)?)?;
            if json {
                return print_json(&serde_json::to_value(&status).unwrap_or_default());
            }
            print_status(&status);
        }
        RepoAction::Diff {
            path,
            staged,
            dir,
            json,
        } => {
            let diff = repo_git::diff(&folder(dir)?, path.as_deref(), staged)?;
            if json {
                return print_json(&serde_json::to_value(&diff).unwrap_or_default());
            }
            if diff.text.is_empty() {
                println!(
                    "No {} changes{}",
                    if staged { "staged" } else { "unstaged" },
                    diff.path
                        .as_deref()
                        .map(|path| format!(" in {path}"))
                        .unwrap_or_default()
                );
            } else {
                print!("{}", diff.text);
                if diff.truncated {
                    println!(
                        "{}",
                        format!(
                            "… diff cut at {} of {} bytes; pass a path to see one file",
                            diff.text.len(),
                            diff.total_bytes
                        )
                        .dimmed()
                    );
                }
            }
        }
    }
    Ok(())
}

fn print_status(status: &GitStatus) {
    let branch = match &status.branch {
        Some(branch) => format!("On branch {}", branch.bold()),
        None => "HEAD detached".to_owned(),
    };
    let head = status.head.as_deref().map_or_else(
        || " (no commits yet)".to_owned(),
        |head| format!(" at {head}"),
    );
    let upstream = match &status.upstream {
        Some(upstream) => format!(
            ", tracking {upstream} (ahead {}, behind {})",
            status.ahead, status.behind
        ),
        None => ", no upstream".to_owned(),
    };
    println!("{branch}{head}{upstream}");
    println!(
        "{}",
        format!("Repository: {}", status.root.display()).dimmed()
    );
    if status.is_clean() {
        println!("Working tree clean");
    }
    print_group("Staged", &status.staged);
    print_group("Unstaged", &status.unstaged);
    print_group("Untracked", &status.untracked);
    print_group("Conflicted", &status.conflicted);
    for (label, stat) in [
        ("staged", &status.staged_stat),
        ("unstaged", &status.unstaged_stat),
    ] {
        if stat.files > 0 {
            println!(
                "Diff {label}: {} files, {} {}",
                stat.files,
                format!("+{}", stat.insertions).green(),
                format!("-{}", stat.deletions).red()
            );
        }
    }
    if !status.recent_commits.is_empty() {
        println!("Recent commits:");
        for commit in &status.recent_commits {
            println!(
                "  {} {} {}",
                commit.hash.yellow(),
                commit.subject,
                format!("({}, {})", commit.author, commit.date).dimmed()
            );
        }
    }
}

fn print_group(label: &str, group: &FileGroup) {
    if group.total == 0 {
        return;
    }
    println!("{label} ({}):", group.total);
    for file in &group.files {
        match &file.from {
            Some(from) => println!("  {:<10} {from} -> {}", file.status, file.path),
            None => println!("  {:<10} {}", file.status, file.path),
        }
    }
    if group.total > group.files.len() {
        println!("  … {} more", group.total - group.files.len());
    }
}
