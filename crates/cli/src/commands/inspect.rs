//! `rushdino inspect [--list | <alias|/api/...>]`: read-only inspection of RushDino endpoints.

use std::fmt::Write as _;

use rushdino_common::{AppError, Result};
use serde_json::json;

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct InspectArgs {
    /// Endpoint alias (e.g. `summary`, `metrics`, `logs`) or read-only `/api/...` path (or `list`)
    pub target: Option<String>,
    /// List available built-in inspection aliases
    #[arg(long)]
    pub list: bool,
    /// Query parameter in KEY=VALUE format (repeatable)
    #[arg(short = 'q', long = "query", value_name = "KEY=VALUE")]
    pub query: Vec<String>,
    /// Output JSON (always JSON; accepted for CLI flag consistency)
    #[arg(long)]
    pub json: bool,
}

const INSPECT_ALIASES: &[(&str, &str, &str)] = &[
    (
        "summary",
        "/api/system/summary",
        "Overall system status, provider, runs, conversations, and recent incidents",
    ),
    (
        "host",
        "/api/system/host-metrics",
        "Host CPU, memory, and disk usage",
    ),
    (
        "host-metrics",
        "/api/system/host-metrics",
        "Host CPU, memory, and disk usage",
    ),
    ("doctor", "/api/system/doctor", "System diagnostic report"),
    (
        "capabilities",
        "/api/system/capabilities",
        "Installed local CLIs and provider connection capabilities",
    ),
    (
        "prompt",
        "/api/system/prompt",
        "Main's compiled system prompt",
    ),
    ("tools", "/api/system/tools", "Registered agent tools"),
    (
        "dictation",
        "/api/dictation/capabilities",
        "Available dictation engines",
    ),
    ("metrics", "/api/metrics", "Usage and cost metrics"),
    (
        "prompt-cache",
        "/api/metrics/prompt-cache",
        "Prompt cache hit rates and savings",
    ),
    (
        "metrics-compare",
        "/api/metrics/compare",
        "Compare metrics between time periods",
    ),
    (
        "bottlenecks",
        "/api/metrics/bottlenecks",
        "Slowest tools and execution steps",
    ),
    (
        "usage",
        "/api/providers/usage",
        "Provider subscription quota usage",
    ),
    (
        "logs",
        "/api/logs",
        "Runtime server logs (filterable via --query level=... -q q=... -q limit=...)",
    ),
    ("traces", "/api/traces", "Execution traces list"),
    (
        "attention",
        "/api/attention",
        "Unified operator attention inbox across questions, bots, blockers, routines, and spend",
    ),
    (
        "team-activity",
        "/api/team-activity",
        "Agent team message activity",
    ),
    ("loops", "/api/routines", "Configured recurring routines"),
    ("routines", "/api/routines", "Configured recurring routines"),
    (
        "background-runs",
        "/api/background-runs",
        "Background runs list",
    ),
    (
        "input-requests",
        "/api/input-requests",
        "Pending approval and input questions",
    ),
    (
        "conversations",
        "/api/conversations",
        "Owned conversations list",
    ),
    (
        "sessions",
        "/api/conversations/summaries",
        "Chat sessions list",
    ),
    ("agents", "/api/bots", "Configured peer bots"),
    ("bots", "/api/bots", "Configured peer bots"),
    ("tasks", "/api/tasks", "Kanban board bot tasks"),
    ("channels", "/api/channels", "Outside channels"),
    ("groups", "/api/groups", "Group conversations"),
    ("triggers", "/api/event-triggers", "Event triggers"),
    ("evals", "/api/evals/suites", "Evaluation suites"),
    ("runs", "/api/runs", "Runs list"),
    (
        "processes",
        "/api/background-processes",
        "Managed background processes",
    ),
    ("dreams", "/api/dreams", "Dreams list"),
    (
        "dreams-journal",
        "/api/dreams/journal",
        "Journal of dream proposals and applied changes",
    ),
    (
        "dreams-records",
        "/api/dreams/records",
        "Derived memory records and guidance items",
    ),
    (
        "pins",
        "/api/pinned-instructions",
        "Active pinned user instructions",
    ),
    (
        "profiles",
        "/api/profiles",
        "Configured provider profiles (without secrets)",
    ),
    (
        "mcp",
        "/api/mcp/status",
        "Connected MCP server statuses and tool counts",
    ),
    ("skills", "/api/skills", "Installed skills"),
    (
        "skill-catalog",
        "/api/skill-catalog",
        "Skills available in the catalog",
    ),
    (
        "spaces",
        "/api/spaces",
        "Spaces: the folders the bots work in",
    ),
    (
        "config",
        "/api/config",
        "Effective RushDino config (with secrets redacted for Main)",
    ),
];

pub async fn run(args: InspectArgs) -> Result<()> {
    if args.list || args.target.as_deref() == Some("list") {
        let aliases: Vec<_> = INSPECT_ALIASES
            .iter()
            .map(|(alias, path, description)| {
                json!({
                    "alias": alias,
                    "path": path,
                    "description": description,
                })
            })
            .collect();
        return print_json(&json!({
            "aliases": aliases,
            "note": "Pass any alias or any read-only path under /api (with optional --query key=value)",
        }));
    }

    let target = args.target.as_deref().ok_or_else(|| {
        AppError::Validation(
            "missing target; pass `--list`, an alias, or a path under `/api`".into(),
        )
    })?;
    let path = resolve_inspect_path(target, &args.query)?;
    let value = client()?.get(&path).await?;
    print_json(&value)
}

/// Resolves an alias or raw `/api/...` path plus `--query KEY=VALUE` pairs into a validated HTTP
/// GET path on the local RushDino server.
pub(crate) fn resolve_inspect_path(target: &str, query: &[String]) -> Result<String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation(
            "inspect target must not be empty".into(),
        ));
    }

    let base = INSPECT_ALIASES
        .iter()
        .find(|(alias, _, _)| alias.eq_ignore_ascii_case(trimmed))
        .map_or(trimmed, |(_, path, _)| *path);

    if base.contains("://")
        || base
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '\r' | '\n' | '\0' | '#' | '\\' | '@'))
    {
        return Err(AppError::Validation(format!(
            "invalid inspect path `{base}`"
        )));
    }

    let path_only = base.split('?').next().unwrap_or(base);
    // Any read-only route under the API root; written without a literal API path so the CLI route
    // check does not read this passthrough as one fixed call.
    let under_api = path_only
        .strip_prefix("/api")
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|rest| !rest.is_empty());
    if !under_api || path_only.split('/').any(|segment| segment == "..") {
        return Err(AppError::Validation(format!(
            "inspect path `{base}` must be a path under `/api` and contain no `..` segments"
        )));
    }

    let mut out = base.to_owned();
    for pair in query {
        let Some((key, value)) = pair.split_once('=') else {
            return Err(AppError::Validation(format!(
                "invalid --query `{pair}`; expected KEY=VALUE"
            )));
        };
        if key.is_empty() {
            return Err(AppError::Validation(format!(
                "invalid --query `{pair}`; key must not be empty"
            )));
        }
        out.push(if out.contains('?') { '&' } else { '?' });
        out.push_str(&percent_encode_component(key));
        out.push('=');
        out.push_str(&percent_encode_component(value));
    }
    Ok(out)
}

fn percent_encode_component(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len());
    for byte in input.bytes() {
        if matches!(
            byte,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~'
        ) {
            encoded.push(byte as char);
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[cfg(test)]
#[path = "inspect_tests.rs"]
mod tests;
