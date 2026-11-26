//! Messages that open an inbox-dispatched bot run: a static peer-bot
//! harness layer, the frozen bot contract/rules/environment layer, and per-call
//! context as an ephemeral message.
use std::path::Path;

use rushdino_common::models::{Message, Role};

use crate::agent_manager::OversightLevel;

pub(crate) struct TeammateContract<'a> {
    pub system_prompt: &'a str,
    pub temperament: Option<&'a str>,
    pub rules: Option<&'a str>,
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
    // Layer 1: minimal static peer-bot harness (cacheable across runs).
    let mut harness_lines = vec![
        "## Core Rules".to_owned(),
        "- Reply in the same language as the requester/user.".to_owned(),
        "- Deliver only what you own with verified proof (file paths, diffs, command results, or quoted sources). Report blockers directly.".to_owned(),
        "- Follow your Rules & Permissions and peer agreements; never bypass host Security approvals or touch credentials.".to_owned(),
        "- Obey oversight strictly: `hand_over` runs autonomously, `review` stops before irreversible/external actions, `approve` asks before mutating/sending/deleting.".to_owned(),
    ];
    if tool_names.iter().any(|name| name == "bash") {
        harness_lines.push(TEAM_CLI.trim_start().to_owned());
    }
    let l1_harness = harness_lines.join("\n");

    // Layer 2: bot identity, self-declared rules, contract, workspace, and tool scope.
    let mut contract_sections = Vec::new();
    let base_prompt = contract.system_prompt.trim();
    if !base_prompt.is_empty() {
        contract_sections.push(base_prompt.to_owned());
    }
    if let Some(temperament) = contract.temperament.map(str::trim).filter(|s| !s.is_empty()) {
        contract_sections.push(format!("## Temperament\n{temperament}"));
    }
    if let Some(rules) = contract.rules.map(str::trim).filter(|s| !s.is_empty()) {
        contract_sections.push(format!("## Rules & Permissions\n{rules}"));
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

/// How a bot on the basic harness reaches RushDino (ADR 0045).
const TEAM_CLI: &str = "\n## RushDino CLI\nUse `message_agent` directly to message other bots or `main`. Drive RushDino via `rushdino` in `bash` (`rushdino agent list`/`get`/`create`, `rushdino space list`, `rushdino capabilities --json`, `rushdino memory search`, `rushdino catalog list --json`, `rushdino process start --name <name> -- <cmd>`).";

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
