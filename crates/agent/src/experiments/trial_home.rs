//! A Trial's own RushDino home: memory files and the SQLite state tools
//! write, seeded from the live home. Nothing runs a scheduler on it.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use sqlx::SqlitePool;
use walkdir::WalkDir;

use rushdino_common::{AppError, Result};

use crate::{conversation::ConversationManager, cron_manager::CronManager, memory::MemoryManager};

pub struct TrialHome {
    pub root: PathBuf,
    pub pool: Arc<SqlitePool>,
    pub memory: Arc<MemoryManager>,
    pub cron: Arc<CronManager>,
    pub conversation: Arc<ConversationManager>,
}

impl TrialHome {
    /// Copies the live home's Markdown files and `memory/`, and snapshots its database.
    pub async fn seed(live_home: &Path, live_pool: &SqlitePool, root: &Path) -> Result<Self> {
        fs::create_dir_all(root.join("tmp"))?;
        for item in fs::read_dir(live_home)? {
            let item = item?;
            let path = item.path();
            if path.is_file() && path.extension().is_some_and(|e| e == "md") {
                fs::copy(&path, root.join(item.file_name()))?;
            }
        }
        let memory = live_home.join("memory");
        for item in WalkDir::new(&memory)
            .follow_links(false)
            .into_iter()
            .flatten()
        {
            let rel = item.path().strip_prefix(live_home).map_err(|_| {
                AppError::Agent(format!(
                    "{} is outside the live home",
                    item.path().display()
                ))
            })?;
            if item.file_type().is_dir() {
                fs::create_dir_all(root.join(rel))?;
            } else if item.file_type().is_file() {
                fs::copy(item.path(), root.join(rel))?;
            }
        }
        let db = root.join("data.db");
        sqlx::query("VACUUM INTO ?1")
            .bind(db.to_string_lossy().into_owned())
            .execute(live_pool)
            .await?;
        let pool = Arc::new(rushdino_common::db::open_and_migrate(&db).await?);
        Ok(Self {
            root: root.to_path_buf(),
            memory: Arc::new(MemoryManager::new(root.to_path_buf())),
            cron: Arc::new(CronManager::new(pool.clone())),
            conversation: Arc::new(ConversationManager::new(pool.clone())),
            pool,
        })
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}
