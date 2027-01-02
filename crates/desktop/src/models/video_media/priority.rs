//! Let a full preview keep rendering while interactive playback catches up.
use std::{
    process::Child,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// Shared only between an editor and its background preview worker.
#[derive(Clone, Default)]
pub(crate) struct PlaybackPressure(Arc<AtomicBool>);

impl PlaybackPressure {
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn set(&self, low_buffer: bool) {
        self.0.store(low_buffer, Ordering::Relaxed);
    }

    /// Track the last request per child. A denied scheduling hint should
    /// neither fail a render nor be retried on every cancellation poll.
    pub(super) fn change(&self, background: &mut bool) -> Option<bool> {
        let low = self.0.load(Ordering::Relaxed);
        if low == *background {
            return None;
        }
        *background = low;
        Some(low)
    }
}

#[cfg(target_os = "macos")]
pub(super) fn set_background(child: &Child, low: bool) {
    // Darwin's background policy is reversible without raising the nice level.
    let policy = if low { libc::PRIO_DARWIN_BG } else { 0 };
    // SAFETY: The render worker exclusively owns the unreaped child, so its
    // PID cannot have been reassigned. Both policy values are valid on Darwin.
    if unsafe { libc::setpriority(libc::PRIO_DARWIN_PROCESS, child.id(), policy) } != 0 {
        log::debug!(
            "Could not adjust preview priority: {}",
            std::io::Error::last_os_error()
        );
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn set_background(_: &Child, _: bool) {}
