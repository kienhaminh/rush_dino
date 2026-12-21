//! Race-free resizable concurrency gate for background workers.
//!
//! When lowered while more permits are active than the new limit, existing work finishes
//! undisturbed and no new permits are granted until `active < limit`.

use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

#[derive(Debug)]
struct GateState {
    active: usize,
    limit: usize,
}

#[derive(Debug)]
pub struct DynamicConcurrencyGate {
    state: Arc<Mutex<GateState>>,
    notify: Arc<Notify>,
}

#[derive(Debug)]
pub struct DynamicPermit {
    state: Arc<Mutex<GateState>>,
    notify: Arc<Notify>,
}

impl Drop for DynamicPermit {
    fn drop(&mut self) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.active = guard.active.saturating_sub(1);
        }
        self.notify.notify_waiters();
    }
}

impl DynamicConcurrencyGate {
    pub fn new(limit: usize) -> Self {
        Self {
            state: Arc::new(Mutex::new(GateState {
                active: 0,
                limit: limit.max(1),
            })),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn set_limit(&self, limit: usize) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.limit = limit.max(1);
        }
        self.notify.notify_waiters();
    }

    pub fn snapshot(&self) -> (usize, usize) {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (guard.active, guard.limit)
    }

    pub async fn acquire(&self) -> DynamicPermit {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            // Register before reading state so a concurrent release/resize cannot be missed.
            notified.as_mut().enable();
            {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.active < guard.limit {
                    guard.active += 1;
                    return DynamicPermit {
                        state: self.state.clone(),
                        notify: self.notify.clone(),
                    };
                }
            }
            notified.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn gate_resizes_up_and_down_without_dropping_or_exceeding_permits() {
        let gate = Arc::new(DynamicConcurrencyGate::new(2));
        let p1 = gate.acquire().await;
        let p2 = gate.acquire().await;
        assert_eq!(gate.snapshot(), (2, 2));

        // Lower limit below active count; new acquires wait until active < limit.
        gate.set_limit(1);
        assert_eq!(gate.snapshot(), (2, 1));

        let g = gate.clone();
        let waiter = tokio::spawn(async move { g.acquire().await });
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());

        drop(p1);
        tokio::task::yield_now().await;
        // Still active == 1 == limit, so waiter must still block.
        assert!(!waiter.is_finished());

        drop(p2);
        let p3 = waiter.await.unwrap();
        assert_eq!(gate.snapshot(), (1, 1));

        // Raise limit; immediate acquire succeeds.
        gate.set_limit(3);
        let _p4 = gate.acquire().await;
        assert_eq!(gate.snapshot(), (2, 3));
        drop(p3);
    }
}
