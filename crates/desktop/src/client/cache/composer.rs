//! Local editable composer state, separate from the delivery outbox.
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::sources::{private_dir, private_dir_all, private_file, same_file, sync_dir};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerDraft {
    #[serde(default)]
    pub request_id: String,
    pub text: String,
    pub attachments: Vec<PathBuf>,
    #[serde(default)]
    pub tokens: Vec<ComposerToken>,
    /// Kept for compatibility with drafts saved before Note mode was removed.
    #[serde(default)]
    pub group_note: bool,
    #[serde(default)]
    pub skill_names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerToken {
    pub start: usize,
    pub end: usize,
    pub id: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct ComposerDraftStore {
    root: PathBuf,
}

/// Shared for the lifetime of an interactive desktop process. An exclusive
/// lease is required to collect snapshots after all processes have gone idle.
pub struct ComposerDraftSession {
    store: ComposerDraftStore,
    lease: File,
}

impl ComposerDraftSession {
    /// Finish all local snapshot and submission workers before calling this.
    pub fn end_session(self) -> anyhow::Result<()> {
        self.lease.unlock()?;
        match self.lease.try_lock() {
            Ok(()) => self.store.prune_unreferenced(),
            Err(err) => {
                let err: io::Error = err.into();
                if err.kind() == io::ErrorKind::WouldBlock {
                    Ok(())
                } else {
                    Err(err.into())
                }
            }
        }
    }
}

impl Default for ComposerDraftStore {
    fn default() -> Self {
        Self::new(crate::client::profiles::servers_file_path().with_file_name("composer-drafts"))
    }
}

impl ComposerDraftStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Collect abandoned snapshots when no other desktop process is active,
    /// then hold a shared lease until the process has finished all local work.
    pub fn open_session(&self) -> anyhow::Result<ComposerDraftSession> {
        self.prepare()?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let lease = options.open(self.root.join("session-lock"))?;
        match lease.try_lock() {
            Ok(()) => {
                if let Err(err) = self.prune_unreferenced() {
                    // A damaged manifest prevents safe collection; other chats can
                    // still open and save their own drafts under the session lease.
                    log::warn!("Keeping existing draft snapshots: {err:#}");
                }
                lease.unlock()?;
            }
            Err(err) => {
                let err: io::Error = err.into();
                if err.kind() != io::ErrorKind::WouldBlock {
                    return Err(err.into());
                }
            }
        }
        lease.lock_shared()?;
        Ok(ComposerDraftSession {
            store: self.clone(),
            lease,
        })
    }

    fn manifest(&self, key: &str) -> PathBuf {
        self.root
            .join("manifests")
            .join(hex::encode(Sha256::digest(key.as_bytes())))
    }

    fn prepare(&self) -> io::Result<()> {
        private_dir_all(&self.root)?;
        private_dir_all(&self.root.join("manifests"))?;
        private_dir_all(&self.root.join("snapshots"))?;
        if let Some(parent) = self.root.parent().filter(|p| !p.as_os_str().is_empty()) {
            sync_dir(parent)?;
        }
        Ok(())
    }

    fn lock(&self) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let lock_path = self.root.join("lock");
        let file = match options.open(&lock_path) {
            Ok(file) if self.root.join("manifests").is_dir() => file,
            Ok(_) => {
                self.prepare()?;
                options.open(&lock_path)?
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                self.prepare()?;
                options.open(&lock_path)?
            }
            Err(err) => return Err(err),
        };
        file.lock()?;
        Ok(file)
    }

    pub fn load(&self, key: &str) -> anyhow::Result<Option<ComposerDraft>> {
        let draft = self.read_manifest(key)?;
        if let Some(draft) = &draft
            && !draft.request_id.is_empty()
            && super::sources::DraftStore::new(self.root.with_file_name("source-drafts"))
                .load(&draft.request_id)?
                .is_some()
        {
            // A crash can occur after the outbox is durable but before the
            // editable manifest is retired. Never offer that send a second time.
            if self.clear_if_matches(key, draft)? {
                return Ok(None);
            }
            return self.read_manifest(key);
        }
        Ok(draft)
    }

    fn read_manifest(&self, key: &str) -> anyhow::Result<Option<ComposerDraft>> {
        match fs::read(self.manifest(key)) {
            Ok(bytes) => Ok(Some(
                serde_json::from_slice(&bytes).context("Invalid composer draft")?,
            )),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The caller must serialize saves in edit order.
    pub fn save(&self, key: &str, draft: &ComposerDraft) -> anyhow::Result<()> {
        let _lock = self.lock()?;
        let dir = self.root.join("manifests");
        if draft.text.is_empty()
            && draft.attachments.is_empty()
            && draft.tokens.is_empty()
            && draft.skill_names.is_empty()
        {
            return match fs::remove_file(self.manifest(key)) {
                Ok(()) => Ok(sync_dir(&dir)?),
                Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(err) => Err(err.into()),
            };
        }
        let tmp = dir.join(format!(".{}", uuid::Uuid::new_v4()));
        let result = (|| -> anyhow::Result<()> {
            let mut file = private_file(&tmp)?;
            file.write_all(&serde_json::to_vec(draft)?)?;
            file.sync_all()?;
            fs::rename(&tmp, self.manifest(key))?;
            sync_dir(&dir)?;
            Ok(())
        })();
        if tmp.exists() {
            let _ = fs::remove_file(tmp);
        }
        result
    }

    /// Atomically retire only the state that was handed off to the durable outbox.
    pub fn clear_if_matches(&self, key: &str, expected: &ComposerDraft) -> anyhow::Result<bool> {
        let _lock = self.lock()?;
        if self.read_manifest(key)?.as_ref() != Some(expected) {
            return Ok(false);
        }
        fs::remove_file(self.manifest(key))?;
        sync_dir(&self.root.join("manifests"))?;
        Ok(true)
    }

    /// Retire the editable copy after its request was handed to the outbox,
    /// without clearing a later edit in the same scope.
    pub fn clear_handed_off(&self, key: &str, request_id: &str) -> anyhow::Result<bool> {
        let _lock = self.lock()?;
        if request_id.is_empty()
            || !self
                .read_manifest(key)?
                .is_some_and(|d| d.request_id == request_id)
        {
            return Ok(false);
        }
        fs::remove_file(self.manifest(key))?;
        sync_dir(&self.root.join("manifests"))?;
        Ok(true)
    }

    /// Snapshot a selected regular file once; directory attachments keep their existing behavior.
    /// Run on a blocking worker and wait for completion on normal application quit.
    pub fn snapshot(&self, source: &Path) -> anyhow::Result<PathBuf> {
        let meta = fs::symlink_metadata(source)
            .with_context(|| format!("Cannot inspect {}", source.display()))?;
        if meta.is_dir() {
            return Ok(source.to_owned());
        }
        if !meta.is_file() {
            bail!("Attachment is not a regular file or folder");
        }
        self.prepare()?;
        let snapshots = self.root.join("snapshots");
        let slot = snapshots.join(uuid::Uuid::new_v4().to_string());
        private_dir(&slot)?;
        let result = (|| -> anyhow::Result<PathBuf> {
            let destination = slot.join(source.file_name().context("Attachment has no filename")?);
            let mut input = File::open(source)?;
            let before = input.metadata()?;
            if !same_file(&meta, &before) {
                bail!("File changed while staging; select it again");
            }
            let mut output = private_file(&destination)?;
            io::copy(&mut input, &mut output)?;
            output.sync_all()?;
            let after = input.metadata()?;
            let path_after = fs::symlink_metadata(source)?;
            if !same_file(&before, &after) || !same_file(&after, &path_after) {
                bail!("File changed while staging; select it again");
            }
            sync_dir(&slot)?;
            sync_dir(&snapshots)?;
            Ok(destination)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&slot);
        }
        result
    }

    /// Snapshot raw in-memory bytes (such as a pasted clipboard image or long text block)
    /// into the private snapshots directory under a sanitized single-segment filename.
    pub fn snapshot_bytes(&self, filename: &str, bytes: &[u8]) -> anyhow::Result<PathBuf> {
        let name = sanitize_snapshot_filename(filename);
        self.prepare()?;
        let snapshots = self.root.join("snapshots");
        let slot = snapshots.join(uuid::Uuid::new_v4().to_string());
        private_dir(&slot)?;
        let result = (|| -> anyhow::Result<PathBuf> {
            let destination = slot.join(name);
            let mut output = private_file(&destination)?;
            output.write_all(bytes)?;
            output.sync_all()?;
            sync_dir(&slot)?;
            sync_dir(&snapshots)?;
            Ok(destination)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&slot);
        }
        result
    }

    /// Remove snapshots absent from all saved drafts. Call only when no snapshot or
    /// submission worker in any desktop process can be reading or creating them.
    pub fn prune_unreferenced(&self) -> anyhow::Result<()> {
        let _lock = self.lock()?;
        let mut retained = HashSet::new();
        for entry in fs::read_dir(self.root.join("manifests"))? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let draft: ComposerDraft = serde_json::from_slice(&fs::read(entry.path())?)
                .context("Cannot prune with an invalid composer draft")?;
            retained.extend(draft.attachments);
        }
        let snapshots = self.root.join("snapshots");
        for entry in fs::read_dir(&snapshots)? {
            let slot = entry?.path();
            if !retained.iter().any(|path| path.starts_with(&slot)) {
                fs::remove_dir_all(slot)?;
            }
        }
        sync_dir(&snapshots)?;
        Ok(())
    }
}

fn sanitize_snapshot_filename(filename: &str) -> String {
    let base = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(filename)
        .trim();
    if base.is_empty() || base == "." || base == ".." {
        "attachment.bin".to_owned()
    } else {
        base.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_are_collected_only_after_all_sessions_finish() {
        let base = std::env::temp_dir().join(format!("composer-session-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        let source = base.join("file.txt");
        fs::write(&source, b"data").unwrap();
        let store = ComposerDraftStore::new(base.join("store"));
        let first = store.open_session().unwrap();
        let second = store.open_session().unwrap();
        let snapshot = store.snapshot(&source).unwrap();
        first.end_session().unwrap();
        assert!(snapshot.exists());
        second.end_session().unwrap();
        assert!(!snapshot.exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn durable_outbox_handoff_is_not_reopened_as_an_unsent_draft() {
        use super::super::sources::{DraftStore, DraftTarget};
        let base = std::env::temp_dir().join(format!("composer-handoff-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        let file = base.join("file.txt");
        fs::write(&file, b"data").unwrap();
        let editable = ComposerDraftStore::new(base.join("composer-drafts"));
        let draft = ComposerDraft {
            request_id: "send-id".into(),
            text: "hello".into(),
            attachments: vec![editable.snapshot(&file).unwrap()],
            ..Default::default()
        };
        editable.save("scope", &draft).unwrap();
        DraftStore::new(base.join("source-drafts"))
            .create_or_load(
                "send-id",
                "server",
                DraftTarget::Chat {
                    conversation: "chat".into(),
                    peer: None,
                    run_id: None,
                    steering_request_id: None,
                    skill_names: Vec::new(),
                },
                "hello",
                &draft.attachments,
            )
            .unwrap();
        assert!(editable.load("scope").unwrap().is_none());
        assert!(editable.read_manifest("scope").unwrap().is_none());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn drafts_recover_independently_with_immutable_same_name_snapshots() {
        let base = std::env::temp_dir().join(format!("composer-drafts-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(base.join("a")).unwrap();
        fs::create_dir_all(base.join("b")).unwrap();
        let first = base.join("a/file.txt");
        let second = base.join("b/file.txt");
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"second").unwrap();
        let store = ComposerDraftStore::new(base.join("store"));
        let a = store.snapshot(&first).unwrap();
        let b = store.snapshot(&second).unwrap();
        let folder = store.snapshot(&base.join("a")).unwrap();
        assert_ne!(a, b);
        let draft = ComposerDraft {
            request_id: "request".into(),
            text: "Hi @file\n".into(),
            group_note: true,
            attachments: vec![a.clone(), b.clone(), folder],
            tokens: vec![ComposerToken {
                start: 3,
                end: 8,
                id: "space\u{1f}file".into(),
                text: "@file".into(),
            }],
            skill_names: vec!["deploy".into()],
        };
        store.save("one", &draft).unwrap();
        store
            .save(
                "two",
                &ComposerDraft {
                    text: "other".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        fs::write(first, b"changed").unwrap();
        fs::remove_file(second).unwrap();
        let reopened = ComposerDraftStore::new(base.join("store"));
        assert_eq!(reopened.load("one").unwrap(), Some(draft.clone()));
        assert_eq!(fs::read(&a).unwrap(), b"first");
        assert_eq!(fs::read(&b).unwrap(), b"second");
        assert_eq!(reopened.load("two").unwrap().unwrap().text, "other");
        let newer = ComposerDraft {
            text: "new edit".into(),
            ..draft.clone()
        };
        reopened.save("one", &newer).unwrap();
        assert!(!reopened.clear_if_matches("one", &draft).unwrap());
        reopened.prune_unreferenced().unwrap();
        assert!(a.exists() && b.exists());
        assert!(reopened.clear_if_matches("one", &newer).unwrap());
        reopened.prune_unreferenced().unwrap();
        assert!(!a.exists() && !b.exists());
        assert!(reopened.load("one").unwrap().is_none());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn snapshot_bytes_sanitizes_filename_and_respects_pruning() {
        let base = std::env::temp_dir().join(format!("composer-bytes-{}", uuid::Uuid::new_v4()));
        let store = ComposerDraftStore::new(base.join("store"));
        let path = store
            .snapshot_bytes("../evil/pasted.png", b"png-bytes")
            .unwrap();
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("pasted.png")
        );
        assert_eq!(fs::read(&path).unwrap(), b"png-bytes");

        let fallback = store.snapshot_bytes("..", b"x").unwrap();
        assert_eq!(
            fallback.file_name().and_then(|n| n.to_str()),
            Some("attachment.bin")
        );

        let draft = ComposerDraft {
            request_id: "r1".into(),
            text: "check this".into(),
            attachments: vec![path.clone()],
            ..Default::default()
        };
        store.save("scope", &draft).unwrap();
        store.prune_unreferenced().unwrap();
        assert!(path.exists());
        assert!(!fallback.exists());

        store.clear_if_matches("scope", &draft).unwrap();
        store.prune_unreferenced().unwrap();
        assert!(!path.exists());
        fs::remove_dir_all(base).unwrap();
    }
}
