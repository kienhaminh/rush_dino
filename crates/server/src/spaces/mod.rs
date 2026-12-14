//! A Space holds files, file chats and published Results. New Spaces have their own storage.
//! Operators can also link an existing folder. Each file chat works within its Space.

mod bot_access;
pub(crate) mod cursors;
pub(crate) mod delivery_recovery;
mod files;
mod folders;
mod git;

pub(crate) use bot_access::ResultRequest;
pub(crate) use git::{clone as git_clone, clone_name, git};

/// Runs a hardened `git` command; its output when it succeeded.
pub(crate) async fn git_run(command: tokio::process::Command) -> Option<Vec<u8>> {
    git::run(command).await.ok().map(|output| output.stdout)
}
pub(crate) mod hybrid;
pub(crate) mod kinds;
mod legacy;
pub(crate) mod local_jobs;
mod reviews;
pub(crate) mod safe_fs;
mod store;
mod turns;

use std::collections::HashMap;

use chrono::{SecondsFormat, Utc};
use rushdino_agent::{AgentRuntime, RunListFilter, RunState};

pub(crate) use files::{clean_path, free_name, TreeEntry};
pub(crate) use legacy::import_legacy_spaces;
pub(crate) use store::{
    insert_space, FileDetail, FileMessageRequest, NewResult, Presence, Space, SpaceResult,
    SpaceStore, OPERATOR_EDITOR,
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
        let Ok(runs) = runtime
            .list_runs(RunListFilter {
                state: Some(state),
                conversation_id: conversation.map(str::to_owned),
                limit: 500,
                ..Default::default()
            })
            .await
        else {
            continue;
        };
        for run in runs {
            if let Some(conversation_id) = run.conversation_id {
                map.entry(conversation_id)
                    .or_insert_with(|| (run.id, format!("{:?}", run.state).to_ascii_lowercase()));
            }
        }
    }
    map
}
