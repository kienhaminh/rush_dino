//! Unified supervisor (`CancellationToken` + `JoinSet`) for all background and periodic server workers.

use std::{
    future::Future,
    sync::{Arc, Weak},
    time::Duration,
};

use tokio::{sync::Mutex, task::JoinSet};
use tokio_util::sync::CancellationToken;

/// Tracks every background worker started by `AppState::start_background_workers` and tears them
/// down cleanly during `AppState::shutdown`.
pub struct WorkerSupervisor {
    cancel: CancellationToken,
    tasks: Mutex<JoinSet<()>>,
}

impl WorkerSupervisor {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            cancel: CancellationToken::new(),
            tasks: Mutex::new(JoinSet::new()),
        })
    }

    pub fn cancellation_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    pub async fn spawn_cancellable<F, Fut>(&self, make: F)
    where
        F: FnOnce(CancellationToken) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let token = self.cancel.clone();
        self.tasks.lock().await.spawn(make(token));
    }

    pub async fn spawn_periodic<T, F, Fut>(
        &self,
        weak: Weak<T>,
        interval: Duration,
        initial_delay: bool,
        mut tick: F,
    ) where
        T: Send + Sync + 'static,
        F: FnMut(Arc<T>) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.spawn_cancellable(move |cancel| async move {
            if initial_delay {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = tokio::time::sleep(interval) => {}
                }
            }
            loop {
                let Some(target) = weak.upgrade() else {
                    break;
                };
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tick(target) => {}
                }
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(interval) => {}
                }
            }
        })
        .await;
    }

    pub async fn shutdown(&self) {
        self.cancel.cancel();
        let drain = async {
            let mut tasks = self.tasks.lock().await;
            while tasks.join_next().await.is_some() {}
        };
        if tokio::time::timeout(Duration::from_secs(5), drain)
            .await
            .is_err()
        {
            let mut tasks = self.tasks.lock().await;
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
        }
    }
}
