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
    ("summary", "/api/system/summary", "Overall system status, provider, runs, conversations, and recent incidents"),
    ("host", "/api/system/host-metrics", "Host CPU, memory, and disk usage"),
    ("host-metrics", "/api/system/host-metrics", "Host CPU, memory, and disk usage"),
    ("doctor", "/api/system/doctor", "System diagnostic report"),
    ("capabilities", "/api/system/capabilities", "Installed local CLIs and provider connection capabilities"),
    ("soul-memory", "/api/system/soul-memory", "Core soul, bootstrap, identity, memory files, and injected context"),
    ("prompt", "/api/system/prompt", "Main's compiled system prompt layers"),
    ("tools", "/api/system/tools", "Registered agent tools"),
    ("dictation", "/api/dictation/capabilities", "Available dictation engines"),
    ("metrics", "/api/metrics", "Usage and cost metrics"),
    ("prompt-cache", "/api/metrics/prompt-cache", "Prompt cache hit rates and savings"),
    ("metrics-compare", "/api/metrics/compare", "Compare metrics between time periods"),
    ("bottlenecks", "/api/metrics/bottlenecks", "Slowest tools and execution steps"),
    ("usage", "/api/providers/usage", "Provider subscription quota usage"),
    ("logs", "/api/logs", "Runtime server logs (filterable via --query level=... -q q=... -q limit=...)"),
    ("traces", "/api/traces", "Execution traces list"),
    ("attention", "/api/attention", "Unified operator attention inbox across approvals, bots, blockers, routines, and spend"),
    ("team-activity", "/api/team-activity", "Agent team message activity"),
    ("progress", "/api/agents/progress", "Live progress of working agents"),
    ("loops", "/api/agent-loops", "Configured recurring agent loops"),
    ("background-runs", "/api/background-runs", "Background runs list"),
    ("input-requests", "/api/input-requests", "Pending approval and input questions"),
    ("conversations", "/api/conversations", "Owned conversations list"),
    ("sessions", "/api/sessions", "Chat sessions list"),
    ("agent-sessions", "/api/agent-sessions", "Agent sessions list"),
    ("agents", "/api/agents", "Configured peer bots"),
    ("tasks", "/api/tasks", "Kanban board bot tasks"),
    ("runs", "/api/runs", "Runs list"),
    ("processes", "/api/background-processes", "Managed background processes"),
    ("dreams", "/api/dreams", "Dreams list"),
    ("dreams-journal", "/api/dreams/journal", "Journal of dream proposals and applied changes"),
    ("dreams-records", "/api/dreams/records", "Derived memory records and guidance items"),
    ("dreams-calibration", "/api/dreams/calibration", "Guidance judgment calibration metrics"),
    ("dreams-proposals", "/api/dreams/skill-proposals", "Review-only skill proposals from dreams"),
    ("dreams-reviews", "/api/dreams/pending-skill-reviews", "Pending skill reviews across dream scopes"),
    ("pins", "/api/pinned-instructions", "Active pinned user instructions"),
    ("profiles", "/api/profiles", "Configured provider profiles (without secrets)"),
    ("typesafe", "/api/typesafe/connection", "Last TypeSafe connection test"),
    ("mcp", "/api/mcp/status", "Connected MCP server statuses and tool counts"),
    ("skills", "/api/skills", "Installed skills"),
    ("skill-catalog", "/api/skill-catalog", "Skills available in the catalog"),
    ("spaces", "/api/spaces", "Installed Spaces and enabled states"),
    ("spaces-catalog", "/api/spaces/catalog", "Bundled installable Space packages"),
    ("version", "/api/version/check", "Release version update check"),
    ("config", "/api/config", "Effective RushDino config (with secrets redacted for Main)"),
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
            "note": "Pass any alias or any read-only /api/... path (with optional --query key=value)",
        }));
    }

    let target = args.target.as_deref().ok_or_else(|| {
        AppError::Validation("missing target; pass `--list`, an alias, or an `/api/...` path".into())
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
    if !path_only.starts_with("/api/")
        || path_only.len() <= "/api/".len()
        || path_only.split('/').any(|segment| segment == "..")
    {
        return Err(AppError::Validation(format!(
            "inspect path `{base}` must start with `/api/` and contain no `..` segments"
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
mod tests {
    use super::resolve_inspect_path;

    #[test]
    fn resolves_builtin_aliases() {
        assert_eq!(
            resolve_inspect_path("summary", &[]).unwrap(),
            "/api/system/summary"
        );
        assert_eq!(
            resolve_inspect_path("Prompt-Cache", &[]).unwrap(),
            "/api/metrics/prompt-cache"
        );
        assert_eq!(resolve_inspect_path("logs", &[]).unwrap(), "/api/logs");
        assert_eq!(
            resolve_inspect_path("mcp", &[]).unwrap(),
            "/api/mcp/status"
        );
        assert_eq!(
            resolve_inspect_path("profiles", &[]).unwrap(),
            "/api/profiles"
        );
    }

    #[test]
    fn accepts_raw_api_paths_and_appends_encoded_query_params() {
        assert_eq!(
            resolve_inspect_path("/api/traces/abc-123", &[]).unwrap(),
            "/api/traces/abc-123"
        );
        assert_eq!(
            resolve_inspect_path(
                "logs",
                &["level=error".into(), "q=prompt cache & hit".into()]
            )
            .unwrap(),
            "/api/logs?level=error&q=prompt%20cache%20%26%20hit"
        );
        assert_eq!(
            resolve_inspect_path("/api/traces?status=ok", &["limit=10".into()]).unwrap(),
            "/api/traces?status=ok&limit=10"
        );
    }

    #[test]
    fn rejects_invalid_paths_traversals_and_malformed_queries() {
        for bad in [
            "",
            "/healthz",
            "/api/",
            "http://evil.example/api/logs",
            "etc/passwd",
            "/api/../healthz",
            "/api/logs/..",
            "/api/logs\nX-Injected: 1",
            "/api/logs#frag",
            "/api/logs with-space",
        ] {
            assert!(
                resolve_inspect_path(bad, &[]).is_err(),
                "{bad:?} should be rejected"
            );
        }

        for bad_query in ["missing_equals", "=empty_key"] {
            assert!(
                resolve_inspect_path("logs", &[bad_query.into()]).is_err(),
                "{bad_query:?} should be rejected"
            );
        }
    }
}
