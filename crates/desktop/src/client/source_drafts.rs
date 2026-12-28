//! Private, durable staging for attachment sends that have not been acknowledged.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DraftTarget {
    Chat {
        conversation: String,
        peer: Option<String>,
        run_id: Option<String>,
        steering_request_id: Option<String>,
        #[serde(default)]
        question_id: Option<String>,
    },
    Space {
        space_id: String,
        path: String,
        conversation: String,
        /// The message it answers.
        #[serde(default)]
        parent: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreparedDraft {
    pub body: String,
    pub request_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftRecord {
    pub id: String,
    pub server: String,
    pub target: DraftTarget,
    pub text: String,
    pub sources: Vec<PathBuf>,
    pub prepared: Option<PreparedDraft>,
    #[serde(default)]
    pub created_at_nanos: u128,
}

#[derive(Clone, Debug)]
pub struct DraftStore {
    root: PathBuf,
}

impl Default for DraftStore {
    fn default() -> Self {
        Self::new(super::profiles::servers_file_path().with_file_name("source-drafts"))
    }
}

impl DraftStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub(super) fn composer_store(&self) -> super::composer_drafts::ComposerDraftStore {
        super::composer_drafts::ComposerDraftStore::new(self.root.with_file_name("composer-drafts"))
    }

    fn draft_dir(&self, id: &str) -> PathBuf {
        self.root.join(hex::encode(Sha256::digest(id.as_bytes())))
    }

    pub fn create_or_load(
        &self,
        id: &str,
        server: &str,
        target: DraftTarget,
        text: &str,
        sources: &[PathBuf],
    ) -> anyhow::Result<DraftRecord> {
        if let Some(existing) = self.load(id)? {
            if existing.server != server || existing.target != target || existing.text != text {
                bail!("Attachment draft ID belongs to a different message");
            }
            return Ok(existing);
        }
        private_dir_all(&self.root)?;
        if let Some(parent) = self.root.parent().filter(|p| !p.as_os_str().is_empty()) {
            sync_dir(parent)?;
        }
        let final_dir = self.draft_dir(id);
        let temp_dir = self.root.join(format!(".staging-{}", uuid::Uuid::new_v4()));
        private_dir(&temp_dir)?;
        let result = (|| -> anyhow::Result<DraftRecord> {
            let mut staged = Vec::with_capacity(sources.len());
            for (index, source) in sources.iter().enumerate() {
                let meta = fs::symlink_metadata(source)
                    .with_context(|| format!("Cannot inspect {}", source.display()))?;
                if meta.is_dir() {
                    // Folder imports retain the existing local or remote directory behavior.
                    staged.push(source.clone());
                    continue;
                }
                if !meta.is_file() {
                    continue;
                }
                let name = source.file_name().context("Attachment has no filename")?;
                let slot = temp_dir.join(index.to_string());
                private_dir(&slot)?;
                let destination = slot.join(name);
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
                staged.push(final_dir.join(index.to_string()).join(name));
            }
            if staged.is_empty() {
                bail!("There are no regular files or folders to send");
            }
            let record = DraftRecord {
                id: id.to_owned(),
                server: server.to_owned(),
                target,
                text: text.to_owned(),
                sources: staged,
                prepared: None,
                created_at_nanos: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos(),
            };
            private_file(&temp_dir.join("lock"))?.sync_all()?;
            write_manifest(&temp_dir, &record)?;
            sync_dir(&temp_dir)?;
            match fs::rename(&temp_dir, &final_dir) {
                Ok(()) => sync_dir(&self.root)?,
                Err(e) if final_dir.exists() => {
                    let existing = self
                        .load(id)?
                        .context("Concurrent attachment draft is incomplete")?;
                    if existing.server != record.server
                        || existing.target != record.target
                        || existing.text != record.text
                    {
                        return Err(e.into());
                    }
                    return Ok(existing);
                }
                Err(e) => return Err(e.into()),
            }
            Ok(record)
        })();
        if temp_dir.exists() {
            let _ = fs::remove_dir_all(&temp_dir);
        }
        result
    }

    pub fn load(&self, id: &str) -> anyhow::Result<Option<DraftRecord>> {
        let path = self.draft_dir(id).join("manifest.json");
        match fs::read(&path) {
            Ok(bytes) => {
                let record: DraftRecord = serde_json::from_slice(&bytes)
                    .with_context(|| format!("Invalid attachment draft {}", path.display()))?;
                if record.id != id {
                    bail!("Attachment draft ID mismatch");
                }
                Ok(Some(record))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound && !self.draft_dir(id).exists() => {
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Returns recoverable drafts and errors for individual damaged entries.
    pub fn scan(&self) -> anyhow::Result<(Vec<DraftRecord>, Vec<String>)> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), Vec::new())),
            Err(e) => return Err(e.into()),
        };
        let mut records = Vec::new();
        let mut errors = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    errors.push(e.to_string());
                    continue;
                }
            };
            let filename = entry.file_name();
            let name = filename.to_string_lossy();
            if name
                .strip_prefix(".acknowledged-")
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
            {
                if let Err(err) = remove_retired(&entry.path()) {
                    log::warn!("Could not clean up acknowledged attachment draft: {err}");
                }
                continue;
            }
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let result = (|| -> anyhow::Result<DraftRecord> {
                let bytes = fs::read(path.join("manifest.json"))?;
                let record: DraftRecord = serde_json::from_slice(&bytes)?;
                if path != self.draft_dir(&record.id) {
                    bail!("Attachment draft ID mismatch");
                }
                Ok(record)
            })();
            match result {
                Ok(record) => records.push(record),
                Err(_) if !path.exists() => (), // Acknowledged and removed during the scan.
                Err(e) => errors.push(format!("{}: {e:#}", path.display())),
            }
        }
        records.sort_by(|a, b| (a.created_at_nanos, &a.id).cmp(&(b.created_at_nanos, &b.id)));
        Ok((records, errors))
    }

    pub fn list(&self) -> anyhow::Result<Vec<DraftRecord>> {
        let (records, errors) = self.scan()?;
        if !errors.is_empty() {
            bail!("Could not read attachment drafts: {}", errors.join("; "));
        }
        Ok(records)
    }

    pub fn save_prepared(&self, id: &str, prepared: PreparedDraft) -> anyhow::Result<DraftRecord> {
        let _lock = lock_draft(&self.draft_dir(id))?;
        let mut record = self.load(id)?.context("Attachment draft not found")?;
        if let Some(existing) = &record.prepared {
            if existing != &prepared {
                bail!("Attachment draft already has a different prepared request");
            }
            return Ok(record);
        }
        record.prepared = Some(prepared);
        write_manifest(&self.draft_dir(id), &record)?;
        Ok(record)
    }

    /// Call only after the server acknowledges the prepared request.
    pub fn remove(&self, id: &str) -> anyhow::Result<()> {
        let dir = self.draft_dir(id);
        let lock = match lock_draft(&dir) {
            Ok(lock) => lock,
            Err(e) if e.kind() == io::ErrorKind::NotFound && !dir.exists() => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        // Removing a large attachment tree can be interrupted. Retire the whole
        // entry first, so recovery only sees complete, unacknowledged drafts.
        let retired = self
            .root
            .join(format!(".acknowledged-{}", uuid::Uuid::new_v4()));
        fs::rename(dir, &retired)?;
        sync_dir(&self.root)?;
        drop(lock);
        remove_retired(&retired)?;
        Ok(())
    }
}

fn remove_retired(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn lock_draft(dir: &Path) -> io::Result<File> {
    // Older staged manifests have no lock file. Competing reopeners must acquire
    // the same inode, without truncating or replacing an existing lock.
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(dir.join("lock"))?;
    file.lock()?;
    if !same_file(&file.metadata()?, &fs::symlink_metadata(dir.join("lock"))?) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Attachment draft was replaced",
        ));
    }
    Ok(file)
}

pub(super) fn private_dir_all(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)?;
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Draft store is not a directory",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
pub(super) fn private_dir(path: &Path) -> io::Result<()> {
    #[allow(unused_mut)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}
pub(super) fn private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}
pub(super) fn sync_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}
fn write_manifest(dir: &Path, record: &DraftRecord) -> anyhow::Result<()> {
    let tmp = dir.join(format!(".manifest-{}", uuid::Uuid::new_v4()));
    let result = (|| -> anyhow::Result<()> {
        let mut file = private_file(&tmp)?;
        file.write_all(&serde_json::to_vec(record)?)?;
        file.sync_all()?;
        fs::rename(&tmp, dir.join("manifest.json"))?;
        sync_dir(dir)?;
        Ok(())
    })();
    if tmp.exists() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub(super) fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    if !a.is_file() || !b.is_file() || a.len() != b.len() || a.modified().ok() != b.modified().ok()
    {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if a.dev() != b.dev()
            || a.ino() != b.ino()
            || a.ctime() != b.ctime()
            || a.ctime_nsec() != b.ctime_nsec()
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn survives_restart_with_snapshots_and_immutable_prepared_request() {
        let base = std::env::temp_dir().join(format!("draft-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(base.join("one")).unwrap();
        fs::create_dir_all(base.join("two")).unwrap();
        let first = base.join("one/name.txt");
        let second = base.join("two/name.txt");
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"second").unwrap();
        let store = DraftStore::new(base.join("store"));
        let target = DraftTarget::Chat {
            conversation: "chat".into(),
            peer: None,
            run_id: None,
            steering_request_id: None,
            question_id: None,
        };
        let created = store
            .create_or_load(
                "draft",
                "server",
                target.clone(),
                "hello",
                &[first.clone(), second.clone()],
            )
            .unwrap();
        assert_ne!(created.sources[0], created.sources[1]);
        assert_eq!(created.sources[0].file_name(), first.file_name());
        fs::write(&first, b"changed").unwrap();
        fs::remove_file(&second).unwrap();
        fs::remove_file(store.draft_dir("draft").join("lock")).unwrap();
        let restarted = DraftStore::new(base.join("store"));
        let recovered = restarted
            .create_or_load("draft", "server", target, "hello", &[first, second])
            .unwrap();
        assert_eq!(fs::read(&recovered.sources[0]).unwrap(), b"first");
        assert_eq!(fs::read(&recovered.sources[1]).unwrap(), b"second");
        let prepared = PreparedDraft {
            body: "body".into(),
            request_id: "request".into(),
        };
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let other_store = restarted.clone();
        let other_barrier = barrier.clone();
        let other = std::thread::spawn(move || {
            other_barrier.wait();
            other_store.save_prepared(
                "draft",
                PreparedDraft {
                    body: "competing".into(),
                    request_id: "other".into(),
                },
            )
        });
        barrier.wait();
        let ours = restarted.save_prepared("draft", prepared.clone());
        let theirs = other.join().unwrap();
        assert_ne!(ours.is_ok(), theirs.is_ok());
        let prepared = restarted.load("draft").unwrap().unwrap().prepared.unwrap();
        assert_eq!(
            DraftStore::new(base.join("store")).list().unwrap()[0].prepared,
            Some(prepared)
        );
        assert!(
            restarted
                .save_prepared(
                    "draft",
                    PreparedDraft {
                        body: "other".into(),
                        request_id: "request".into()
                    }
                )
                .is_err()
        );
        let damaged = base.join("store/damaged");
        fs::create_dir(&damaged).unwrap();
        fs::write(damaged.join("manifest.json"), b"{").unwrap();
        let (valid, errors) = restarted.scan().unwrap();
        assert_eq!(valid.len(), 1);
        assert_eq!(valid[0].id, "draft");
        assert_eq!(errors.len(), 1);
        fs::remove_dir_all(damaged).unwrap();
        restarted.remove("draft").unwrap();
        restarted.remove("draft").unwrap();
        assert!(restarted.list().unwrap().is_empty());
        fs::remove_dir_all(base).unwrap();
    }
}
