//! Messages that open an inbox-dispatched bot run: one flat deterministic peer-bot
//! system prompt built from the bot's live contract/rules/guidance, plus per-call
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
    pub guidance: Option<&'a str>,
}

pub(crate) fn agent_run_messages(
    contract: TeammateContract<'_>,
    workspace: &Path,
    tool_names: &[String],
    context: &[(&str, Option<String>)],
) -> Vec<Message> {
    let mut harness_lines = vec![
        "## Core Rules".to_owned(),
        "- Reply in the same language as the requester/user.".to_owned(),
        "- Deliver only what you own with verified proof (file paths, diffs, command results, or quoted sources). Report blockers directly.".to_owned(),
        "- Follow your Rules & Permissions and peer agreements; never bypass host Security approvals or touch credentials.".to_owned(),
        "- Obey oversight strictly: `hand_over` runs autonomously, `review` stops before irreversible/external actions, `approve` asks before mutating/sending/deleting.".to_owned(),
        "- User messages include a `[sent <timestamp> | <timezone>]` header from the machine's clock; use the latest timestamp as the current date and time.".to_owned(),
    ];
    if tool_names.iter().any(|name| name == "bash") {
        harness_lines.push(TEAM_CLI.trim_start().to_owned());
    }
    let harness = harness_lines.join("\n");

    let mut sections_list = vec![harness];
    let base_prompt = contract.system_prompt.trim();
    if !base_prompt.is_empty() {
        sections_list.push(base_prompt.to_owned());
    }
    if let Some(temperament) = contract.temperament.map(str::trim).filter(|s| !s.is_empty()) {
        sections_list.push(format!("## Temperament\n{temperament}"));
    }
    if let Some(rules) = contract.rules.map(str::trim).filter(|s| !s.is_empty()) {
        sections_list.push(format!("## Rules & Permissions\n{rules}"));
    }
    if let Some(owns) = contract.owns.map(str::trim).filter(|s| !s.is_empty()) {
        sections_list.push(format!("## What You Own\n{owns}"));
    }
    if let Some(anti_jobs) = contract.anti_jobs.map(str::trim).filter(|s| !s.is_empty()) {
        sections_list.push(format!(
            "## Anti-Jobs (Never Do Without Approval)\n{anti_jobs}"
        ));
    }
    let effective_oversight = contract.oversight.unwrap_or(OversightLevel::Review);
    sections_list.push(format!(
        "## Oversight Level\n{}",
        effective_oversight.as_str()
    ));
    if let Some(proof) = contract
        .proof_requirements
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sections_list.push(format!("## Required Proof\n{proof}"));
    }
    if let Some(guidance) = contract.guidance.map(str::trim).filter(|s| !s.is_empty()) {
        sections_list.push(guidance.to_owned());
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
    sections_list.push(environment);

    let mut system = Message::new(new_id(), Role::System, sections_list.join("\n\n"));
    system.cache_breakpoint = Some(true);

    let context_sections: Vec<String> = context
        .iter()
        .filter_map(|(title, body)| body.as_ref().map(|body| format!("## {title}\n\n{body}")))
        .collect();
    let mut messages = vec![system];
    if !context_sections.is_empty() {
        let mut ephemeral = Message::new(new_id(), Role::User, context_sections.join("\n\n"));
        ephemeral.is_ephemeral = Some(true);
        messages.push(ephemeral);
    }
    messages
}

/// How a bot on the basic harness reaches RushDino in-process tools.
const TEAM_CLI: &str = "\n## Team & Backend Tools\nUse in-process tools directly instead of running `rushdino` CLI commands: `message_agent` (talk to teammates or `main`), `team_tasks` (shared Kanban cards and read-only roster inspection), `memory` (search memory, past conversations, or inbox), `list_spaces` (discover Spaces) and enabled Space tools such as `build_space`, `research_space`, `office_space`, or `design_space` (read/update enabled Spaces), `capabilities` (check local CLI/provider readiness), `background_process` (long-lived processes), and `generate_image`.";

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
