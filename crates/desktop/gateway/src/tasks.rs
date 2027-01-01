//! Tracks active local tool invocations so they can be cancelled individually
//! (`ToolCancel`) or all at once on WebSocket disconnect.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct TaskManager {
    active: Mutex<HashMap<String, Arc<CancellationToken>>>,
}

impl TaskManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, request_id: String) -> CancellationToken {
        self.insert(request_id).as_ref().clone()
    }

    pub(crate) fn track(self: &Arc<Self>, request_id: String) -> Registration {
        Registration {
            manager: self.clone(),
            cancel: self.insert(request_id.clone()),
            request_id,
        }
    }

    fn insert(&self, request_id: String) -> Arc<CancellationToken> {
        let token = CancellationToken::new();
        let current = Arc::new(token);
        let previous = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(request_id, current.clone());
        if let Some(previous) = previous {
            previous.cancel();
        }
        current
    }

    pub fn cancel(&self, request_id: &str) -> bool {
        let token = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(request_id)
            .cloned();
        if let Some(token) = token {
            token.cancel();
            true
        } else {
            false
        }
    }

    pub fn finish(&self, request_id: &str) {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(request_id);
    }

    pub fn cancel_all(&self) {
        let tokens: Vec<_> = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .map(|(_, token)| token)
            .collect();
        for token in tokens {
            token.cancel();
        }
    }

    pub fn active_count(&self) -> usize {
        self.active.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

pub(crate) struct Registration {
    manager: Arc<TaskManager>,
    pub request_id: String,
    pub cancel: Arc<CancellationToken>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        // A late worker must not retire a reused ID after reconnect.
        let mut active = self
            .manager
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if active
            .get(&self.request_id)
            .is_some_and(|current| Arc::ptr_eq(current, &self.cancel))
        {
            active.remove(&self.request_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_worker_drop_preserves_reused_id() {
        let tasks = Arc::new(TaskManager::new());
        let old = tasks.track("r".into());
        tasks.cancel_all();
        let new = tasks.track("r".into());
        drop(old);
        assert!(tasks.cancel("r"));
        assert!(new.cancel.is_cancelled());
        drop(new);
        assert_eq!(tasks.active_count(), 0);
    }

    #[test]
    fn register_cancel_and_finish_lifecycle() {
        let mgr = TaskManager::new();
        let tok1 = mgr.register("r1".into());
        let tok2 = mgr.register("r2".into());
        assert_eq!(mgr.active_count(), 2);

        assert!(mgr.cancel("r1"));
        assert!(tok1.is_cancelled());
        assert!(!tok2.is_cancelled());
        assert!(!mgr.cancel("missing"));

        mgr.finish("r1");
        assert_eq!(mgr.active_count(), 1);

        mgr.cancel_all();
        assert!(tok2.is_cancelled());
        assert_eq!(mgr.active_count(), 0);
    }
}
