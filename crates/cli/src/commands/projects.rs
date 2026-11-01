use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Map, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct ProjectsArgs {
    #[command(subcommand)]
    pub action: ProjectsAction,
}

#[derive(Subcommand, Debug)]
pub enum ProjectsAction {
    /// List projects
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show a project
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Create a project
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: Option<String>,
        /// Folder the project works in
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Change a project's name, description or folder
    Update {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// List and read a project's specs
    Spec(super::specs::SpecsArgs),
    /// List the format, type, lint and test commands that verify code in a folder
    ///
    /// Works for any folder, inside a project or not, and with the server down. Commands named
    /// in the repository's AGENTS.md, CLAUDE.md or CONTRIBUTING.md under a verification, test or
    /// check heading come first; otherwise they are detected from Cargo.toml, package.json,
    /// pyproject.toml, go.mod, a Makefile or a justfile. Fast checks are listed first.
    Checks {
        /// Folder to check (default: the current folder)
        #[arg(long)]
        dir: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Delete a project
    Delete {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: ProjectsArgs) -> Result<()> {
    if let ProjectsAction::Checks { dir, json } = &args.action {
        return checks(dir.as_deref(), *json);
    }
    let client = client()?;
    match args.action {
        ProjectsAction::Spec(specs) => return super::specs::run(specs).await,
        ProjectsAction::Checks { .. } => unreachable!("answered without the server"),
        ProjectsAction::List { json } => {
            let data = client.get("/api/projects").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No projects.", "i".yellow());
            }
            for item in &items {
                print_summary(item);
            }
        }
        ProjectsAction::Get { id, json } => {
            let data = client.get(&format!("/api/projects/{id}")).await?;
            if json {
                return print_json(&data);
            }
            print_summary(&data["project"]);
            for (key, label) in [
                ("workflows", "workflows"),
                ("conversations", "conversations"),
            ] {
                let count = data[key].as_array().map_or(0, Vec::len);
                println!("      {count} {label}");
            }
        }
        ProjectsAction::Create {
            name,
            description,
            path,
            json,
        } => {
            let mut body = json!({ "name": name });
            set(&mut body, "description", description);
            set(&mut body, "path", path);
            let data = client.post("/api/projects", body).await?;
            if json {
                return print_json(&data);
            }
            println!(
                "{} created project {} {}",
                "✔".green(),
                data["name"].as_str().unwrap_or(&name).bold(),
                data["id"].as_str().unwrap_or("-").dimmed()
            );
        }
        ProjectsAction::Update {
            id,
            name,
            description,
            path,
            json,
        } => {
            let mut body = Value::Object(Map::new());
            set(&mut body, "name", name);
            set(&mut body, "description", description);
            set(&mut body, "path", path);
            if body.as_object().is_some_and(Map::is_empty) {
                return Err(AppError::Validation(
                    "nothing to update; pass --name, --description or --path".into(),
                ));
            }
            let data = client.patch(&format!("/api/projects/{id}"), body).await?;
            if json {
                return print_json(&data);
            }
            println!("{} updated project {}", "✔".green(), id.bold());
        }
        ProjectsAction::Delete { id, json } => {
            let data = client.delete(&format!("/api/projects/{id}")).await?;
            if json {
                return print_json(&data);
            }
            println!("{} deleted project {}", "✔".green(), id.bold());
        }
    }
    Ok(())
}

fn checks(dir: Option<&str>, json: bool) -> Result<()> {
    let dir = match dir {
        Some(dir) => std::path::PathBuf::from(dir),
        None => std::env::current_dir()?,
    };
    let found = rushdino_agent::code_checks::detect(&dir)?;
    if json {
        return print_json(&serde_json::to_value(&found).unwrap_or_default());
    }
    if found.checks.is_empty() {
        println!(
            "{} No checks found for {}; look for the project's own test instructions.",
            "i".yellow(),
            found.root.display()
        );
        return Ok(());
    }
    let origin = match found.origin {
        "instructions" => format!("from {}", found.checks[0].source),
        _ => "detected from its manifests".to_owned(),
    };
    println!(
        "Checks for {} {}",
        found.root.display().to_string().bold(),
        origin.dimmed()
    );
    for check in &found.checks {
        let kind = match check.kind {
            rushdino_agent::code_checks::CheckKind::Fast => "fast".green(),
            rushdino_agent::code_checks::CheckKind::Full => "full".yellow(),
        };
        println!(
            "  {kind}  {}  {}",
            check.command,
            format!("(in {})", check.cwd.display()).dimmed()
        );
    }
    Ok(())
}

fn set<T: Into<Value>>(body: &mut Value, key: &str, value: Option<T>) {
    if let Some(value) = value {
        body[key] = value.into();
    }
}

fn print_summary(project: &Value) {
    let text = |key: &str| project[key].as_str().unwrap_or("").to_owned();
    println!("  {} {}", text("name").bold(), text("id").dimmed());
    if !text("description").is_empty() {
        println!("      {}", text("description").dimmed());
    }
    if !text("path").is_empty() {
        println!("      path: {}", text("path"));
    }
}
