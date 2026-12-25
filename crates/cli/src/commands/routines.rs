use clap::Subcommand;
use colored::Colorize;
use serde_json::{json, Map, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json, segment, with_query};

#[derive(clap::Args, Debug)]
pub struct RoutinesArgs {
    #[command(subcommand)]
    pub action: RoutinesAction,
}

/// Manage recurring scheduled routines (`agent_loops`).
#[derive(Subcommand, Debug)]
pub enum RoutinesAction {
    /// List recurring routines
    List {
        #[arg(long, alias = "bot")]
        agent: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Get one routine by ID
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Create a recurring routine
    Create {
        #[arg(long = "agent", aliases = ["agent-id", "bot"])]
        agent_id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        prompt: String,
        #[arg(long)]
        interval_secs: Option<i64>,
        #[arg(long)]
        cron_expr: Option<String>,
        #[arg(long)]
        enabled: Option<bool>,
        #[arg(long)]
        model_tier: Option<String>,
        #[arg(long)]
        timezone: Option<String>,
        #[arg(long)]
        quiet_if_empty: Option<bool>,
        #[arg(long)]
        json: bool,
    },
    /// Update a recurring routine
    Update {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        prompt: Option<String>,
        #[arg(long)]
        interval_secs: Option<i64>,
        #[arg(long)]
        cron_expr: Option<String>,
        #[arg(long)]
        enabled: Option<bool>,
        #[arg(long)]
        model_tier: Option<String>,
        #[arg(long)]
        timezone: Option<String>,
        #[arg(long)]
        quiet_if_empty: Option<bool>,
        #[arg(long)]
        json: bool,
    },
    /// Delete a recurring routine
    Delete {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Trigger a recurring routine immediately
    Run {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// List execution history of a recurring routine
    Runs {
        id: String,
        #[arg(long, default_value_t = 20)]
        limit: i64,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: RoutinesArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        RoutinesAction::List { agent, json } => {
            let mut query = Vec::new();
            if let Some(agent) = agent {
                query.push(("agentId", agent));
            }
            let data = client.get(&with_query("/api/routines", &query)).await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No routines found.", "i".yellow());
                return Ok(());
            }
            for item in &items {
                print_routine(item);
            }
        }
        RoutinesAction::Get { id, json } => {
            let data = client
                .get(&format!("/api/routines/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            print_routine(&data);
        }
        RoutinesAction::Create {
            agent_id,
            name,
            prompt,
            interval_secs,
            cron_expr,
            enabled,
            model_tier,
            timezone,
            quiet_if_empty,
            json,
        } => {
            let mut body = Map::new();
            body.insert("agentId".into(), json!(agent_id));
            body.insert("name".into(), json!(name));
            body.insert("prompt".into(), json!(prompt));
            insert_optional_fields(
                &mut body,
                interval_secs,
                cron_expr,
                enabled,
                model_tier,
                timezone,
                quiet_if_empty,
            );
            let data = client.post("/api/routines", Value::Object(body)).await?;
            if json {
                return print_json(&data);
            }
            print_routine(&data);
        }
        RoutinesAction::Update {
            id,
            name,
            prompt,
            interval_secs,
            cron_expr,
            enabled,
            model_tier,
            timezone,
            quiet_if_empty,
            json,
        } => {
            let mut body = Map::new();
            if let Some(name) = name {
                body.insert("name".into(), json!(name));
            }
            if let Some(prompt) = prompt {
                body.insert("prompt".into(), json!(prompt));
            }
            insert_optional_fields(
                &mut body,
                interval_secs,
                cron_expr,
                enabled,
                model_tier,
                timezone,
                quiet_if_empty,
            );
            if body.is_empty() {
                return Err(AppError::Validation("no fields to update".into()));
            }
            let data = client
                .patch(
                    &format!("/api/routines/{}", segment(&id)),
                    Value::Object(body),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            print_routine(&data);
        }
        RoutinesAction::Delete { id, json } => {
            let data = client
                .delete(&format!("/api/routines/{}", segment(&id)))
                .await?;
            if json {
                return print_json(&data);
            }
            println!(
                "{} deleted routine {}",
                "✔".green(),
                data["id"].as_str().unwrap_or(&id).bold()
            );
        }
        RoutinesAction::Run { id, json } => {
            let data = client
                .post(&format!("/api/routines/{}/run", segment(&id)), json!({}))
                .await?;
            if json {
                return print_json(&data);
            }
            let msg_id = data["message"]["id"].as_str().unwrap_or("-");
            println!(
                "{} triggered routine {} (message {})",
                "✔".green(),
                id.bold(),
                msg_id.dimmed()
            );
        }
        RoutinesAction::Runs { id, limit, json } => {
            let path = with_query(
                &format!("/api/routines/{}/runs", segment(&id)),
                &[("limit", limit.to_string())],
            );
            let data = client.get(&path).await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No runs for routine {}.", "i".yellow(), id);
                return Ok(());
            }
            for item in &items {
                println!(
                    "  {} {} {}",
                    item["status"].as_str().unwrap_or("-").cyan(),
                    item["startedAt"].as_str().unwrap_or("-").dimmed(),
                    item["id"].as_str().unwrap_or("-").dimmed()
                );
            }
        }
    }
    Ok(())
}

fn insert_optional_fields(
    body: &mut Map<String, Value>,
    interval_secs: Option<i64>,
    cron_expr: Option<String>,
    enabled: Option<bool>,
    model_tier: Option<String>,
    timezone: Option<String>,
    quiet_if_empty: Option<bool>,
) {
    if let Some(interval_secs) = interval_secs {
        body.insert("intervalSecs".into(), json!(interval_secs));
    }
    if let Some(cron_expr) = cron_expr {
        body.insert("cronExpr".into(), json!(cron_expr));
    }
    if let Some(enabled) = enabled {
        body.insert("enabled".into(), json!(enabled));
    }
    if let Some(model_tier) = model_tier {
        body.insert("modelTier".into(), json!(model_tier));
    }
    if let Some(timezone) = timezone {
        body.insert("timezone".into(), json!(timezone));
    }
    if let Some(quiet_if_empty) = quiet_if_empty {
        body.insert("quietIfEmpty".into(), json!(quiet_if_empty));
    }
}

fn print_routine(item: &Value) {
    let enabled = item["enabled"].as_bool() == Some(true);
    let state = if enabled {
        "enabled".green()
    } else {
        "disabled".dimmed()
    };
    let schedule = item["cronExpr"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| item["intervalSecs"].as_i64().map(|s| format!("every {s}s")))
        .unwrap_or_else(|| "-".to_owned());
    println!(
        "  [{}] {} @{} ({}) {}",
        state,
        item["name"].as_str().unwrap_or("-").bold(),
        item["agentId"].as_str().unwrap_or("-"),
        schedule.cyan(),
        item["id"].as_str().unwrap_or("-").dimmed()
    );
}
