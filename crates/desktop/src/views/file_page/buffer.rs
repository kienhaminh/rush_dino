//! Shared optimistic-concurrency buffer state for file window editors
//! (Documents, Songs, Videos, and Canvas SVG frames).

/// Result of applying a successful disk read to a [`FileBuffer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadOutcome {
    Applied,
    IgnoredStale,
    IgnoredUnchanged,
    IgnoredDirty,
}

/// Result of applying a successful disk write to a [`FileBuffer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveOutcome {
    Clean,
    RetrySave,
    ReloadPending,
    MissingRevision,
}

/// Tracks revision, in-flight read/save, dirty, conflict, and deferred-reload
/// state for a single editable Space file.
#[derive(Debug, Default, Clone)]
pub(super) struct FileBuffer {
    pub modified_at: Option<String>,
    pub generation: u64,
    pub reading: bool,
    pub saving: bool,
    pub dirty: bool,
    pub conflict: bool,
    pub reload_pending: bool,
    pub error: Option<String>,
    pub save_error: Option<String>,
    read_seq: u64,
}

impl FileBuffer {
    /// Reserves the next read sequence number without mutating edit generation.
    pub(super) fn next_read_seq(&mut self) -> u64 {
        self.read_seq = self.read_seq.wrapping_add(1);
        self.read_seq
    }

    /// Returns true if `seq` still matches the most recently issued read.
    pub(super) fn is_current_read(&self, seq: u64) -> bool {
        self.read_seq == seq
    }

    /// Cancels any in-flight read response callbacks by advancing `read_seq`.
    pub(super) fn invalidate_reads(&mut self) {
        self.read_seq = self.read_seq.wrapping_add(1);
        self.reading = false;
    }

    /// Begins a read if no read or save is currently in flight (and the buffer
    /// is clean or `force_reload` / `reload_pending` is set). Returns
    /// `(read_seq, start_generation)` captured at read start.
    pub(super) fn begin_read(&mut self, force_reload: bool) -> Option<(u64, u64)> {
        if force_reload {
            self.reload_pending = true;
        }
        if self.reading || self.saving {
            return None;
        }
        if self.dirty && !self.reload_pending {
            return None;
        }
        self.reading = true;
        let seq = self.next_read_seq();
        Some((seq, self.generation))
    }

    /// Completes a read started with `start_gen`.
    pub(super) fn finish_read_ok(
        &mut self,
        start_gen: u64,
        new_modified_at: Option<String>,
        force_reload: bool,
    ) -> ReadOutcome {
        self.reading = false;
        let effective_reload = force_reload || self.reload_pending;
        if !effective_reload && start_gen != self.generation {
            return ReadOutcome::IgnoredStale;
        }
        if self.dirty && !effective_reload {
            return ReadOutcome::IgnoredDirty;
        }
        self.reload_pending = false;
        if !effective_reload && new_modified_at.is_some() && new_modified_at == self.modified_at {
            self.error = None;
            return ReadOutcome::IgnoredUnchanged;
        }
        self.modified_at = new_modified_at;
        self.dirty = false;
        self.conflict = false;
        self.error = None;
        self.save_error = None;
        ReadOutcome::Applied
    }

    /// Records a failed read and clears `reading` and `reload_pending`.
    pub(super) fn finish_read_err(&mut self, message: String, is_save_error: bool) {
        self.reading = false;
        self.reload_pending = false;
        if is_save_error {
            self.save_error = Some(message);
        } else {
            self.error = Some(message);
        }
    }

    /// Marks the buffer dirty and advances `generation` so in-flight reads/saves
    /// know newer edits occurred.
    pub(super) fn mark_dirty(&mut self) {
        self.dirty = true;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Begins a save if none is in flight and (when not `force`) the buffer is
    /// dirty and conflict-free. Returns `(start_generation, expected_modified_at)`.
    pub(super) fn begin_save(&mut self, force: bool) -> Option<(u64, Option<String>)> {
        if self.saving || (!force && (!self.dirty || self.conflict)) {
            return None;
        }
        self.invalidate_reads();
        self.saving = true;
        self.save_error = None;
        Some((self.generation, self.modified_at.clone()))
    }

    /// Completes a successful save started at `start_gen`.
    pub(super) fn finish_save_ok(
        &mut self,
        start_gen: u64,
        next_modified_at: Option<String>,
        keep_existing_on_missing: bool,
    ) -> SaveOutcome {
        self.saving = false;
        if self.reload_pending {
            if let Some(rev) = next_modified_at {
                self.modified_at = Some(rev);
            }
            return SaveOutcome::ReloadPending;
        }
        match next_modified_at {
            Some(rev) => {
                self.modified_at = Some(rev);
                if start_gen != self.generation {
                    return SaveOutcome::RetrySave;
                }
                self.dirty = false;
                self.conflict = false;
                self.error = None;
                self.save_error = None;
                SaveOutcome::Clean
            }
            None => {
                if !keep_existing_on_missing {
                    self.modified_at = None;
                }
                self.conflict = true;
                SaveOutcome::MissingRevision
            }
        }
    }

    /// Records a 409 conflict during save, preserving `dirty`.
    pub(super) fn finish_save_conflict(&mut self, message: String) {
        self.saving = false;
        self.conflict = true;
        self.save_error = Some(message);
    }

    /// Records a non-conflict save failure, preserving `dirty`.
    pub(super) fn finish_save_err(&mut self, message: String) {
        self.saving = false;
        self.save_error = Some(message);
    }

    /// Requests a forced reload. Returns `true` if the caller may begin reading
    /// immediately, or `false` if the reload is deferred until an in-flight read
    /// or save finishes.
    pub(super) fn request_reload(&mut self) -> bool {
        self.reload_pending = true;
        !(self.reading || self.saving)
    }

    /// Consumes and returns any pending reload flag.
    pub(super) fn take_pending_reload(&mut self) -> bool {
        std::mem::take(&mut self.reload_pending)
    }

    /// Resets transient I/O state for a path retarget/rename.
    pub(super) fn reset_for_retarget(&mut self, clear_revision: bool) {
        self.generation = self.generation.wrapping_add(1);
        self.invalidate_reads();
        self.saving = false;
        self.reload_pending = false;
        if clear_revision {
            self.modified_at = None;
        }
    }

    pub(super) fn has_unsaved_edits(&self) -> bool {
        self.dirty
    }

    pub(super) fn has_conflict(&self) -> bool {
        self.conflict
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_edit_during_save_requests_retry_and_stays_dirty() {
        let mut buf = FileBuffer::default();
        let (read_seq, read_gen) = buf.begin_read(false).unwrap();
        assert!(buf.is_current_read(read_seq));
        assert_eq!(
            buf.finish_read_ok(read_gen, Some("v1".into()), false),
            ReadOutcome::Applied
        );
        assert!(!buf.has_unsaved_edits());

        buf.mark_dirty();
        let (save_gen, expected) = buf.begin_save(false).unwrap();
        assert_eq!(expected.as_deref(), Some("v1"));

        // Edit arrives while save is in flight.
        buf.mark_dirty();
        assert_eq!(
            buf.finish_save_ok(save_gen, Some("v2".into()), false),
            SaveOutcome::RetrySave
        );
        assert!(buf.has_unsaved_edits());
        assert!(!buf.has_conflict());
        assert_eq!(buf.modified_at.as_deref(), Some("v2"));

        // Follow-up save with matching generation clears dirty.
        let (save_gen2, expected2) = buf.begin_save(false).unwrap();
        assert_eq!(expected2.as_deref(), Some("v2"));
        assert_eq!(
            buf.finish_save_ok(save_gen2, Some("v3".into()), false),
            SaveOutcome::Clean
        );
        assert!(!buf.has_unsaved_edits());
    }

    #[test]
    fn conflict_blocks_writes_and_preserves_unsaved_edits() {
        let mut buf = FileBuffer {
            modified_at: Some("v1".into()),
            ..FileBuffer::default()
        };
        buf.mark_dirty();
        let (_, _) = buf.begin_save(false).unwrap();
        buf.finish_save_conflict("Changed elsewhere".into());

        assert!(buf.has_conflict());
        assert!(buf.has_unsaved_edits());
        assert_eq!(buf.save_error.as_deref(), Some("Changed elsewhere"));
        assert!(buf.begin_save(false).is_none());
        // Force save still allowed when operator explicitly picks "Keep my version".
        assert!(buf.begin_save(true).is_some());
    }

    #[test]
    fn deferred_reload_waits_for_inflight_save_and_read() {
        let mut buf = FileBuffer {
            modified_at: Some("v1".into()),
            ..FileBuffer::default()
        };
        buf.mark_dirty();
        let (save_gen, _) = buf.begin_save(false).unwrap();

        assert!(!buf.request_reload());
        assert!(buf.reload_pending);
        assert_eq!(
            buf.finish_save_ok(save_gen, Some("v2".into()), false),
            SaveOutcome::ReloadPending
        );
        assert_eq!(buf.modified_at.as_deref(), Some("v2"));
        assert!(buf.take_pending_reload());
        assert!(!buf.reload_pending);

        // Deferred across an in-flight read as well (forced reload since buffer is still dirty).
        let (read_seq, read_gen) = buf.begin_read(true).unwrap();
        assert!(buf.is_current_read(read_seq));
        assert!(!buf.request_reload());
        assert_eq!(
            buf.finish_read_ok(read_gen, Some("v3".into()), false),
            ReadOutcome::Applied
        );
        assert!(!buf.reload_pending);
    }

    #[test]
    fn missing_modified_at_on_save_marks_conflict() {
        let mut clear_buf = FileBuffer {
            modified_at: Some("v1".into()),
            ..FileBuffer::default()
        };
        clear_buf.mark_dirty();
        let (g1, _) = clear_buf.begin_save(false).unwrap();
        assert_eq!(
            clear_buf.finish_save_ok(g1, None, false),
            SaveOutcome::MissingRevision
        );
        assert!(clear_buf.has_conflict());
        assert!(clear_buf.modified_at.is_none());

        let mut keep_buf = FileBuffer {
            modified_at: Some("v1".into()),
            ..FileBuffer::default()
        };
        keep_buf.mark_dirty();
        let (g2, _) = keep_buf.begin_save(false).unwrap();
        assert_eq!(
            keep_buf.finish_save_ok(g2, None, true),
            SaveOutcome::MissingRevision
        );
        assert!(keep_buf.has_conflict());
        assert_eq!(keep_buf.modified_at.as_deref(), Some("v1"));
    }

    #[test]
    fn retarget_reset_advances_generation_and_clears_transient_flags() {
        let mut buf = FileBuffer {
            modified_at: Some("v1".into()),
            ..FileBuffer::default()
        };
        let old_seq = buf.next_read_seq();
        let old_gen = buf.generation;
        buf.reading = true;
        buf.saving = true;
        buf.reload_pending = true;

        buf.reset_for_retarget(false);
        assert_ne!(buf.generation, old_gen);
        assert!(!buf.is_current_read(old_seq));
        assert!(!buf.reading);
        assert!(!buf.saving);
        assert!(!buf.reload_pending);
        assert_eq!(buf.modified_at.as_deref(), Some("v1"));

        buf.reset_for_retarget(true);
        assert!(buf.modified_at.is_none());
    }
}
