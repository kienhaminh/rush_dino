//! Explicit activation and unified shutdown of server background workers.
use std::sync::{atomic::Ordering, Arc};

use rushdino_common::Result;

use crate::AppState;

impl AppState {
    /// Activate the engine background work and all periodic/outbox workers once per app.
    /// Core app construction does not call it; the serving entry point does.
    pub async fn start_background_workers(&self) -> Result<()> {
        self.workers_started
            .get_or_try_init(|| async {
                let pool = self.pool();
                rushdino_dreaming::runs::mark_boot(chrono::Utc::now());
                if let Err(error) = rushdino_dreaming::runs::interrupt_stale(&pool).await {
                    tracing::warn!(%error, "interrupted dreams not marked");
                }

                // Serialize activation with provider replacement. Release refresh_lock as soon as
                // engine background work starts so worker spawning never blocks config refreshes.
                {
                    let _refresh = self.runtime.refresh_lock.lock().await;
                    self.runtime
                        .engine_background_enabled
                        .store(true, Ordering::Release);
                    if let Some(engine) = self.engine_opt() {
                        engine.start_background_work();
                    }
                }
                if let Err(error) = self.telegram.start_all_workers(self).await {
                    tracing::warn!(%error, "failed to start Telegram pollers");
                }

                let runtime_weak = Arc::downgrade(&self.runtime);
                let platforms_weak = Arc::downgrade(&self.channel_platforms);
                self.workers
                    .spawn_cancellable(move |cancel| {
                        crate::channels::run_outbox_worker(runtime_weak, platforms_weak, cancel)
                    })
                    .await;

                let runtime_weak = Arc::downgrade(&self.runtime);
                self.workers
                    .spawn_cancellable(move |cancel| run_process_wake_worker(runtime_weak, cancel))
                    .await;

                let egress = self.egress.clone();
                self.workers
                    .spawn_cancellable(move |cancel| async move { egress.run(cancel).await })
                    .await;

                {
                    let tracker_pool = pool.clone();
                    self.workers
                        .spawn_periodic(
                            Arc::downgrade(&self.github),
                            crate::github::EVERY,
                            false,
                            move |github| {
                                let pool = tracker_pool.clone();
                                async move {
                                    if let Err(error) = github.refresh(&pool).await {
                                        tracing::warn!(%error, "github: pull request refresh failed");
                                    }
                                }
                            },
                        )
                        .await;
                }

                if !cfg!(test) {
                    let pool_bg = pool.clone();
                    tokio::spawn(async move {
                        let empty: bool =
                            sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM kg_nodes)")
                                .fetch_one(pool_bg.as_ref())
                                .await
                                .unwrap_or(false);
                        if empty {
                            match rushdino_context::backfill_all(pool_bg.as_ref()).await {
                                Ok(report) => tracing::info!(
                                    tasks = report.tasks,
                                    messages = report.agent_messages,
                                    group_messages = report.group_messages,
                                    derived_records = report.derived_records,
                                    "backfilled context graph on startup"
                                ),
                                Err(error) => {
                                    tracing::warn!(%error, "startup context graph backfill skipped");
                                }
                            }
                        }
                    });
                }

                if !cfg!(test) && std::env::var_os("RUSHDINO_SKIP_ONLINE_SKILL_SYNC").is_none() {
                    let data_dir = self.config().data_dir.clone();
                    tokio::spawn(async move {
                        match rushdino_common::asset_sync::sync_skills_online(&data_dir).await {
                            Ok(report) if report.installed + report.updated > 0 => {
                                tracing::info!(
                                    installed = report.installed,
                                    updated = report.updated,
                                    "synced shipped skills from remote catalog"
                                );
                            }
                            Ok(_) => {}
                            Err(error) => {
                                tracing::warn!(%error, "startup online skill sync skipped");
                            }
                        }
                    });
                }

                self.workers
                    .spawn_periodic(
                        Arc::downgrade(&self.runtime),
                        crate::security_watch::EVERY,
                        false,
                        |runtime| async move {
                            let watched = crate::security_watch::Watched {
                                config: runtime.config_path().to_path_buf(),
                                credentials: runtime.credentials_path().to_path_buf(),
                                skills: runtime.config().data_dir.join("skills"),
                                tls: runtime
                                    .config_path()
                                    .parent()
                                    .unwrap_or(&runtime.config().data_dir)
                                    .join("tls"),
                            };
                            crate::security_watch::run_once(runtime.pool().as_ref(), &watched)
                                .await;
                        },
                    )
                    .await;

                let browser = self.runtime.browser().clone();
                self.workers
                    .spawn_cancellable(move |_cancel| async move {
                        browser.close_leftovers().await;
                    })
                    .await;
                self.workers
                    .spawn_periodic(
                        Arc::downgrade(&self.runtime),
                        std::time::Duration::from_secs(30),
                        true,
                        |runtime| async move {
                            runtime.browser().close_idle().await;
                        },
                    )
                    .await;

                let booted = chrono::Utc::now();
                self.workers
                    .spawn_periodic(
                        Arc::downgrade(&self.runtime),
                        crate::dream_schedule::TICK,
                        true,
                        move |runtime| async move {
                            crate::dream_schedule::run_due_dream_once(&runtime, booted).await;
                        },
                    )
                    .await;

                self.workers
                    .spawn_periodic(
                        Arc::downgrade(&self.runtime),
                        std::time::Duration::from_secs(60),
                        true,
                        |runtime| async move {
                            crate::idle_compaction::run_once(&runtime).await;
                        },
                    )
                    .await;

                self.workers
                    .spawn_periodic(
                        Arc::downgrade(&self.runtime),
                        crate::provider_runtime::subscriptions::REFRESH_EVERY,
                        false,
                        |runtime| async move {
                            if let Err(error) =
                                crate::provider_runtime::subscriptions::collect_for_runtime(
                                    &runtime,
                                )
                                .await
                            {
                                tracing::warn!(%error, "subscription quota refresh failed");
                            }
                        },
                    )
                    .await;

                self.workers
                    .spawn_periodic(
                        Arc::downgrade(&self.runtime),
                        std::time::Duration::from_secs(60 * 60),
                        false,
                        |runtime| async move {
                            if let Err(error) = crate::task_retention::run_once(
                                runtime.pool().as_ref(),
                                chrono::Utc::now(),
                            )
                            .await
                            {
                                tracing::warn!(%error, "board task retention failed");
                            }
                        },
                    )
                    .await;

                self.workers
                    .spawn_periodic(
                        Arc::downgrade(&self.runtime),
                        std::time::Duration::from_secs(24 * 60 * 60),
                        false,
                        |runtime| async move {
                            crate::trace_retention::run_once(&runtime).await;
                        },
                    )
                    .await;

                {
                    let uploads = Arc::clone(&self.uploads);
                    let transfers = Arc::clone(&self.transfers);
                    self.workers
                        .spawn_periodic(
                            Arc::downgrade(&self.runtime),
                            crate::housekeeping::EVERY,
                            false,
                            move |runtime| {
                                let uploads = Arc::clone(&uploads);
                                let transfers = Arc::clone(&transfers);
                                async move {
                                    let config = runtime.config();
                                    let home = config.data_dir.clone();
                                    let db_path = config.db_path.clone();
                                    crate::housekeeping::run_once(
                                        &home,
                                        &db_path,
                                        &uploads,
                                        &transfers,
                                    )
                                    .await;
                                    if let Err(err) = crate::housekeeping::prune_stale_local_jobs(
                                        runtime.pool().as_ref(),
                                    )
                                    .await
                                    {
                                        tracing::warn!(%err, "failed to prune stale local jobs");
                                    }
                                }
                            },
                        )
                        .await;
                }

                self.catalogs()
                    .schedule_sync(&self.workers, &self.runtime, &self.mcp_manager)
                    .await;

                Ok::<_, rushdino_common::AppError>(())
            })
            .await?;
        Ok(())
    }

    pub async fn shutdown(&self) {
        self.workers.shutdown().await;
        self.oauth_callback.shutdown().await;
        if let Some(engine) = self.engine_opt() {
            engine.stop_background_work().await;
        }
        self.telegram.shutdown().await;
        self.mcp_manager.shutdown().await;
        self.runtime.browser().shutdown().await;
        self.runtime.background_processes().shutdown().await;
    }
}

/// Wakes Dino for each background process of its that ends while nobody is watching it
/// (`rushdino_agent::process_wake`), through whichever engine is current at the time.
async fn run_process_wake_worker(
    runtime: std::sync::Weak<crate::runtime_state::RuntimeState>,
    cancel: tokio_util::sync::CancellationToken,
) {
    let Some(rt) = runtime.upgrade() else {
        return;
    };
    let mut ended = rt.background_processes().subscribe_ended();
    drop(rt);
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(5));
    let mut active = std::collections::HashSet::new();
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            () = cancel.cancelled() => break,
            _ = tick.tick() => {},
            result = ended.recv() => {
                if let Err(tokio::sync::broadcast::error::RecvError::Closed) = result { break; }
            },
            Some(result) = tasks.join_next(), if !tasks.is_empty() => {
                match result {
                    Ok(id) => { active.remove(&id); }
                    Err(error) => {
                        tracing::warn!(%error, "process wake task failed");
                        active.clear();
                    }
                }
                continue;
            },
        }
        let Some(rt) = runtime.upgrade() else {
            break;
        };
        let Some(engine) = rt.engine_opt() else {
            continue;
        };
        if let Err(error) = rt.background_processes().reconcile_lost().await {
            tracing::warn!(%error, "could not reconcile previous background processes");
            continue;
        }
        let events = match rushdino_agent::process_wake::pending(&rt.pool()).await {
            Ok(events) => events,
            Err(error) => {
                tracing::warn!(%error, "could not read pending process results");
                continue;
            }
        };
        let processes = rt.background_processes().clone();
        drop(rt);
        for event in events {
            let id = event.process.id.clone();
            if !active.insert(id.clone()) {
                continue;
            }
            let engine = engine.clone();
            let processes = processes.clone();
            tasks.spawn(async move {
                if let Err(error) = engine.wake_for_ended_process(&processes, event).await {
                    tracing::warn!(process = %id, %error, "could not wake Dino for an ended process");
                }
                id
            });
        }
    }
    tasks.abort_all();
}
