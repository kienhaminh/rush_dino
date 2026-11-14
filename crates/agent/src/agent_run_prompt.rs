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
            "\n\n## Available Tools\nYour tool scope is: {}.",
            tool_names.join(", ")
        ));
        environment.push_str("\nDo not attempt to call tools outside this scope.");
        if tool_names.iter().any(|name| name == "bash") {
            environment.push_str(TEAM_CLI);
        }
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

/// How a team agent on the basic harness reaches RushDino (ADR 0045).
const TEAM_CLI: &str = "\nRushDino itself is driven with the `rushdino` CLI in bash, run as you: \
    `rushdino agent message <teammate> --message ...` messages a teammate, `rushdino agent inbox` \
    reads your unread messages, `rushdino memory search \"<terms>\"` answers from Memory yourself, and \
    `rushdino session search` recalls past work. `rushdino image generate --prompt \"...\" --name <snake_case>` makes an \
    image; it takes minutes, so set the bash call's timeoutSeconds. Discover commands with \
    `rushdino catalog list --json`, `rushdino catalog describe --command-id <scope.operation> --json` \
    and command `--help`. Run catalog commands return one JSON envelope on stdout \
    without `--json`; older commands use their documented output flags. Load agent-cli for \
    Run strategy and recovery. \
    Start servers and watchers with `rushdino process start --name <name> -- <command>` (never \
    `&` in bash) and stop them when done. Report completion only when the command's completion signals hold: \
    command succeeded is not Run success, accepted is pending, and unknown requires \
    reconciliation rather than starting new work.";

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
