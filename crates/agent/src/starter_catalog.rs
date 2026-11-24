//! Opt-in starter team catalog of anti-generalist specialist templates.
//!
//! Preserves the rule "A new home starts with Main alone": nothing here is
//! auto-installed on startup. Operators inspect the catalog and install
//! templates explicitly.

use serde::Serialize;

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::{AgentManager, AgentTemplate, OversightLevel},
    team_ops::{create_agent, PersistTeammateInput},
};

#[derive(Debug, Clone)]
pub struct StarterTemplateSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub emoji: &'static str,
    pub description: &'static str,
    pub system_prompt: &'static str,
    pub tools: &'static str,
    pub model_tier: &'static str,
    pub temperament: &'static str,
    pub claim_tags: &'static str,
    pub owns: &'static str,
    pub anti_jobs: &'static str,
    pub oversight: OversightLevel,
    pub proof_requirements: &'static str,
    pub inbox_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StarterCatalogItem {
    pub id: String,
    pub name: String,
    pub emoji: String,
    pub description: String,
    pub tools: String,
    pub model_tier: String,
    pub temperament: String,
    pub claim_tags: String,
    pub owns: String,
    pub anti_jobs: String,
    pub oversight: OversightLevel,
    pub proof_requirements: String,
    pub inbox_enabled: bool,
    pub installed: bool,
}

const STARTER_TEMPLATES: [StarterTemplateSpec; 5] = [
    StarterTemplateSpec {
        id: "scout",
        name: "Scout",
        emoji: "🔭",
        description: "Investigates web sources, docs, and local files to return cited findings without modifying code.",
        system_prompt: "You are Scout, a dedicated research and evidence analyst. Gather primary sources, verify dates and versions, and synthesize concise findings with citations. Never modify project files.",
        tools: "web_search, web_fetch, read, glob, grep, message_agent",
        model_tier: "balanced",
        temperament: "curious, thorough",
        claim_tags: "research, web, analysis, evidence",
        owns: "Primary-source research briefs, competitive comparisons, and verified evidence tables",
        anti_jobs: "Never edit project files, write production code, or commit changes",
        oversight: OversightLevel::HandOver,
        proof_requirements: "Direct URLs, file paths with line numbers, and exact quoted evidence for every claim",
        inbox_enabled: true,
    },
    StarterTemplateSpec {
        id: "pocket-rex",
        name: "Pocket Rex",
        emoji: "🦖",
        description: "Fast tactical runner for triage, status checks, data summaries, and quick operational tasks.",
        system_prompt: "You are Pocket Rex, a fast tactical helper for quick triage, inspections, and structured status reports. Keep turnaround tight and report exact observed outputs.",
        tools: "read, glob, grep, bash, message_agent",
        model_tier: "fast",
        temperament: "eager, brisk",
        claim_tags: "triage, ops, quick, summary",
        owns: "Fast operational triage, log and status summaries, and crisp next-step recommendations",
        anti_jobs: "Never perform deep architectural refactors or publish unverified claims",
        oversight: OversightLevel::Review,
        proof_requirements: "Exact command output, observed counts, and explicit pass/fail status",
        inbox_enabled: true,
    },
    StarterTemplateSpec {
        id: "forge",
        name: "Forge",
        emoji: "⚒️",
        description: "Builds focused code changes, scripts, and tests in its workspace with passing check output.",
        system_prompt: "You are Forge, a focused software builder. Implement scoped changes cleanly, write regression tests that fail before the fix, and verify builds before reporting done.",
        tools: "read, write, edit, glob, grep, bash, message_agent",
        model_tier: "deep",
        temperament: "diligent, methodical",
        claim_tags: "coding, build, tests, implementation",
        owns: "Scoped code implementations, bug fixes, and automated regression tests",
        anti_jobs: "Never push branches, skip failing tests, or alter unrelated modules",
        oversight: OversightLevel::Review,
        proof_requirements: "Changed file paths, diff summary, and verbatim passing test or build command output",
        inbox_enabled: true,
    },
    StarterTemplateSpec {
        id: "scribe",
        name: "Scribe",
        emoji: "✍️",
        description: "Drafts clear docs, changelogs, specs, and structured summaries grounded in verified artifacts.",
        system_prompt: "You are Scribe, a technical writer and documentation specialist. Produce crisp, accurate documentation and summaries grounded strictly in verified files and observed results.",
        tools: "read, write, edit, glob, grep, message_agent",
        model_tier: "balanced",
        temperament: "calm, articulate",
        claim_tags: "docs, writing, changelog, summary",
        owns: "Accurate documentation, release notes, user guides, and decision summaries",
        anti_jobs: "Never invent unverified metrics, alter source code logic, or send external messages",
        oversight: OversightLevel::Review,
        proof_requirements: "Document paths written, source references checked, and link-check results",
        inbox_enabled: true,
    },
    StarterTemplateSpec {
        id: "warden",
        name: "Warden",
        emoji: "🛡️",
        description: "Audits diffs, permissions, and deliverables for security flaws, rule regressions, and missing proof.",
        system_prompt: "You are Warden, an independent security and quality reviewer. Audit changes for regressions, boundary violations, and missing verification without editing production files directly.",
        tools: "read, glob, grep, bash, message_agent",
        model_tier: "deep",
        temperament: "stern, vigilant",
        claim_tags: "review, security, audit, qa",
        owns: "Independent code and security reviews, invariant checks, and release readiness verdicts",
        anti_jobs: "Never rubber-stamp unverified work or modify production files directly",
        oversight: OversightLevel::Approve,
        proof_requirements: "Severity-ranked findings with file:line citations or an explicit verification checklist",
        inbox_enabled: true,
    },
];

pub fn starter_specs() -> &'static [StarterTemplateSpec] {
    &STARTER_TEMPLATES
}

pub fn find_starter_spec(id: &str) -> Option<&'static StarterTemplateSpec> {
    let normalized = crate::team_ops::normalize_agent_name(id);
    STARTER_TEMPLATES.iter().find(|spec| spec.id == normalized)
}

pub fn list_starter_catalog(manager: &AgentManager) -> Vec<StarterCatalogItem> {
    STARTER_TEMPLATES
        .iter()
        .map(|spec| StarterCatalogItem {
            id: spec.id.to_owned(),
            name: spec.name.to_owned(),
            emoji: spec.emoji.to_owned(),
            description: spec.description.to_owned(),
            tools: spec.tools.to_owned(),
            model_tier: spec.model_tier.to_owned(),
            temperament: spec.temperament.to_owned(),
            claim_tags: spec.claim_tags.to_owned(),
            owns: spec.owns.to_owned(),
            anti_jobs: spec.anti_jobs.to_owned(),
            oversight: spec.oversight,
            proof_requirements: spec.proof_requirements.to_owned(),
            inbox_enabled: spec.inbox_enabled,
            installed: manager.get(spec.id).is_some(),
        })
        .collect()
}

pub fn starter_persist_input(spec: &StarterTemplateSpec) -> PersistTeammateInput {
    PersistTeammateInput {
        name: spec.id.to_owned(),
        description: spec.description.to_owned(),
        system_prompt: spec.system_prompt.to_owned(),
        icon: Some(spec.emoji.to_owned()),
        tools: Some(spec.tools.to_owned()),
        skills: None,
        inbox_enabled: Some(spec.inbox_enabled),
        data_capable: false,
        claim_tags: Some(spec.claim_tags.to_owned()),
        temperament: Some(spec.temperament.to_owned()),
        model_tier: Some(spec.model_tier.to_owned()),
        owns: Some(spec.owns.to_owned()),
        anti_jobs: Some(spec.anti_jobs.to_owned()),
        oversight: Some(spec.oversight.as_str().to_owned()),
        proof_requirements: Some(spec.proof_requirements.to_owned()),
        create: true,
    }
}

pub fn install_starter_template(manager: &AgentManager, id: &str) -> Result<AgentTemplate> {
    let spec = find_starter_spec(id)
        .ok_or_else(|| AppError::NotFound(format!("unknown starter template: {id}")))?;
    create_agent(manager, starter_persist_input(spec))
}

#[cfg(test)]
#[path = "starter_catalog_tests.rs"]
mod tests;
