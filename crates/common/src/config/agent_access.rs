//! What an agent's caller token may read and change of `config.toml` (ADR 0064). Only Main's
//! token reaches the config routes; it reads the config with secrets redacted and changes only
//! the keys below. Everything that bounds an agent stays the operator's: `security.*`, the shell
//! fence and Jev's risk rating, Telegram's allowed users, providers and endpoints secrets are sent
//! to, MCP servers, listeners, paths, limits, tracing and disabled capabilities.
use serde_json::Value;

use crate::{AppError, Result};

/// The keys Main may set, each with everything under it.
const MAIN_SETTABLE: &[&str] = &[
    "chat_model_choice",
    "fallback_profile_ids",
    "agent.thinking_level",
    "agent.max_context_tokens",
    "agent.max_iterations",
    "agent.acknowledge_tool_work",
    "ollama.model",
    "openai.model",
    "anthropic.model",
    "knowledge_graph",
    "bootstrap",
    "prompt",
    "dreaming",
    "experiments",
    "compaction",
];

/// Field names whose string values are secrets wherever they appear.
const SECRET_FIELDS: &[&str] = &["auth_header", "api_key", "token", "secret", "password"];

const REDACTED: &str = "***";

/// Refuses an agent's merge patch of `config.toml` that touches a key Main may not set, naming
/// the first such key.
pub fn check_agent_patch(patch: &Value) -> Result<()> {
    let Value::Object(fields) = patch else {
        return Err(AppError::Validation(
            "a config change is an object of keys".into(),
        ));
    };
    let mut leaves = Vec::new();
    for (key, value) in fields {
        collect_leaves(key, value, &mut leaves);
    }
    match leaves.into_iter().find(|key| !main_may_set(key)) {
        Some(key) => Err(AppError::Validation(format!(
            "config key {key} is the operator's to change; ask the user to change it in the app"
        ))),
        None => Ok(()),
    }
}

/// The config as an agent reads it: every secret-valued string replaced with `***`.
pub fn redact_for_agent(config: &mut Value) {
    match config {
        Value::Object(fields) => {
            for (name, value) in fields.iter_mut() {
                if is_secret_field(name) && value.is_string() {
                    *value = Value::String(REDACTED.to_owned());
                } else {
                    redact_for_agent(value);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact_for_agent),
        _ => {}
    }
}

/// The dotted keys a patch sets: an object is walked, any other value (an array included) is a
/// leaf at its key.
fn collect_leaves(prefix: &str, value: &Value, leaves: &mut Vec<String>) {
    match value {
        Value::Object(fields) if !fields.is_empty() && !main_may_set(prefix) => {
            for (key, value) in fields {
                collect_leaves(&format!("{prefix}.{key}"), value, leaves);
            }
        }
        _ => leaves.push(prefix.to_owned()),
    }
}

fn main_may_set(key: &str) -> bool {
    MAIN_SETTABLE.iter().any(|allowed| {
        key == *allowed
            || key
                .strip_prefix(allowed)
                .is_some_and(|rest| rest.starts_with('.'))
    })
}

fn is_secret_field(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SECRET_FIELDS
        .iter()
        .any(|secret| name == *secret || name.ends_with(&format!("_{secret}")))
}

#[cfg(test)]
#[path = "agent_access_tests.rs"]
mod tests;
