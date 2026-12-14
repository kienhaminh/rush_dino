//! Moving one server's state to another (docs/features/operations.md, "Moving state between
//! servers"). An export writes an encrypted bundle of the database, the runtime home's carried
//! folders, the portable settings and, unless left out, the secrets. An import checks and stages
//! a bundle; the server applies it when it next starts, replacing its state or merging the
//! bundle into it, after setting the state it changes aside, so `rushdino state undo` can bring
//! that back. The receiving server keeps its identity
//! (API secret, paired desktops, connect codes, Tailscale and update state).

mod bundle;
mod classify;
mod context;
mod export;
mod git;
mod hand_over;
mod import;
mod inventory;
pub(crate) use inventory::inventory;
pub use inventory::MergeHints;
mod jobs;
mod linked;
mod merge;
mod merge_home;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub use bundle::{random_key, BundleKey, FORMAT};
pub use export::{export_bundle, ExportOptions};
pub(crate) use hand_over::{complete_hand_over, pause_hand_over, resume_hand_over};
pub use hand_over::{current as current_hand_over, HandOver, HandOverState};
pub use import::{
    apply_pending, inspect, is_pending, last_result, needs_passphrase, stage_import, stage_undo,
    ApplyOutcome, ImportMode, ImportTarget, LastResult, StagedImport,
};
pub(crate) use jobs::TransferJobs;
pub use jobs::{Job, JobStatus};
pub use linked::{linked_spaces, LinkedMode, LinkedSpace};

/// The runtime-home folder for exports, staged imports and the state an import replaced. It is
/// private like `updates/`: bots' file tools and shells cannot reach it.
pub const DIR: &str = "state-transfer";

/// What a bundle holds, readable without its key.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    /// The RushDino version that made it.
    pub app_version: String,
    /// The newest migration its database ran; a server that does not know it refuses the bundle.
    pub schema_version: i64,
    pub server_name: String,
    pub created_at: String,
    /// Whether it carries the API keys, bot tokens and connector sign-ins.
    pub secrets: bool,
    /// Whether it carries traces and logs.
    pub traces: bool,
    /// Whether the source handed its work over (Telegram, routines and provider sign-ins move
    /// with it) rather than keeping it.
    pub hand_over: bool,
    pub files: u64,
    pub file_bytes: u64,
    pub database_bytes: u64,
    /// Rows of the main kinds of data, for the operator to check.
    pub counts: BTreeMap<String, i64>,
}

/// `home`'s private transfer folder, made owner-only when it is created.
fn transfer_dir(home: &Path) -> std::io::Result<PathBuf> {
    let dir = home.join(DIR);
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(dir)
}

/// Where exports wait to be downloaded.
pub fn exports_dir(home: &Path) -> std::io::Result<PathBuf> {
    let dir = transfer_dir(home)?.join("exports");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// The runtime home a transfer reads and replaces: the folder of `config_path`, which holds
/// `credentials.toml` too and must also be the server's `data_dir`. A server whose `data_dir`
/// points elsewhere keeps its files in two places, which a bundle does not describe, so it is
/// refused.
pub fn transfer_home(config_path: &Path, data_dir: &Path) -> rushdino_common::Result<PathBuf> {
    let home = config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let same = home == data_dir
        || matches!(
            (home.canonicalize(), data_dir.canonicalize()),
            (Ok(a), Ok(b)) if a == b
        );
    if !same {
        return Err(rushdino_common::AppError::Validation(format!(
            "moving state needs the data folder to be the RushDino home ({}); this server's \
             data_dir is {}",
            home.display(),
            data_dir.display()
        )));
    }
    Ok(home)
}

/// The name the manifest gives this server.
pub fn server_name() -> String {
    crate::devices::server_display_name()
}

#[cfg(test)]
#[path = "transfer_tests.rs"]
mod tests;
