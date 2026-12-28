use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Map, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json, segment};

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
    /// Update an existing bot's name, role, instructions, skills, model, or settings
    #[command(aliases = ["edit", "rename"])]
    Update(Box<UpdateAgentArgs>),
    /// Send a direct message to a teammate
    Message {
        id: String,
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
    /// Bot name or mention slug. Set the role separately with --team-role
    #[arg(long, alias = "slug")]
    pub name: String,
    /// Personal name shown in chat (1-40 characters)
    #[arg(long)]
    pub display_name: Option<String>,
    /// Short position tag shown beside the bot's name (1-40 chars)
    #[arg(long = "team-role", alias = "position")]
    pub team_role: Option<String>,
    /// One-line summary for teammates (up to 160 characters)
    #[arg(long)]
    pub description: Option<String>,
    /// Markdown instructions for the bot, including work style and ongoing duties
    #[arg(long, alias = "system-prompt")]
    pub prompt: Option<String>,
    #[arg(long)]
    pub icon: Option<String>,
    /// Installed skills to attach, comma-separated
    #[arg(long)]
    pub skills: Option<String>,
    /// One personality trait, optionally a second after a comma; set once, never replaced
    #[arg(long)]
    pub temperament: Option<String>,
    /// Provider profile id to pair with `--model`
    #[arg(long, alias = "profile-id")]
    pub profile: Option<String>,
    /// Exact model name (inherits the active model when no model tier is set)
    #[arg(long)]
    pub model: Option<String>,
    /// fast, balanced or deep
    #[arg(long)]
    pub model_tier: Option<String>,
    /// Reasoning effort: off, minimal, low, medium, high, xhigh, max, adaptive
    #[arg(long)]
    pub effort: Option<String>,
    /// Refuse when a teammate with this name already exists
    #[arg(long)]
    pub new: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(clap::Args, Debug)]
pub struct UpdateAgentArgs {
    pub id: String,
    /// Personal name shown in chat (1-40 characters). Set the role separately with --team-role
    #[arg(long)]
    pub display_name: Option<String>,
    /// Short position tag shown beside the bot's name (1-40 chars)
    #[arg(long = "team-role", alias = "position")]
    pub team_role: Option<String>,
    /// One-line summary for teammates (up to 160 characters)
    #[arg(long)]
    pub description: Option<String>,
    /// Replace the bot's Markdown instructions, including work style and ongoing duties
    #[arg(long = "system-prompt", alias = "prompt")]
    pub system_prompt: Option<String>,
    #[arg(long)]
    pub skills: Option<String>,
    #[arg(long)]
    pub icon: Option<String>,
    #[arg(long)]
    pub color: Option<String>,
    /// fast, balanced or deep
    #[arg(long)]
    pub model_tier: Option<String>,
    /// Provider profile id to pair with `--model`
    #[arg(long = "profile-id", alias = "profile")]
    pub profile_id: Option<String>,
    #[arg(long)]
    pub model: Option<String>,
    /// Reasoning effort: off, minimal, low, medium, high, xhigh, max, adaptive
    #[arg(long)]
    pub effort: Option<String>,
    #[arg(long)]
    pub inbox_enabled: Option<bool>,
    #[arg(long)]
    pub json: bool,
}

pub async fn run(args: AgentsArgs) -> Result<()> {
    let client = client()?;

    match args.action {
        AgentsAction::List { json } => {
            let data = client.get("/api/bots").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            println!("{} {}", "🤖".bold(), "Agents".blue().bold());
            println!("{}", "========================================".dimmed());
            if items.is_empty() {
                println!("{} No agents found.", "i".yellow());
            } else {
                for item in &items {
                    let id = item["id"].as_str().unwrap_or("-");
                    let display_name = item["name"].as_str().unwrap_or("-");
                    let team_role = item["teamRole"].as_str().unwrap_or("");
                    let emoji = item["emoji"].as_str().unwrap_or("🤖");
                    let description = item["description"].as_str().unwrap_or("");
                    if team_role.is_empty() {
                        println!("  {} {} ({})", emoji, display_name.bold(), id.dimmed());
                    } else {
                        println!(
                            "  {} {} [{}] ({})",
                            emoji,
                            display_name.bold(),
                            team_role.dimmed(),
                            id.dimmed()
                        );
                    }
                    if !description.is_empty() {
                        println!("      {}", description.dimmed());
                    }
                }
                println!("\n{} {} agents", "✔".green(), items.len());
            }
        }
        AgentsAction::Create(create) => {
            let CreateAgentArgs {
                name,
                display_name,
                team_role,
                description,
                prompt,
                icon,
                skills,
                temperament,
                profile,
                model,
                model_tier,
                effort,
                new,
                json,
            } = *create;
            let mut body = json!({
                "name": name,
                "displayName": display_name,
                "skills": skills,
                "temperament": temperament,
                "modelTier": model_tier,
                "create": new,
            });
            if let Some(team_role) = team_role {
                body["teamRole"] = json!(team_role);
            }
            if let Some(description) = description {
                body["description"] = json!(description);
            }
            if let Some(prompt) = prompt {
                body["systemPrompt"] = json!(prompt);
            }
            if let Some(icon) = icon {
                body["icon"] = json!(icon);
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
            let data = client.post("/api/bots", body).await?;
            if json {
                return print_json(&data);
            }
            let id = data["id"].as_str().unwrap_or(&name);
            let display_name = data["name"].as_str().unwrap_or(id);
            println!(
                "{} saved bot {} ({})",
                "✔".green(),
                display_name.bold(),
                id.dimmed()
            );
        }
        AgentsAction::Update(update) => {
            let UpdateAgentArgs {
                id,
                display_name,
                team_role,
                description,
                system_prompt,
                skills,
                icon,
                color,
                model_tier,
                profile_id,
                model,
                effort,
                inbox_enabled,
                json,
            } = *update;
            let mut body = Map::new();
            for (key, value) in [
                ("displayName", display_name),
                ("teamRole", team_role),
                ("description", description),
                ("systemPrompt", system_prompt),
                ("skills", skills),
                ("icon", icon),
                ("color", color),
                ("modelTier", model_tier),
                ("profileId", profile_id),
                ("model", model),
                ("effort", effort),
            ] {
                if let Some(value) = value {
                    body.insert(key.into(), json!(value));
                }
            }
            if let Some(inbox_enabled) = inbox_enabled {
                body.insert("inboxEnabled".into(), json!(inbox_enabled));
            }
            if body.is_empty() {
                return Err(AppError::Validation("no fields to update".into()));
            }
            let data = client
                .patch(&format!("/api/bots/{}", segment(&id)), Value::Object(body))
                .await?;
            if json {
                return print_json(&data);
            }
            let saved_id = data["id"].as_str().unwrap_or(&id);
            let display = data["name"].as_str().unwrap_or(saved_id);
            println!(
                "{} updated bot {} ({})",
                "✔".green(),
                display.bold(),
                saved_id.dimmed()
            );
        }
        AgentsAction::Message { id, message, json } => {
            let data = client
                .post(
                    &format!("/api/bots/{}/messages", segment(&id)),
                    json!({ "message": message }),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            let agent = data["agentId"].as_str().unwrap_or(&id);
            let message_id = data["messageId"].as_str().unwrap_or("-");
            println!(
                "{} message sent to {} ({})",
                "✔".green(),
                agent.bold(),
                message_id.dimmed()
            );
        }
        AgentsAction::Get { id, json } => {
            let bot = client.get(&format!("/api/bots/{}", segment(&id))).await?;
            if json {
                return print_json(&bot);
            }
            let display_name = bot["name"].as_str().unwrap_or("-");
            let emoji = bot["emoji"].as_str().unwrap_or("🤖");
            let agent_id = bot["id"].as_str().unwrap_or("-");
            println!("{} {}", "🤖".bold(), "Bot".blue().bold());
            println!("{}", "========================================".dimmed());
            println!(
                "  {} {} ({})",
                emoji,
                display_name.bold(),
                agent_id.dimmed()
            );
            println!("  {}: {}", "Display Name".dimmed(), display_name);
            println!("  {}: {}", "ID".dimmed(), agent_id);
            for (label, key) in [
                ("Team role", "teamRole"),
                ("Description", "description"),
                ("Instructions", "systemPrompt"),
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
        AgentsAction::Delete { id, json } => {
            let data = client
                .delete(&format!("/api/bots/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            println!("{} Deleted agent {id}", "✓".green());
        }
    }
    Ok(())
}
