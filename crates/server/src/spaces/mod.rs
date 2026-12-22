//! My Space indexes a desktop catalog and owns file chats.
mod bot_access;
pub(crate) mod cursors;
mod files;
pub(crate) mod hybrid;
pub(crate) mod kinds;
pub(crate) mod local_jobs;
pub(crate) mod safe_fs;
mod store;
mod turns;

use std::collections::HashMap;

use chrono::{SecondsFormat, Utc};
use rushdino_agent::{AgentRuntime, RunListFilter, RunState};

pub(crate) use files::{clean_path, free_name};
pub(crate) use store::{
    require_personal, FileDetail, FileMessageRequest, Presence, Space, SpaceStore,
    PERSONAL_SPACE_ID,
};

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

const ACTIVE_RUN_STATES: [RunState; 4] = [
    RunState::Running,
    RunState::AwaitingApproval,
    RunState::AwaitingInput,
    RunState::Queued,
];

/// Active runs by conversation id: `(run id, state)`, of `conversation` alone when given. Each
/// active state is listed on its own, so a long-running turn is never pushed out by newer
/// finished runs.
async fn active_runs(
    runtime: &AgentRuntime,
    conversation: Option<&str>,
) -> HashMap<String, (String, String)> {
    let mut map = HashMap::new();
    for state in ACTIVE_RUN_STATES {
        let runs = match runtime
            .list_runs(RunListFilter {
                state: Some(state),
                conversation_id: conversation.map(str::to_owned),
                limit: 500,
                ..Default::default()
            })
            .await
        {
            Ok(runs) => runs,
            Err(err) => {
                tracing::warn!(
                    state = state.as_str(),
                    error = %err,
                    "failed to list active runs for Space"
                );
                continue;
            }
        };
        for run in runs {
            if let Some(conversation_id) = run.conversation_id {
                map.entry(conversation_id)
                    .or_insert_with(|| (run.id, run.state.as_str().to_owned()));
            }
        }
    }
    map
}
