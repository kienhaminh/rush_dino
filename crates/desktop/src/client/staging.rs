//! Finish saving accepted drafts locally when the desktop quits. Network delivery can
//! resume in the next process and must never hold up quit.
use std::sync::{Condvar, Mutex};

static WRITES: Mutex<usize> = Mutex::new(0);
static IDLE: Condvar = Condvar::new();

#[must_use]
pub(crate) struct PendingWrite;

/// Register on the UI thread before submitting the file copy to the blocking worker.
pub(crate) fn begin() -> PendingWrite {
    *WRITES.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    PendingWrite
}

impl Drop for PendingWrite {
    fn drop(&mut self) {
        let mut count = WRITES.lock().unwrap_or_else(|e| e.into_inner());
        *count -= 1;
        if *count == 0 {
            IDLE.notify_all();
        }
    }
}

/// Called before GPUI tears down its windows and runtime. The file-copy worker
/// releases its guard directly, without a callback to the UI thread.
pub fn finish_before_quit() {
    let count = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    drop(
        IDLE.wait_while(count, |n| *n != 0)
            .unwrap_or_else(|e| e.into_inner()),
    );
}
