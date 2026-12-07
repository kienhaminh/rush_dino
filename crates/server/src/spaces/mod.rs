//! Spaces (docs/features/spaces.md): a Space is a local folder the operator added, holding files
//! of many kinds (canvas, song, doc, code, media). Each opened file has one team chat with Main and
//! the bots, fenced to the Space folder, and the Space lists the Results the bots saved there.

mod files;
mod folders;
mod git;
pub(crate) mod kinds;
mod legacy;
mod safe_fs;
mod store;
mod turns;

use std::collections::HashMap;

use chrono::{SecondsFormat, Utc};
use rushdino_agent::{AgentRuntime, RunListFilter, RunState};

pub(crate) use files::TreeEntry;
pub(crate) use legacy::import_legacy_spaces;
pub(crate) use store::{
    insert_space, FileDetail, FileMessageRequest, NewResult, Presence, Space, SpaceResult,
    SpaceStore, OPERATOR_EDITOR,
};

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn is_active_run(state: RunState) -> bool {
    matches!(
        state,
        RunState::Queued | RunState::Running | RunState::AwaitingApproval | RunState::AwaitingInput
    )
}

/// Active runs by conversation id: `(run id, state)`.
async fn active_runs(runtime: &AgentRuntime) -> HashMap<String, (String, String)> {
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
