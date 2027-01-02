//! Shared server state backed by `rushdino_agent` stores and the hot-reloadable [`ProviderHub`].
use std::{path::PathBuf, sync::Arc, time::Instant};

use rushdino_agent::{
    bootstrap,
    dreaming::DreamStore,
    memory::MemoryStore,
    plugin::PluginManager,
    react_loop::ModelClient,
    routine::RoutineStore,
    sandbox::{Sandbox, SandboxConfig},
    session::SessionStore,
    task::TaskStore,
    trace::TraceStore,
};
use rushdino_common::{
    AppConfig, CredentialsConfig, Result, db, init, models::DESKTOP_CONVERSATION_ID,
};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::provider::ProviderHub;
use crate::{
    http::auth::{self, HmacAuth},
    runtime::{CacheScheduler, OAuthManager, OpenRouterAuth, RunBus, TaskDispatcher},
    store::{BotStore, IdempotencyStore},
};

pub use crate::constants::DB_FILENAME;

#[derive(Clone)]
pub struct AppState {
    pub store: SessionStore,
    pub memory: MemoryStore,
    pub dreams: DreamStore,
    pub dream_lock: Arc<AsyncMutex<()>>,
    pub bots: Arc<BotStore>,
    pub idempotency: Arc<IdempotencyStore>,
    pub plugins: PluginManager,
    pub traces: TraceStore,
    pub routines: RoutineStore,
    pub tasks: TaskStore,
    pub task_dispatcher: Arc<TaskDispatcher>,
    pub sandbox: Arc<Sandbox>,
    pub providers: Arc<ProviderHub>,
    pub oauth: Arc<OAuthManager>,
    pub openrouter: Arc<OpenRouterAuth>,
    pub work_dir: PathBuf,
    pub bus: Arc<RunBus>,
    pub cache: Arc<CacheScheduler>,
    pub auth: Arc<HmacAuth>,
    pub shutdown: CancellationToken,
    pub start_time: Instant,
    pub epoch_id: String,
}

impl AppState {
    /// Boots server state from `~/.rushdino/` (`config.toml`, `credentials.toml`, `sessions.db`).
    pub async fn from_disk(api_secret: Option<String>) -> Result<Self> {
        Self::from_disk_with(api_secret, false, false).await
    }

    /// Boots server state in dev mode: auto-resets `sessions.db` on migration conflict,
    /// and wipes it upfront when `fresh` is true.
    pub async fn from_disk_dev(api_secret: Option<String>, fresh: bool) -> Result<Self> {
        Self::from_disk_with(api_secret, true, fresh).await
    }

    async fn from_disk_with(
        api_secret: Option<String>,
        dev_db: bool,
        fresh_db: bool,
    ) -> Result<Self> {
        let home = init::ensure_rushdino_dir()?;
        let config_path = home.join("config.toml");
        let config = AppConfig::load_from_path(&config_path)?;
        let credentials_path = home.join("credentials.toml");
        let credentials =
            CredentialsConfig::load_from_path(&credentials_path)?.with_env_fallbacks();
        let secret = auth::resolve_secret(api_secret, &credentials, &credentials_path)?;

        let db_path = config.data_dir.join(DB_FILENAME);
        let pool = if dev_db {
            if fresh_db {
                tracing::info!(path = %db_path.display(), "clearing dev database before startup");
                db::reset_file(&db_path).await?;
            }
            db::open_dev(&db_path).await?
        } else {
            db::open_path(&db_path).await?
        };
        let store = SessionStore::from_pool(pool.clone()).await?;
        let _ = store.reset_stale_running().await?;
        ensure_default_desktop_session(&store).await?;
        let memory = MemoryStore::from_pool(pool.clone()).await?;
        let dreams = DreamStore::from_pool(pool.clone()).await?;
        let bots = Arc::new(BotStore::new(pool.clone()).await?);
        let idempotency = Arc::new(IdempotencyStore::new(pool.clone()));
        let traces = TraceStore::from_pool(pool.clone()).await?;
        let routines = RoutineStore::from_pool(pool.clone()).await?;
        let tasks = TaskStore::from_pool(pool.clone()).await?;
        let _ = tasks.reset_stale_in_progress().await?;
        let plugins =
            PluginManager::new(pool.clone(), home.join("skills"), home.join("plugins")).await?;

        let work_dir = init::work_dir(&config.data_dir);
        let sandbox =
            Arc::new(Sandbox::new(pool, SandboxConfig::from_app_config(&config, &work_dir)).await?);
        let providers = Arc::new(ProviderHub::from_disk(
            config_path,
            credentials_path,
            config,
            credentials,
        ));

        let state = Self {
            store,
            memory,
            dreams,
            dream_lock: Arc::new(AsyncMutex::new(())),
            bots,
            idempotency,
            plugins,
            traces,
            routines,
            tasks,
            task_dispatcher: Arc::new(TaskDispatcher::new()),
            sandbox,
            providers,
            oauth: Arc::new(OAuthManager::new()),
            openrouter: Arc::new(OpenRouterAuth::new()),
            work_dir,
            bus: Arc::new(RunBus::new()),
            cache: Arc::new(CacheScheduler::new()),
            auth: Arc::new(HmacAuth::new(secret)),
            shutdown: CancellationToken::new(),
            start_time: Instant::now(),
            epoch_id: Uuid::new_v4().to_string(),
        };
        state.seed_welcome().await?;
        Ok(state)
    }

    /// Lightweight constructor for integration tests with an injected `ModelClient` and SQLite
    /// store.
    pub async fn for_test(
        store: SessionStore,
        work_dir: PathBuf,
        model: Option<Arc<dyn ModelClient>>,
        api_secret: &str,
    ) -> Result<Self> {
        ensure_default_desktop_session(&store).await?;
        let memory = MemoryStore::from_pool(store.pool().clone()).await?;
        let dreams = DreamStore::from_pool(store.pool().clone()).await?;
        let bots = Arc::new(BotStore::new(store.pool().clone()).await?);
        let idempotency = Arc::new(IdempotencyStore::new(store.pool().clone()));
        let traces = TraceStore::from_pool(store.pool().clone()).await?;
        let routines = RoutineStore::from_pool(store.pool().clone()).await?;
        let tasks = TaskStore::from_pool(store.pool().clone()).await?;
        let plugins = PluginManager::new(
            store.pool().clone(),
            work_dir.join("skills"),
            work_dir.join("plugins"),
        )
        .await?;
        let config = AppConfig {
            data_dir: work_dir.clone(),
            ..AppConfig::default()
        };
        let sandbox = Arc::new(
            Sandbox::new(
                store.pool().clone(),
                SandboxConfig::from_app_config(&config, &work_dir),
            )
            .await?,
        );
        let providers = Arc::new(ProviderHub::for_test(
            work_dir.join("config.toml"),
            work_dir.join("credentials.toml"),
            config,
            model,
        ));
        Ok(Self {
            store,
            memory,
            dreams,
            dream_lock: Arc::new(AsyncMutex::new(())),
            bots,
            idempotency,
            plugins,
            traces,
            routines,
            tasks,
            task_dispatcher: Arc::new(TaskDispatcher::new()),
            sandbox,
            providers,
            oauth: Arc::new(OAuthManager::new()),
            openrouter: Arc::new(OpenRouterAuth::new()),
            work_dir,
            bus: Arc::new(RunBus::new()),
            cache: Arc::new(CacheScheduler::new()),
            auth: Arc::new(HmacAuth::new(auth::decode_secret(api_secret))),
            shutdown: CancellationToken::new(),
            start_time: Instant::now(),
            epoch_id: Uuid::new_v4().to_string(),
        })
    }

    pub fn chat_ready(&self) -> bool {
        self.providers.chat_ready()
    }

    pub async fn ensure_default_session(&self) -> Result<()> {
        ensure_default_desktop_session(&self.store).await
    }

    pub async fn seed_welcome(&self) -> Result<bool> {
        let main = self.bots.get(crate::constants::MAIN_BOT_ID).await?;
        bootstrap::seed_if_fresh(
            &self.store,
            &self.memory,
            DESKTOP_CONVERSATION_ID,
            &main.id,
            &main.name,
        )
        .await
    }
}

async fn ensure_default_desktop_session(store: &SessionStore) -> Result<()> {
    store
        .ensure_bot_session(
            DESKTOP_CONVERSATION_ID,
            crate::constants::MAIN_BOT_ID,
            "Main",
        )
        .await
}
