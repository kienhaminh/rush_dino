//! Tracks active local tool invocations so they can be cancelled individually
//! (`ToolCancel`) or all at once on WebSocket disconnect.

use std::{collections::HashMap, sync::Mutex};

use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct TaskManager {
    active: Mutex<HashMap<String, CancellationToken>>,
}

impl TaskManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, request_id: String) -> CancellationToken {
        let token = CancellationToken::new();
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(request_id, token.clone());
        token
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
        let tokens: Vec<CancellationToken> = self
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

#[cfg(test)]
mod tests {
    use super::*;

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
