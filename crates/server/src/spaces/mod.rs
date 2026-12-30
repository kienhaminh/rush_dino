//! My Space indexes a desktop catalog and owns file chats.
pub(crate) mod access;
mod artifact;
mod bot_access;
pub(crate) mod browse;
pub(crate) mod cursors;
mod files;
pub(crate) mod hybrid;
pub(crate) mod kinds;
pub(crate) mod local_jobs;
pub(crate) mod safe_fs;
mod store;

use chrono::{SecondsFormat, Utc};

pub(crate) use files::{clean_path, free_name};
pub(crate) use store::{
    require_personal, FileDetail, FileMessageRequest, Presence, Space, SpaceStore,
    PERSONAL_SPACE_ID,
};

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}
