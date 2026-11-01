use clap::Subcommand;
use colored::Colorize;
use serde_json::Value;

use rushdino_common::{AppError, Result};

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub action: ConfigAction,
}

#[derive(Subcommand, Debug)]
pub enum ConfigAction {
    /// Print config.toml, or one value by dotted key such as `agent.model_selection`
    Get { key: Option<String> },
    /// Change one value by dotted key; VALUE is read as JSON, else as text
    Set { key: String, value: String },
}

pub async fn run(args: ConfigArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        ConfigAction::Get { key } => {
            let config = client.get("/api/config").await?;
            let value = match key.as_deref() {
                None => &config,
                Some(key) => lookup(&config, key)
                    .ok_or_else(|| AppError::NotFound(format!("no config key {key}")))?,
            };
            match value {
                Value::String(text) => println!("{text}"),
                other => print_json(other)?,
            }
        }
        ConfigAction::Set { key, value } => {
            let value = serde_json::from_str(&value).unwrap_or(Value::String(value));
            let patch = nest(&key, value.clone())?;
            client.patch("/api/config", patch).await?;
            println!("{} {} = {}", "✔".green(), key.bold(), value);
        }
    }
    Ok(())
}

fn lookup<'a>(config: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.')
        .try_fold(config, |value, part| value.get(part))
}

/// `a.b` and `1` become `{"a": {"b": 1}}`, the merge patch that sets that one value.
fn nest(key: &str, value: Value) -> Result<Value> {
    if key.split('.').any(str::is_empty) {
        return Err(AppError::Validation(format!("bad config key {key:?}")));
    }
    Ok(key.rsplit('.').fold(value, |inner, part| {
        Value::Object([(part.to_owned(), inner)].into_iter().collect())
    }))
}
