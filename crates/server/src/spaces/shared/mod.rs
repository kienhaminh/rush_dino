//! Cross-Space shared domain helpers (`git`, `safe_fs`, `mission_lifecycle`, `turns`).

use std::collections::HashMap;

use chrono::{SecondsFormat, Utc};
use rushdino_agent::{AgentRuntime, RunListFilter, RunState};

pub(crate) mod git;
pub(crate) mod mission_lifecycle;
pub(crate) mod safe_fs;
pub(crate) mod turns;

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(crate) fn slugify(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed
    }
}

pub(crate) fn is_active_run(state: RunState) -> bool {
    matches!(
        state,
        RunState::Queued
            | RunState::Running
            | RunState::AwaitingApproval
            | RunState::AwaitingInput
    )
}

pub(crate) async fn active_runs_map_from(
    runtime: &AgentRuntime,
) -> HashMap<String, (String, String)> {
    let Ok(runs) = runtime
        .list_runs(RunListFilter {
            limit: 100,
            ..Default::default()
        })
        .await
    else {
        return HashMap::new();
    };
    let mut map = HashMap::new();
    for run in runs {
        if is_active_run(run.state) {
            if let Some(conversation_id) = run.conversation_id {
                map.entry(conversation_id)
                    .or_insert_with(|| (run.id, format!("{:?}", run.state).to_ascii_lowercase()));
            }
        }
    }
    map
}
