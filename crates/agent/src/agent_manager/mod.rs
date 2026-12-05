mod store;
mod template;

pub use template::{
    default_avatar_for_new_bot, default_main_template, shown_avatar_color, validate_avatar,
    AgentTemplate, BotAvatarSpec, BOT_AVATAR_COLORS,
    BOT_AVATAR_EXPRESSIONS, BOT_AVATAR_SHAPES, MAIN_BOT_ID,
};

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use sqlx::SqlitePool;

use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};

/// Manages bot definitions backed by SQLite `bots`, per-bot workspace folders under
/// `agents_dir`, and transient bots contributed by currently enabled Spaces.
#[derive(Clone)]
pub struct AgentManager {
    pub(super) agents_dir: PathBuf,
    pub(super) pool: Option<Arc<SqlitePool>>,
    pub(super) bots: Arc<RwLock<BTreeMap<String, AgentTemplate>>>,
}

impl AgentManager {
    /// Creates an in-memory manager (for isolated unit tests without a DB pool).
    pub fn new(agents_dir: PathBuf) -> Self {
        Self {
            agents_dir,
            pool: None,
            bots: Arc::new(RwLock::new(BTreeMap::new())),
        }
    }

    /// Creates a SQLite-backed manager. Call `hydrate().await` after construction.
    pub fn with_pool(pool: Arc<SqlitePool>, agents_dir: PathBuf) -> Self {
        Self {
            agents_dir,
            pool: Some(pool),
            bots: Arc::new(RwLock::new(BTreeMap::new())),
        }
    }

    pub fn agents_dir(&self) -> &Path {
        &self.agents_dir
    }

    /// Rejects names that could escape the workspace directory via path traversal,
    /// or whose conversation id (lowercased, spaces to dashes) collides with `desktop`.
    pub(super) fn validate_name(name: &str) -> Result<()> {
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.starts_with('.') {
            return Err(AppError::Validation(format!(
                "invalid agent name: {name:?}"
            )));
        }
        let normalized = name.to_lowercase().replace(' ', "-");
        if normalized == DESKTOP_CONVERSATION_ID {
            return Err(AppError::Validation(format!(
                "agent name {name:?} is reserved for the desktop conversation"
            )));
        }
        Ok(())
    }
}

pub(super) fn non_empty_opt(raw: String) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}
