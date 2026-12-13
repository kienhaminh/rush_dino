mod store;
mod template;

pub use template::{
    default_avatar_for_new_bot, default_avatar_for_roster, default_main_template,
    shown_avatar_color, validate_avatar, AgentTemplate, BotAvatarSpec, BOT_AVATAR_COLORS,
    BOT_AVATAR_EXPRESSIONS, BOT_AVATAR_SHAPES, MAIN_BOT_SLUG,
};

use std::{
    collections::BTreeMap,
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, RwLock},
};

use sqlx::SqlitePool;

use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};

/// A reviewed UUID cannot select a new bot that reuses a former slug.
#[derive(PartialEq, sqlx::FromRow, serde::Serialize)]
pub(crate) struct PeerIdentity {
    pub id: String,
    display_name: String,
    pub slug: String,
    #[serde(skip)]
    updated_at: String,
}

impl PeerIdentity {
    pub async fn roster<'a>(
        conn: impl sqlx::Executor<'a, Database = sqlx::Sqlite>,
    ) -> Result<Vec<Self>> {
        Ok(sqlx::query_as(
            "SELECT id, slug, display_name, updated_at FROM bots WHERE is_main=0 ORDER BY id",
        )
        .fetch_all(conn)
        .await?)
    }

    pub async fn verify(conn: &mut sqlx::SqliteConnection, expected: &[Self]) -> Result<()> {
        if Self::roster(conn).await? != expected {
            return Err(AppError::Conflict(
                "The team changed during review. Recheck the roster.".into(),
            ));
        }
        Ok(())
    }
}

/// Manages bot definitions backed by SQLite `bots` and per-bot workspace folders under
/// `agents_dir`.
#[derive(Clone)]
pub struct AgentManager {
    pub(super) agents_dir: PathBuf,
    pub(super) pool: Option<Arc<SqlitePool>>,
    pub(super) bots: Arc<RwLock<BTreeMap<String, AgentTemplate>>>,
    pub(super) deletion_hook: Arc<RwLock<Option<DeletionHook>>>,
    pub(super) mutation_lock: Arc<tokio::sync::Mutex<()>>,
}

type DeletionHook =
    Arc<dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync>;

impl AgentManager {
    /// Creates an in-memory manager (for isolated unit tests without a DB pool).
    pub fn new(agents_dir: PathBuf) -> Self {
        Self {
            agents_dir,
            pool: None,
            bots: Arc::new(RwLock::new(BTreeMap::new())),
            deletion_hook: Arc::default(),
            mutation_lock: Arc::default(),
        }
    }

    /// Creates a SQLite-backed manager. Call `hydrate().await` after construction.
    pub fn with_pool(pool: Arc<SqlitePool>, agents_dir: PathBuf) -> Self {
        Self {
            agents_dir,
            pool: Some(pool),
            bots: Arc::new(RwLock::new(BTreeMap::new())),
            deletion_hook: Arc::default(),
            mutation_lock: Arc::default(),
        }
    }

    /// Installs server-owned cleanup for bot-associated services.
    pub fn set_deletion_hook(&self, hook: DeletionHook) {
        *self
            .deletion_hook
            .write()
            .expect("deletion hook lock poisoned") = Some(hook);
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
