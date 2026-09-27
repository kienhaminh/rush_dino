//! Messages that open a delegated or inbox agent run: a stable system prefix
//! from the Epoch, then per-call context as an ephemeral message.
use std::path::Path;

use rushdino_common::models::{Message, Role};

pub(crate) fn agent_run_messages(
    agent_prompt: &str,
    workspace: &Path,
    tool_names: &[String],
    context: &[(&str, Option<String>)],
) -> Vec<Message> {
    let mut environment = format!(
        "## Workspace\nYour working directory is: {}\n\
         Confine all file operations to this directory unless explicitly instructed otherwise.",
        workspace.display()
    );
    if !tool_names.is_empty() {
        environment.push_str(&format!(
            "\n\n## Available Tools\nYour tool scope is: {}.\n\
             Use tool_search to load any missing schemas of tools in this scope. \
             Discovery resets each turn. Do not attempt to call tools outside this scope.",
            tool_names.join(", ")
        ));
    }
    let layers = vec![agent_prompt.to_owned(), environment];
    let mut system = Message::new(new_id(), Role::System, layers.join("\n\n"));
    system.system_layers = Some(layers);
    system.cache_breakpoint = Some(true);

    let sections: Vec<String> = context
        .iter()
        .filter_map(|(title, body)| body.as_ref().map(|body| format!("## {title}\n\n{body}")))
        .collect();
    let mut messages = vec![system];
    if !sections.is_empty() {
        let mut ephemeral = Message::new(new_id(), Role::User, sections.join("\n\n"));
        ephemeral.is_ephemeral = Some(true);
        messages.push(ephemeral);
    }
    messages
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
