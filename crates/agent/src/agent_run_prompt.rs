//! Messages that open an inbox-dispatched agent run: a static teammate
//! harness layer, the frozen teammate contract/environment layer, and per-call
//! context as an ephemeral message.
use std::path::Path;

use rushdino_common::models::{Message, Role};

use crate::agent_manager::OversightLevel;

pub(crate) struct TeammateContract<'a> {
    pub system_prompt: &'a str,
    pub owns: Option<&'a str>,
    pub anti_jobs: Option<&'a str>,
    pub oversight: Option<OversightLevel>,
    pub proof_requirements: Option<&'a str>,
}

pub(crate) fn agent_run_messages(
    contract: TeammateContract<'_>,
    workspace: &Path,
    tool_names: &[String],
    context: &[(&str, Option<String>)],
) -> Vec<Message> {
    // Layer 1: static teammate harness (cacheable across runs).
    let mut harness_lines = vec![
        "## Teammate Operating Contract".to_owned(),
        "- Deliver only what you own, and include concrete proof (file paths, diffs, command results, or quoted sources) before claiming completion.".to_owned(),
        "- Report blockers or missing context directly to the requester instead of guessing or fabricating unseen facts.".to_owned(),
        "- Obey all Anti-Jobs and your Oversight level strictly:".to_owned(),
        "  - `hand_over`: complete scoped work autonomously and return verified proof.".to_owned(),
        "  - `review`: prepare drafts, proposals, or local checks only; stop before external sends, merges, or irreversible mutations.".to_owned(),
        "  - `approve`: stop and return a concrete approval request before mutating, sending, spending, or deleting.".to_owned(),
    ];
    if tool_names.iter().any(|name| name == "bash") {
        harness_lines.push(TEAM_CLI.trim_start().to_owned());
    }
    let l1_harness = harness_lines.join("\n");

    // Layer 2: teammate identity, Bot contract, workspace, and tool scope.
    let mut contract_sections = Vec::new();
    let base_prompt = contract.system_prompt.trim();
    if !base_prompt.is_empty() {
        contract_sections.push(base_prompt.to_owned());
    }
    if let Some(owns) = contract.owns.map(str::trim).filter(|s| !s.is_empty()) {
        contract_sections.push(format!("## What You Own\n{owns}"));
    }
    if let Some(anti_jobs) = contract.anti_jobs.map(str::trim).filter(|s| !s.is_empty()) {
        contract_sections.push(format!(
            "## Anti-Jobs (Never Do Without Approval)\n{anti_jobs}"
        ));
    }
    let effective_oversight = contract.oversight.unwrap_or(OversightLevel::Review);
    contract_sections.push(format!(
        "## Oversight Level\n{}",
        effective_oversight.as_str()
    ));
    if let Some(proof) = contract
        .proof_requirements
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        contract_sections.push(format!("## Required Proof\n{proof}"));
    }

    let mut environment = format!(
        "## Workspace\nYour working directory is: {}\n\
         Confine all file operations to this directory unless explicitly instructed otherwise.",
        workspace.display()
    );
    if !tool_names.is_empty() {
        environment.push_str(&format!(
            "\n\n## Available Tools\nYour tool scope is: {}.\n\
             Do not attempt to call tools outside this scope.",
            tool_names.join(", ")
        ));
    }
    contract_sections.push(environment);
    let l2_contract = contract_sections.join("\n\n");

    let layers = vec![l1_harness, l2_contract];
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
const TEAM_CLI: &str = "\n## RushDino CLI\nRushDino itself is driven with the `rushdino` CLI in `bash`, run as you: \
    `rushdino agent message <teammate> --message ...` messages a teammate, `rushdino agent inbox` \
    reads your unread messages, `rushdino memory search \"<terms>\"` answers from Memory yourself, and \
    `rushdino session search` recalls past work. `rushdino image generate --prompt \"...\" --name <snake_case>` makes an \
    image; it takes minutes, so set `timeoutSeconds` >= 200. Discover commands with \
    `rushdino catalog list --json`, `rushdino catalog describe --command-id <scope.operation> --json`, \
    and `--help`. Run catalog commands emit one JSON envelope on stdout without `--json`. Load `agent-cli` for \
    Run strategy and recovery. Start servers and watchers with `rushdino process start --name <name> -- <command>` (never \
    `&` in `bash`) and stop them when done. Report completion only when completion signals hold: \
    command succeeded is not Run success, `accepted` is pending, and `unknown` requires reconciliation rather than starting new work.";

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
