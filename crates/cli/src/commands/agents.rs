use clap::Subcommand;
use colored::Colorize;
use serde_json::json;

use rushdino_common::{AppError, Result};

use crate::api_client::ApiClient;

#[derive(clap::Args, Debug)]
pub struct AgentsArgs {
    #[command(subcommand)]
    pub action: AgentsAction,
}

#[derive(Subcommand, Debug)]
pub enum AgentsAction {
    /// List all agents
    List {
        #[arg(long)]
        json: bool,
    },
    /// Get details for a specific agent
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Persist a new or edited teammate on this machine
    Create(Box<CreateAgentArgs>),
    /// Assign work to a named teammate
    Assign {
        id: String,
        #[arg(long)]
        message: String,
        /// Model tier for this assignment (default: fast)
        #[arg(long)]
        model_tier: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Hand work from one teammate to another
    Handoff {
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
        #[arg(long)]
        message: String,
        #[arg(long)]
        json: bool,
    },
    /// Delete a teammate's definition
    Delete {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(clap::Args, Debug)]
pub struct CreateAgentArgs {
    #[arg(long)]
    pub name: String,
    #[arg(long)]
    pub display_name: Option<String>,
    #[arg(long)]
    pub description: Option<String>,
    #[arg(long)]
    pub prompt: Option<String>,
    /// Self-declared operating rules and peer permissions
    #[arg(long)]
    pub rules: Option<String>,
    #[arg(long)]
    pub icon: Option<String>,
    #[arg(long)]
    pub tools: Option<String>,
    /// Installed skills to attach, comma-separated
    #[arg(long)]
    pub skills: Option<String>,
    /// One personality trait, optionally a second after a comma; set once, never replaced
    #[arg(long)]
    pub temperament: Option<String>,
    /// Provider profile id to pair with `--model`
    #[arg(long)]
    pub profile: Option<String>,
    /// Exact model name (defaults to gpt-6.2-sol on create when no model tier is set)
    #[arg(long)]
    pub model: Option<String>,
    /// fast, balanced or deep
    #[arg(long)]
    pub model_tier: Option<String>,
    /// Reasoning effort: off, minimal, low, medium, high, xhigh, max, adaptive
    #[arg(long)]
    pub effort: Option<String>,
    /// What this teammate owns (deliverables and definition of done)
    #[arg(long)]
    pub owns: Option<String>,
    /// Actions prohibited without explicit approval
    #[arg(long)]
    pub anti_jobs: Option<String>,
    /// Behavioral autonomy tier: hand_over, review (default), or approve
    #[arg(long)]
    pub oversight: Option<String>,
    /// Required proof of work before reporting completion
    #[arg(long)]
    pub proof: Option<String>,
    /// Refuse when a teammate with this name already exists
    #[arg(long)]
    pub new: bool,
    #[arg(long)]
    pub json: bool,
}

pub async fn run(args: AgentsArgs) -> Result<()> {
    let client = ApiClient::try_new().map_err(|e| {
        eprintln!("{} Cannot connect: {e}", "✖".red());
        e
    })?;

    match args.action {
        AgentsAction::List { json } => {
            let data = client.get("/api/agents").await?;
            if json {
                println!("{}", serde_json::to_string(&data).unwrap_or_default());
            } else {
                let items = data["items"].as_array().cloned().unwrap_or_default();
                println!("{} {}", "🤖".bold(), "Agents".blue().bold());
                println!("{}", "========================================".dimmed());
                if items.is_empty() {
                    println!("{} No agents found.", "i".yellow());
                } else {
                    for item in &items {
                        let id = item["id"].as_str().unwrap_or("-");
                        let name = item["name"].as_str().unwrap_or("-");
                        let emoji = item["emoji"].as_str().unwrap_or("🤖");
                        let role = item["description"].as_str().unwrap_or("");
                        println!("  {} {} {}", emoji, name.bold(), id.dimmed());
                        if !role.is_empty() {
                            println!("      {}", role.dimmed());
                        }
                    }
                    println!("\n{} {} agents", "✔".green(), items.len());
                }
            }
        }
        AgentsAction::Create(create) => {
            let CreateAgentArgs {
                name,
                display_name,
                description,
                prompt,
                rules,
                icon,
                tools,
                skills,
                temperament,
                profile,
                model,
                model_tier,
                effort,
                owns,
                anti_jobs,
                oversight,
                proof,
                new,
                json,
            } = *create;
            let mut body = json!({
                "name": name,
                "displayName": display_name,
                "rules": rules,
                "skills": skills,
                "temperament": temperament,
                "modelTier": model_tier,
                "owns": owns,
                "antiJobs": anti_jobs,
                "oversight": oversight,
                "proofRequirements": proof,
                "create": new,
            });
            if let Some(description) = description {
                body["description"] = json!(description);
            }
            if let Some(prompt) = prompt {
                body["systemPrompt"] = json!(prompt);
            }
            if let Some(icon) = icon {
                body["icon"] = json!(icon);
            }
            if let Some(tools) = tools {
                body["tools"] = json!(tools);
            }
            if let Some(profile) = profile {
                body["profileId"] = json!(profile);
            }
            if let Some(model) = model {
                body["model"] = json!(model);
            }
            if let Some(effort) = effort {
                body["effort"] = json!(effort);
            }
            let data = client.post("/api/agents", body).await?;
            if json {
                println!("{}", serde_json::to_string(&data).unwrap_or_default());
            } else {
                let id = data["id"].as_str().unwrap_or(&name);
                println!("{} saved bot {}", "✔".green(), id.bold());
            }
        }
        AgentsAction::Assign {
            id,
            message,
            model_tier,
            json,
        } => {
            let data = client
                .post(
                    &format!("/api/agents/{id}/assign"),
                    json!({ "message": message, "modelTier": model_tier }),
                )
                .await?;
            if json {
                println!("{}", serde_json::to_string(&data).unwrap_or_default());
            } else {
                let agent = data["agentId"].as_str().unwrap_or(&id);
                let assignment = data["assignmentId"].as_str().unwrap_or("-");
                println!(
                    "{} assigned to {} ({})",
                    "✔".green(),
                    agent.bold(),
                    assignment.dimmed()
                );
            }
        }
        AgentsAction::Handoff {
            from,
            to,
            message,
            json,
        } => {
            let data = client
                .post(
                    &format!("/api/agents/{from}/handoff"),
                    json!({ "to": to, "message": message }),
                )
                .await?;
            if json {
                println!("{}", serde_json::to_string(&data).unwrap_or_default());
            } else {
                let sender = data["from_agent"].as_str().unwrap_or(&from);
                let receiver = data["to_agent"].as_str().unwrap_or(&to);
                println!(
                    "{} handoff {} → {}",
                    "✔".green(),
                    sender.bold(),
                    receiver.bold()
                );
            }
        }
        AgentsAction::Get { id, json } => {
            let bot = if id == "main" {
                client.get("/api/agents/main").await?
            } else {
                let data = client.get("/api/agents").await?;
                data["items"]
                    .as_array()
                    .and_then(|items| items.iter().find(|item| item["id"].as_str() == Some(id.as_str())))
                    .cloned()
                    .ok_or_else(|| AppError::NotFound(format!("bot {id} not found")))?
            };
            if json {
                println!("{}", serde_json::to_string(&bot).unwrap_or_default());
            } else {
                let name = bot["name"].as_str().unwrap_or("-");
                let emoji = bot["emoji"].as_str().unwrap_or("🤖");
                let agent_id = bot["id"].as_str().unwrap_or("-");
                println!("{} {}", "🤖".bold(), "Bot".blue().bold());
                println!("{}", "========================================".dimmed());
                println!("  {} {} {}", emoji, name.bold(), agent_id.dimmed());
                for (label, key) in [
                    ("Description", "description"),
                    ("Rules", "rules"),
                    ("Owns", "owns"),
                    ("Anti-jobs", "antiJobs"),
                    ("Oversight", "oversight"),
                ] {
                    if let Some(val) = bot[key].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        println!("  {}: {}", label.dimmed(), val);
                    }
                }
                if let Some(model) = bot["resolvedModel"]
                    .as_str()
                    .or_else(|| bot["model"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    println!("  {}: {}", "Model".dimmed(), model);
                }
            }
        }
        AgentsAction::Delete { id, json } => {
            let data = client.delete(&format!("/api/agents/{id}")).await?;
            if json {
                println!("{}", serde_json::to_string(&data).unwrap_or_default());
            } else {
                println!("{} Deleted agent {id}", "✓".green());
            }
        }
    }
    Ok(())
}
