//! An owner grant is local to this credential, server and Space. Only the explicitly
//! constructed catalog request (never the binding itself) crosses the network.
use super::{disk, page_data, versions};
use crate::client::{ApiClient, ApiError};
use crate::models::spaces::{
    FileKind, FolderSpace, SavedBy, SpaceTree, SyncStatus, TreeEntry, board_root,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::Mutex as AsyncMutex;

const SYNC_CHUNK_MAX_BYTES: usize = 512 * 1024;
const SYNC_CHUNK_MAX_ENTRIES: usize = 2_000;

fn chunk_entries(entries: &[Value], max_bytes: usize, max_entries: usize) -> Vec<Vec<Value>> {
    let mut chunks = Vec::new();
    let mut current = Vec::new();
    let mut current_bytes = 0usize;
    for entry in entries {
        let size = serde_json::to_string(entry).map_or(256, |s| s.len() + 2);
        if !current.is_empty()
            && (current.len() >= max_entries || current_bytes.saturating_add(size) > max_bytes)
        {
            chunks.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
        current.push(entry.clone());
        current_bytes = current_bytes.saturating_add(size);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

pub(in crate::client) fn is_canvas_child(path: &str) -> bool {
    board_root(path).is_some_and(|root| root != path)
}

/// Renames or moves an entry with what is kept about it.
pub(in crate::client) fn rename_entry(
    root: &Path,
    from: &str,
    to: &str,
) -> Result<TreeEntry, String> {
    let entry = disk::rename(root, from, to)?;
    versions::renamed(root, from, to);
    page_data::renamed(root, from, to);
    disk::renamed(root, from, to);
    Ok(entry)
}

/// Moves an entry to the Trash of My Space.
pub(in crate::client) fn trash_entry(root: &Path, path: &str) -> Result<(), String> {
    disk::trash(root, path)?;
    versions::deleted(root, path);
    page_data::deleted(root, path);
    Ok(())
}

fn should_auto_reclaim_personal(
    space_id: &str,
    base_url: &str,
    allow_loopback_reclaim: bool,
) -> bool {
    allow_loopback_reclaim
        && space_id == FolderSpace::PERSONAL_ID
        && crate::client::profiles::is_loopback_url(base_url)
}

fn sync_status_for_error(err: &ApiError) -> SyncStatus {
    if err.status_code == Some(409)
        || err.message.contains("Reconnect")
        || err.message.contains("linked folder changed")
        || err.message.contains("Folder disconnected")
        || err.message.contains("already linked to another")
    {
        SyncStatus::NeedsRelink {
            reason: err.message.clone(),
        }
    } else {
        SyncStatus::Error {
            message: err.message.clone(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct Binding {
    root: PathBuf,
    device: u64,
    inode: u64,
    token: String,
    #[serde(default)]
    pending_revocation: bool,
    #[serde(default)]
    pending_link: bool,
}
fn error(e: impl ToString) -> ApiError {
    ApiError::new(e.to_string(), None, None)
}

#[cfg(not(test))]
pub(in crate::client) fn directory() -> PathBuf {
    crate::client::profiles::servers_file_path().with_file_name("local-spaces")
}
#[cfg(test)]
pub(in crate::client) fn directory() -> PathBuf {
    static BASE: LazyLock<tempfile::TempDir> = LazyLock::new(|| tempfile::tempdir().unwrap());
    BASE.path().join("links")
}

pub(in crate::client) fn save(path: &Path, data: &impl Serialize) -> Result<(), ApiError> {
    temporary(path, data)?.persist(path).map_err(error)?;
    Ok(())
}

pub(in crate::client) fn save_bytes(path: &Path, bytes: &[u8]) -> Result<(), ApiError> {
    use std::io::Write as _;
    let mut tmp = temporary_in(path)?;
    tmp.write_all(bytes).map_err(error)?;
    tmp.as_file().sync_all().map_err(error)?;
    tmp.persist(path).map_err(error)?;
    Ok(())
}

fn create_private_dir(path: &Path, recursive: bool) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

fn temporary_in(path: &Path) -> Result<tempfile::NamedTempFile, ApiError> {
    let dir = path
        .parent()
        .ok_or_else(|| error("Missing storage directory"))?;
    create_private_dir(dir, true).map_err(error)?;
    tempfile::NamedTempFile::new_in(dir).map_err(error)
}

fn temporary(path: &Path, data: &impl Serialize) -> Result<tempfile::NamedTempFile, ApiError> {
    let mut tmp = temporary_in(path)?;
    serde_json::to_writer(tmp.as_file_mut(), data).map_err(error)?;
    tmp.as_file().sync_all().map_err(error)?;
    Ok(tmp)
}

impl Binding {
    #[cfg(test)]
    fn new(root: &Path) -> Result<Self, ApiError> {
        if !root.is_absolute() || root.is_symlink() {
            return Err(error("Choose a project folder on this computer"));
        }
        let root = root.canonicalize().map_err(error)?;
        let (device, inode) = disk::dir_identity(&root).map_err(error)?;
        let meta = root.metadata().map_err(error)?;
        let home = dirs::home_dir().ok_or_else(|| error("Missing home directory"))?;
        let home = home.canonicalize().unwrap_or(home);
        let private = std::env::var_os("RUSHDINO_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".rushdino"));
        let private = private.canonicalize().unwrap_or(private);
        let local_dir = directory();
        let local_dir = local_dir.canonicalize().unwrap_or(local_dir);
        if !meta.is_dir()
            || home.starts_with(&root)
            || root.starts_with(home.join("Library"))
            || [private, local_dir]
                .iter()
                .any(|p| p.starts_with(&root) || root.starts_with(p))
            || root
                .components()
                .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
            || [
                "/System",
                "/Library",
                "/etc",
                "/private/etc",
                "/usr",
                "/bin",
                "/sbin",
                "/dev",
                "/proc",
            ]
            .iter()
            .any(|p| root.starts_with(p))
        {
            return Err(error(
                "Choose a dedicated project folder outside private or system storage",
            ));
        }
        Ok(Self {
            root,
            device,
            inode,
            pending_revocation: false,
            pending_link: false,
            token: uuid::Uuid::new_v4().to_string(),
        })
    }
    fn verify(&self) -> Result<PathBuf, ApiError> {
        if self.pending_revocation {
            return Err(error("Folder disconnected"));
        }
        let meta = self
            .root
            .symlink_metadata()
            .map_err(|_| error("Reconnect the linked folder"))?;
        if !meta.is_dir()
            || disk::dir_identity(&self.root).ok() != Some((self.device, self.inode))
            || self.root.canonicalize().map_err(error)? != self.root
        {
            return Err(error("The linked folder changed. Link it again."));
        }
        Ok(self.root.clone())
    }
    // Atomic saves replace inodes. Preserve only those identities we replaced ourselves.
    fn aliases_path(&self) -> PathBuf {
        directory().join(format!("aliases-{}-{}.json", self.device, self.inode))
    }
    fn aliases(&self) -> Result<HashMap<String, String>, ApiError> {
        match fs::read(self.aliases_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(error),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
            Err(e) => Err(error(e)),
        }
    }
    fn entries(&self) -> Result<Vec<Value>, ApiError> {
        let mut entries = disk::scan(&self.verify()?).map_err(error)?;
        let original_aliases = self.aliases()?;
        let raw_ids: HashSet<String> = entries
            .iter()
            .filter_map(|e| e["id"].as_str().map(str::to_owned))
            .collect();
        let mut pruned: HashMap<String, String> = original_aliases
            .iter()
            .filter(|(raw, _)| raw_ids.contains(*raw))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        // Reserve raw IDs for unaliased live entries so a stale alias can never collide
        // with a newly created file that reused a freed inode.
        let mut used_ids: HashSet<String> = raw_ids
            .iter()
            .filter(|id| !pruned.contains_key(*id))
            .cloned()
            .collect();
        let mut kept_aliases: HashMap<String, String> = HashMap::with_capacity(pruned.len());
        for entry in &mut entries {
            let Some(raw) = entry["id"].as_str().map(str::to_owned) else {
                continue;
            };
            if let Some(mapped) = pruned.remove(&raw) {
                if used_ids.insert(mapped.clone()) {
                    entry["id"] = json!(mapped);
                    kept_aliases.insert(raw, mapped);
                } else if used_ids.insert(raw.clone()) {
                    // Collision detected (e.g. inode reuse); drop the stale alias and use raw ID.
                } else {
                    let fresh = uuid::Uuid::new_v4().to_string();
                    used_ids.insert(fresh.clone());
                    entry["id"] = json!(fresh);
                    kept_aliases.insert(raw, fresh);
                }
            }
        }
        if kept_aliases != original_aliases {
            let aliases_path = self.aliases_path();
            if kept_aliases.is_empty() {
                if let Err(e) = fs::remove_file(&aliases_path)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    log::warn!("failed to remove empty local Space aliases: {e}");
                }
            } else if let Err(e) = save(&aliases_path, &kept_aliases) {
                log::warn!("failed to persist pruned local Space aliases: {e}");
            }
        }
        self.verify()?;
        Ok(entries)
    }
}

#[derive(Default)]
struct LinkState {
    rendering: Mutex<Vec<std::sync::Weak<std::sync::atomic::AtomicBool>>>,
    cancel: Mutex<Arc<std::sync::atomic::AtomicBool>>,
    sync: Arc<AsyncMutex<()>>,
    disk: Arc<AsyncMutex<()>>,
    poll: Arc<AsyncMutex<Option<std::time::Instant>>>,
    scanned: Mutex<Option<std::time::Instant>>,
    generation: std::sync::atomic::AtomicU64,
    sent: Mutex<Option<([u8; 32], std::time::Instant)>>,
    sync_status: Mutex<SyncStatus>,
}
type Gate = Arc<LinkState>;
static GATES: LazyLock<Mutex<HashMap<String, Gate>>> = LazyLock::new(Default::default);
impl ApiClient {
    fn gate(&self, id: &str) -> Gate {
        GATES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(self.local_scope(id))
            .or_default()
            .clone()
    }
    pub(in crate::client) fn stable_id(&self, space: &str, id: &str) -> Result<String, ApiError> {
        Ok(self
            .binding(space)?
            .aliases()?
            .remove(id)
            .unwrap_or_else(|| id.to_string()))
    }
    pub(in crate::client) fn cancellation(&self, id: &str) -> Arc<std::sync::atomic::AtomicBool> {
        self.gate(id)
            .cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub(in crate::client) fn track_render(
        &self,
        id: &str,
        stop: &Arc<std::sync::atomic::AtomicBool>,
    ) {
        let gate = self.gate(id);
        let mut renders = gate.rendering.lock().unwrap_or_else(|e| e.into_inner());
        renders.retain(|w| w.strong_count() > 0);
        renders.push(Arc::downgrade(stop));
    }
    fn ensure_watcher(&self, id: &str, root: PathBuf) {
        let gate = self.gate(id);
        let invalidate = Arc::new(move || {
            *gate.scanned.lock().unwrap_or_else(|e| e.into_inner()) = None;
        });
        self.local_coordinator().watch_root(id, root, invalidate);
    }
    fn set_sync_status(&self, id: &str, status: SyncStatus) {
        let changed = {
            let gate = self.gate(id);
            let mut guard = gate.sync_status.lock().unwrap_or_else(|e| e.into_inner());
            if *guard == status {
                false
            } else {
                *guard = status.clone();
                true
            }
        };
        if changed {
            self.local_coordinator().emit_sync_status(id, status);
        }
    }
    pub fn local_sync_status(&self, space_id: &str) -> SyncStatus {
        self.gate(space_id)
            .sync_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub(crate) fn stop_local_work(&self, id: &str) {
        let gate = self.gate(id);
        let mut cancel = gate.cancel.lock().unwrap_or_else(|e| e.into_inner());
        cancel.store(true, std::sync::atomic::Ordering::Release);
        *cancel = Arc::default();
        let mut renders = gate.rendering.lock().unwrap_or_else(|e| e.into_inner());
        for render in renders.drain(..) {
            if let Some(flag) = render.upgrade() {
                flag.store(true, std::sync::atomic::Ordering::Release);
            }
        }
        self.local_coordinator().stop(id);
    }
    pub(in crate::client) fn local_access(&self, id: &str, token: &str) -> bool {
        self.binding(id)
            .is_ok_and(|b| token == b.token && b.verify().is_ok())
    }
    pub(crate) fn refresh_local(&self, id: &str) {
        *self
            .gate(id)
            .scanned
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }
    #[cfg(not(test))]
    fn personal_home(&self) -> Result<PathBuf, ApiError> {
        crate::client::backend::local_home().ok_or_else(|| error("Missing RushDino home"))
    }

    #[cfg(test)]
    fn personal_home(&self) -> Result<PathBuf, ApiError> {
        Ok(directory().join(self.local_scope("test-home")))
    }

    fn new_personal_binding(&self) -> Result<(PathBuf, Binding), ApiError> {
        let home = self.personal_home()?;
        if !home.is_absolute() || home.is_symlink() {
            return Err(error("My Space requires a real RushDino home directory"));
        }
        create_private_dir(&home, true).map_err(error)?;
        let root = home.canonicalize().map_err(error)?.join("space");
        match create_private_dir(&root, false) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(error(e)),
        }
        let meta = root.symlink_metadata().map_err(error)?;
        if !meta.is_dir() || root.canonicalize().map_err(error)? != root {
            return Err(error("My Space must be a real directory"));
        }
        let (device, inode) = disk::dir_identity(&root).map_err(error)?;
        let binding = Binding {
            root: root.clone(),
            device,
            inode,
            pending_revocation: false,
            pending_link: true,
            token: uuid::Uuid::new_v4().to_string(),
        };
        Ok((root, binding))
    }

    // Persist the grant before contacting the server. Never overwrite an old
    // binding or silently recreate a moved root. Concurrent launches share the winner.
    fn ensure_personal(&self) -> Result<FolderSpace, ApiError> {
        let id = FolderSpace::PERSONAL_ID;
        let path = self.binding_path(id);
        if !path.try_exists().map_err(error)? {
            let (_, binding) = self.new_personal_binding()?;
            if let Err(e) = temporary(&path, &binding)?.persist_noclobber(&path)
                && e.error.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(error(e));
            }
        }
        let root = self.local_space_root(id)?;
        self.ensure_watcher(id, root.clone());
        Ok(FolderSpace {
            id: id.into(),
            name: "My Space".into(),
            path: root.to_string_lossy().into_owned(),
            managed: false,
            ..Default::default()
        })
    }

    /// Re-bind My Space (`~/.rushdino/space`) with fresh `(dev, ino)` and token,
    /// calling `PUT /api/spaces/personal` and `action: "relink"` on `/api/spaces/:id/local`.
    /// Persists `pending_link: true` write-ahead before contacting the server.
    pub async fn relink_personal_space(&self) -> Result<FolderSpace, ApiError> {
        let id = FolderSpace::PERSONAL_ID;
        let gate = self.gate(id);
        let _sync_guard = gate.sync.clone().lock_owned().await;
        let _disk_guard = gate.disk.clone().lock_owned().await;
        self.stop_local_work(id);

        // Read prior binding and persist the pending replacement BEFORE contacting the server,
        // so a crash or dropped response can recover via `sync_local` ("check").
        let api = self.clone();
        let (root, binding, old_binding) = tokio::task::spawn_blocking(move || {
            let old = api.binding(id).ok();
            let (root, binding) = api.new_personal_binding()?;
            save(&api.binding_path(id), &binding)?;
            Ok::<_, ApiError>((root, binding, old))
        })
        .await
        .map_err(error)??;

        let rollback = |api: &ApiClient, old: Option<Binding>| {
            let api = api.clone();
            async move {
                let _ = tokio::task::spawn_blocking(move || {
                    let path = api.binding_path(id);
                    if let Some(prev) = old {
                        let _ = save(&path, &prev);
                    } else {
                        let _ = fs::remove_file(path);
                    }
                })
                .await;
            }
        };

        let personal: FolderSpace = match self
            .send_json(reqwest::Method::PUT, "/api/spaces/personal", None)
            .await
        {
            Ok(p) => p,
            Err(e) => {
                if e.status_code
                    .is_some_and(|s| matches!(s, 400 | 401 | 403 | 404 | 409 | 413 | 422))
                {
                    rollback(self, old_binding).await;
                }
                self.set_sync_status(id, sync_status_for_error(&e));
                return Err(e);
            }
        };
        if !personal.is_personal() {
            let e = error("Unexpected My Space identity");
            rollback(self, old_binding).await;
            self.set_sync_status(id, sync_status_for_error(&e));
            return Err(e);
        }

        if let Err(e) = self.send_catalog_unlocked(id, &binding, "relink").await {
            if e.status_code
                .is_some_and(|s| matches!(s, 400 | 401 | 403 | 404 | 409 | 413 | 422))
            {
                rollback(self, old_binding).await;
            }
            self.set_sync_status(id, sync_status_for_error(&e));
            return Err(e);
        }

        let saved = Binding {
            pending_link: false,
            pending_revocation: false,
            ..binding
        };
        let api = self.clone();
        let saved_for_disk = saved.clone();
        tokio::task::spawn_blocking(move || {
            save(&api.binding_path(id), &saved_for_disk)?;
            let keep = saved_for_disk.aliases_path();
            if let Some(old) = old_binding {
                let old_aliases = old.aliases_path();
                if old_aliases != keep {
                    let _ = fs::remove_file(old_aliases);
                }
            }
            #[cfg(not(test))]
            if let Ok(read_dir) = fs::read_dir(directory()) {
                for item in read_dir.flatten() {
                    let path = item.path();
                    let name = item.file_name();
                    let name = name.to_string_lossy();
                    if name.starts_with("aliases-") && name.ends_with(".json") && path != keep {
                        let _ = fs::remove_file(path);
                    }
                }
            }
            Ok::<_, ApiError>(())
        })
        .await
        .map_err(error)??;

        *gate.sent.lock().unwrap_or_else(|e| e.into_inner()) = None;
        gate.generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.refresh_local(id);
        self.ensure_watcher(id, root.clone());
        self.set_sync_status(id, SyncStatus::Synced);
        self.local_coordinator().emit_relinked(id);
        self.local_coordinator().emit_catalog_changed(id);
        Ok(FolderSpace {
            id: id.into(),
            name: "My Space".into(),
            path: root.to_string_lossy().into_owned(),
            managed: false,
            ..Default::default()
        })
    }

    pub async fn personal_space(&self) -> Result<FolderSpace, ApiError> {
        let api = self.clone();
        let space = tokio::task::spawn_blocking(move || api.ensure_personal())
            .await
            .map_err(error)??;
        self.schedule_checks(&space.id);
        Ok(space)
    }

    pub(in crate::client) async fn local_tree(&self, id: &str) -> Result<SpaceTree, ApiError> {
        let space = if id == FolderSpace::PERSONAL_ID {
            Some(self.personal_space().await?)
        } else {
            None
        };
        let entries = self
            .disk(id, false, |root| {
                let mut entries = vec![TreeEntry {
                    path: String::new(),
                    kind: FileKind::Folder,
                    ..Default::default()
                }];
                for item in disk::scan(root)? {
                    let mut entry: TreeEntry =
                        serde_json::from_value(item).map_err(|e| e.to_string())?;
                    // The scan names kinds as servers know them.
                    entry.kind = entry.kind.of(&entry.path);
                    entries.push(entry);
                }
                let mut child_counts = HashMap::<String, u64>::new();
                for entry in &entries {
                    if !entry.path.is_empty() {
                        *child_counts.entry(entry.parent().to_owned()).or_default() += 1;
                    }
                }
                for entry in &mut entries {
                    if entry.is_folder() && !entry.path.is_empty() {
                        entry.child_count =
                            Some(child_counts.get(&entry.path).copied().unwrap_or(0));
                    }
                    entry.local_owner = true;
                    entry.local_available = true;
                    entry.device_name = Some("This computer".into());
                }
                Ok(entries)
            })
            .await?;
        let truncated = entries.len().saturating_sub(1) >= disk::MAX_SCAN_ENTRIES;
        Ok(SpaceTree {
            space,
            entries,
            truncated,
        })
    }
    fn binding_path(&self, id: &str) -> PathBuf {
        directory().join(self.local_scope(id))
    }
    fn binding(&self, id: &str) -> Result<Binding, ApiError> {
        let data = fs::read(self.binding_path(id))
            .map_err(|_| error("Open this file on its linked computer"))?;
        let binding: Binding = serde_json::from_slice(&data).map_err(error)?;
        if id == FolderSpace::PERSONAL_ID {
            let home = self.personal_home()?;
            if home.is_symlink()
                || binding.root != home.canonicalize().map_err(error)?.join("space")
            {
                return Err(error("My Space is already linked to another folder"));
            }
        } else if !cfg!(test) {
            return Err(error("Only My Space is available on this desktop"));
        }
        Ok(binding)
    }
    pub(in crate::client) fn local_space_root(&self, id: &str) -> Result<PathBuf, ApiError> {
        self.binding(id)?.verify()
    }
    pub fn local_space_path(&self, id: &str, path: &str) -> Result<PathBuf, ApiError> {
        disk::resolve(&self.local_space_root(id)?, path).map_err(error)
    }
    /// Returns the Space-relative `/` path if `target` resolves inside Space `id`'s local root.
    pub fn local_space_relative_path(&self, id: &str, target: &std::path::Path) -> Option<String> {
        let root = self.local_space_root(id).ok()?.canonicalize().ok()?;
        let canonical = target.canonicalize().ok()?;
        let rel = canonical.strip_prefix(&root).ok()?;
        let parts: Vec<String> = rel
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(seg) => seg.to_str().map(str::to_owned),
                _ => None,
            })
            .collect();
        let joined = parts.join("/");
        crate::models::spaces::space_relative_path(&joined).then_some(joined)
    }
    async fn send_catalog(&self, id: &str, b: &Binding, action: &str) -> Result<(), ApiError> {
        let entries = if matches!(action, "link" | "relink" | "sync") {
            let _disk = self.gate(id).disk.clone().lock_owned().await;
            let binding = b.clone();
            tokio::task::spawn_blocking(move || binding.entries())
                .await
                .map_err(error)??
        } else {
            vec![]
        };
        self.send_catalog_with_entries(id, b, action, entries).await
    }
    async fn send_catalog_unlocked(
        &self,
        id: &str,
        b: &Binding,
        action: &str,
    ) -> Result<(), ApiError> {
        let entries = if matches!(action, "link" | "relink" | "sync") {
            let binding = b.clone();
            tokio::task::spawn_blocking(move || binding.entries())
                .await
                .map_err(error)??
        } else {
            vec![]
        };
        self.send_catalog_with_entries(id, b, action, entries).await
    }
    async fn send_catalog_with_entries(
        &self,
        id: &str,
        b: &Binding,
        action: &str,
        entries: Vec<Value>,
    ) -> Result<(), ApiError> {
        let device_name = if cfg!(target_os = "macos") {
            "Mac"
        } else {
            "Desktop"
        };
        let truncated = entries.len() >= disk::MAX_SCAN_ENTRIES;
        use sha2::{Digest, Sha256};
        let gate = self.gate(id);
        let digest_payload = json!({
            "action": action,
            "token": b.token,
            "deviceName": device_name,
            "truncated": truncated,
            "entries": &entries,
        });
        let digest: [u8; 32] =
            Sha256::digest(serde_json::to_vec(&digest_payload).map_err(error)?).into();
        if action == "sync"
            && gate
                .sent
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some_and(|(prior, at)| {
                    prior == digest && at.elapsed() < Duration::from_secs(60)
                })
        {
            return Ok(());
        }
        let route = format!("/api/spaces/{}/local", Self::path_segment(id));
        let chunks = chunk_entries(&entries, SYNC_CHUNK_MAX_BYTES, SYNC_CHUNK_MAX_ENTRIES);
        if chunks.len() <= 1 {
            let _: Value = self.post_json(&route, Some(&digest_payload)).await?;
        } else {
            let sync_id = uuid::Uuid::new_v4().to_string();
            let chunk_total = chunks.len() as u32;
            for (index, chunk) in chunks.into_iter().enumerate() {
                let body = json!({
                    "action": action,
                    "token": b.token,
                    "deviceName": device_name,
                    "entries": chunk,
                    "syncId": sync_id,
                    "chunkIndex": index as u32,
                    "chunkTotal": chunk_total,
                    "truncated": truncated,
                });
                let _: Value = self.post_json(&route, Some(&body)).await?;
            }
        }
        if action != "check" {
            *gate.scanned.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *gate.sent.lock().unwrap_or_else(|e| e.into_inner()) = if action == "sync" {
                Some((digest, std::time::Instant::now()))
            } else {
                None
            };
        }
        Ok(())
    }
    #[cfg(test)]
    pub async fn link_local_space(&self, id: &str, root: &Path) -> Result<(), ApiError> {
        let _guard = self.gate(id).sync.clone().lock_owned().await;
        let b = Binding::new(root)?;
        let path = self.binding_path(id);
        if let Ok(old) = self.binding(id)
            && old.pending_revocation
        {
            self.finish_unlink(id, &old).await?;
        } else if let Ok(old) = self.binding(id) {
            if old.root != b.root || old.device != b.device || old.inode != b.inode {
                return Err(error("Disconnect the previous folder first"));
            }
            match self.send_catalog(id, &old, "check").await {
                Ok(()) => {
                    return self.send_catalog(id, &old, "sync").await;
                }
                Err(e) if e.code.as_deref() == Some("local_link_forbidden") => {
                    // A replacement grant must not keep work started under the old token alive,
                    // even when it points to the same folder.
                    self.stop_local_work(id);
                }
                Err(e) => return Err(e),
            }
        }
        // Persist the capability first so a lost response can be recovered by refresh.
        save(&path, &b)?;
        let result = self.send_catalog(id, &b, "link").await;
        if let Err(e) = &result
            && e.status_code
                .is_some_and(|s| matches!(s, 400 | 401 | 403 | 404 | 409 | 413 | 422))
        {
            let _ = fs::remove_file(path);
        }
        result
    }
    #[cfg(test)]
    pub async fn unlink_local_space(&self, id: &str) -> Result<(), ApiError> {
        let _guard = self.gate(id).sync.clone().lock_owned().await;
        let _disk = self.gate(id).disk.clone().lock_owned().await;
        let mut b = self.binding(id)?;
        b.pending_revocation = true;
        save(&self.binding_path(id), &b)?;
        self.stop_local_work(id);
        self.finish_unlink(id, &b).await
    }
    async fn finish_unlink(&self, id: &str, b: &Binding) -> Result<(), ApiError> {
        if let Err(e) = self.send_catalog(id, b, "unlink").await
            && !matches!(e.status_code, Some(403 | 404))
        {
            return Err(e);
        }
        fs::remove_file(self.binding_path(id)).map_err(error)
    }
    pub(in crate::client) async fn sync_local(&self, id: &str) -> Result<(), ApiError> {
        let _guard = self.gate(id).sync.clone().lock_owned().await;
        let api = self.clone();
        let space = id.to_owned();
        let b = match tokio::task::spawn_blocking(move || api.binding(&space))
            .await
            .map_err(error)?
        {
            Ok(b) => b,
            Err(e) => {
                self.set_sync_status(id, sync_status_for_error(&e));
                return Err(e);
            }
        };
        if b.pending_revocation {
            let res = self.finish_unlink(id, &b).await;
            if let Err(e) = &res {
                self.set_sync_status(id, sync_status_for_error(e));
            }
            return res;
        }
        let check_b = b.clone();
        let verified_root = match tokio::task::spawn_blocking(move || check_b.verify())
            .await
            .map_err(error)?
        {
            Ok(root) => root,
            Err(e) => {
                self.set_sync_status(id, sync_status_for_error(&e));
                return Err(e);
            }
        };
        self.ensure_watcher(id, verified_root);
        let gate = self.gate(id);
        let generation = gate.generation.load(std::sync::atomic::Ordering::Acquire);
        if gate
            .scanned
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|at| at.elapsed() < Duration::from_secs(15))
        {
            return Ok(());
        }
        if matches!(self.local_sync_status(id), SyncStatus::Idle) {
            self.set_sync_status(id, SyncStatus::Syncing);
        }
        let sync_result: Result<(), ApiError> = async {
            if b.pending_link {
                let personal: FolderSpace = self
                    .send_json(reqwest::Method::PUT, "/api/spaces/personal", None)
                    .await?;
                if !personal.is_personal() {
                    return Err(error("Unexpected My Space identity"));
                }
                // A previous link may have succeeded even if the response was lost.
                match self.send_catalog(id, &b, "check").await {
                    Ok(()) => self.send_catalog(id, &b, "sync").await?,
                    Err(e)
                        if e.code.as_deref() == Some("local_link_forbidden")
                            || matches!(e.status_code, Some(403 | 404)) =>
                    {
                        if let Err(link_err) = self.send_catalog(id, &b, "link").await {
                            if link_err.status_code == Some(409) {
                                if should_auto_reclaim_personal(id, &self.base_url, !cfg!(test)) {
                                    self.send_catalog(id, &b, "relink").await?;
                                } else {
                                    return Err(ApiError::new(
                                        "My Space is already linked to another device. Relink from this computer to take over.",
                                        Some(409),
                                        link_err.code,
                                    ));
                                }
                            } else {
                                return Err(link_err);
                            }
                        }
                    }
                    Err(e) => return Err(e),
                }
                let api = self.clone();
                let space = id.to_owned();
                let updated = Binding {
                    pending_link: false,
                    ..b
                };
                tokio::task::spawn_blocking(move || save(&api.binding_path(&space), &updated))
                    .await
                    .map_err(error)??;
            } else {
                match self.send_catalog(id, &b, "check").await {
                    Ok(()) => self.send_catalog(id, &b, "sync").await?,
                    Err(e)
                        if id == FolderSpace::PERSONAL_ID
                            && (e.code.as_deref() == Some("local_link_forbidden")
                                || matches!(e.status_code, Some(403 | 404))) =>
                    {
                        let personal: FolderSpace = self
                            .send_json(reqwest::Method::PUT, "/api/spaces/personal", None)
                            .await?;
                        if !personal.is_personal() {
                            return Err(error("Unexpected My Space identity"));
                        }
                        if let Err(link_err) = self.send_catalog(id, &b, "link").await {
                            if link_err.status_code == Some(409) {
                                if should_auto_reclaim_personal(id, &self.base_url, !cfg!(test)) {
                                    self.send_catalog(id, &b, "relink").await?;
                                } else {
                                    return Err(ApiError::new(
                                        "My Space is already linked to another device. Relink from this computer to take over.",
                                        Some(409),
                                        link_err.code,
                                    ));
                                }
                            } else {
                                return Err(link_err);
                            }
                        }
                    }
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        }
        .await;
        match sync_result {
            Ok(()) => {
                let mut scanned = gate.scanned.lock().unwrap_or_else(|e| e.into_inner());
                if generation == gate.generation.load(std::sync::atomic::Ordering::Acquire) {
                    *scanned = Some(std::time::Instant::now());
                }
                drop(scanned);
                self.set_sync_status(id, SyncStatus::Synced);
                self.local_coordinator().emit_catalog_changed(id);
                Ok(())
            }
            Err(e) => {
                self.set_sync_status(id, sync_status_for_error(&e));
                Err(e)
            }
        }
    }
    pub(crate) fn schedule_checks(&self, id: &str) {
        let api = self.clone();
        let id = id.to_owned();
        let Ok(mut last) = self.gate(&id).poll.clone().try_lock_owned() else {
            return;
        };
        if last.is_some_and(|at| at.elapsed() < Duration::from_secs(4)) {
            return;
        }
        *last = Some(std::time::Instant::now());
        tokio::spawn(async move {
            let _guard = last;
            if id == FolderSpace::PERSONAL_ID {
                let check_api = api.clone();
                match tokio::task::spawn_blocking(move || check_api.ensure_personal()).await {
                    Ok(Ok(_)) => {}
                    Ok(Err(e)) => {
                        log::warn!("local Space check ensure_personal failed: {e}");
                        api.set_sync_status(&id, sync_status_for_error(&e));
                        return;
                    }
                    Err(e) => {
                        let e = error(e);
                        log::warn!("local Space check ensure_personal join failed: {e}");
                        api.set_sync_status(&id, sync_status_for_error(&e));
                        return;
                    }
                }
            }
            if let Err(e) = api.sync_local(&id).await {
                log::warn!("local Space sync failed for {id}: {e}");
                return;
            }
            let bind_api = api.clone();
            let bind_id = id.clone();
            let binding =
                match tokio::task::spawn_blocking(move || bind_api.binding(&bind_id)).await {
                    Ok(Ok(b)) => b,
                    Ok(Err(e)) => {
                        log::warn!("local Space binding read failed for {id}: {e}");
                        api.set_sync_status(&id, sync_status_for_error(&e));
                        return;
                    }
                    Err(e) => {
                        log::warn!("local Space binding task failed for {id}: {e}");
                        return;
                    }
                };
            if let Err(e) = api.poll_local_jobs(&id, &binding.token).await {
                log::warn!("local Space job poll failed for {id}: {e}");
            }
        });
    }
    pub(in crate::client) async fn disk<T: Send + 'static>(
        &self,
        id: &str,
        modified: bool,
        op: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
    ) -> Result<T, ApiError> {
        self.disk_inner(id, modified, true, op).await
    }
    pub(in crate::client) async fn disk_inner<T: Send + 'static>(
        &self,
        id: &str,
        modified: bool,
        spawn_sync: bool,
        op: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
    ) -> Result<T, ApiError> {
        let gate = self.gate(id);
        let guard = gate.disk.clone().lock_owned().await;
        let api = self.clone();
        let space = id.to_owned();
        let output = tokio::task::spawn_blocking(move || {
            // A cancelled future can leave a blocking write running. Hold the gate until it exits.
            let _guard = guard;
            let root = api.local_space_root(&space)?;
            op(&root).map_err(|message| {
                if message.starts_with("File changed") {
                    ApiError::new(message, Some(409), None)
                } else if disk::is_not_found_error(&message) {
                    ApiError::new(message, Some(404), Some("not_found".into()))
                } else {
                    error(message)
                }
            })
        })
        .await
        .map_err(error)??;
        if modified {
            gate.generation
                .fetch_add(1, std::sync::atomic::Ordering::Release);
            self.refresh_local(id);
            if spawn_sync {
                let api = self.clone();
                let space = id.to_owned();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    let _ = api.sync_local(&space).await;
                });
            }
        }
        Ok(output)
    }
    pub(in crate::client) fn save_with_aliases(
        &self,
        id: &str,
        root: &Path,
        path: &str,
        content: impl AsRef<[u8]>,
        revision: Option<&str>,
    ) -> Result<Value, String> {
        let b = self.binding(id).map_err(|e| e.message)?;
        if root != b.root {
            return Err("The linked folder changed".into());
        }
        if is_canvas_child(path) {
            let entry = disk::write(root, path, content, revision)?;
            return Ok(json!(entry));
        }
        let mut aliases = b.aliases().map_err(|e| e.message)?;
        let old = disk::identity(root, path)?;
        let entry = disk::write(root, path, content, revision)?;
        let new = disk::identity(root, path)?;
        let stable = aliases.remove(&old).unwrap_or(old);
        aliases.insert(new, stable);
        save(&b.aliases_path(), &aliases).map_err(|e| e.message)?;
        Ok(json!(entry))
    }
    pub(in crate::client) async fn save_local(
        &self,
        id: &str,
        path: &str,
        content: String,
        revision: Option<String>,
    ) -> Result<Value, ApiError> {
        let api = self.clone();
        let space = id.to_owned();
        let path = path.to_owned();
        self.disk(id, true, move |root| {
            versions::keeping(root, &path, content.as_bytes(), SavedBy::You, || {
                api.save_with_aliases(&space, root, &path, &content, revision.as_deref())
            })
        })
        .await
    }
    pub(in crate::client) async fn save_local_force(
        &self,
        id: &str,
        path: &str,
        content: String,
    ) -> Result<Value, ApiError> {
        let api = self.clone();
        let space = id.to_owned();
        let path = path.to_owned();
        self.disk(id, true, move |root| {
            versions::keeping(root, &path, content.as_bytes(), SavedBy::You, || {
                let b = api.binding(&space).map_err(|e| e.message)?;
                if root != b.root {
                    return Err("The linked folder changed".into());
                }
                if is_canvas_child(&path) {
                    let entry = disk::write_force(root, &path, &content)?;
                    return Ok(json!(entry));
                }
                let old = disk::identity(root, &path)?;
                let mut aliases = b.aliases().map_err(|e| e.message)?;
                let entry = disk::write_force(root, &path, &content)?;
                let new = disk::identity(root, &path)?;
                let stable = aliases.remove(&old).unwrap_or(old);
                aliases.insert(new, stable);
                save(&b.aliases_path(), &aliases).map_err(|e| e.message)?;
                Ok(json!(entry))
            })
        })
        .await
    }
    pub async fn rename_local_entry(
        &self,
        id: &str,
        path: &str,
        to: &str,
    ) -> Result<TreeEntry, ApiError> {
        let (path, to) = (path.to_owned(), to.to_owned());
        self.disk(id, true, move |root| rename_entry(root, &path, &to))
            .await
    }
    pub async fn import_local_space(
        &self,
        id: &str,
        folder: &str,
        paths: &[PathBuf],
    ) -> Result<Vec<String>, ApiError> {
        let (folder, paths) = (folder.to_owned(), paths.to_vec());
        self.disk(id, true, move |root| disk::import(root, &folder, &paths))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::spaces::{FileMessageRequest, NewFileKind};
    use axum::{
        Json, Router,
        extract::State,
        routing::{post, put},
    };

    type Events = Arc<Mutex<Vec<Value>>>;
    async fn record(State(events): State<Events>, Json(request): Json<Value>) -> Json<Value> {
        events.lock().unwrap().push(request);
        Json(json!({"ok":true}))
    }
    // Failure cases: an Office file listed in My Space comes back as a file no page shows, so a
    // click only reveals it in Finder; a deck opens as a canvas; a file that merely ends in
    // .canvas turns into a board.
    #[tokio::test]
    async fn office_files_and_decks_keep_their_kind_in_the_folder_list() {
        use crate::models::spaces::FileKind;
        let api = ApiClient::new("http://127.0.0.1:1", &"48".repeat(32)).unwrap();
        let space = api.personal_space().await.unwrap();
        let root = api.local_space_path(&space.id, "").unwrap();
        for name in [
            "Plan.pptx",
            "letter.DOCX",
            "costs.xlsx",
            "archive.zip",
            "fake.canvas",
        ] {
            fs::write(root.join(name), "x").unwrap();
        }
        for name in ["Talk.slides", "App.canvas"] {
            fs::create_dir(root.join(name)).unwrap();
        }
        let tree = api.space_tree(&space.id).await.unwrap();
        let kind = |name: &str| tree.entries.iter().find(|e| e.path == name).unwrap().kind;
        for name in ["Plan.pptx", "letter.DOCX", "costs.xlsx"] {
            assert_eq!(kind(name), FileKind::Office, "{name}");
        }
        assert_eq!(kind("Talk.slides"), FileKind::Slides);
        assert_eq!(kind("App.canvas"), FileKind::Canvas);
        assert_eq!(kind("archive.zip"), FileKind::Other);
        assert_eq!(kind("fake.canvas"), FileKind::Other);
    }
    #[tokio::test]
    async fn personal_space_is_local_offline_and_refuses_replacements() {
        let api = ApiClient::new("http://127.0.0.1:1", &"12".repeat(32)).unwrap();
        let (first, second) = tokio::join!(api.list_spaces(), api.personal_space());
        let space = second.unwrap();
        assert_eq!(first.unwrap(), vec![space.clone()]);
        assert!(space.is_personal());
        let root = api
            .personal_home()
            .unwrap()
            .canonicalize()
            .unwrap()
            .join("space");
        let id = &space.id;
        assert_eq!(api.local_space_path(id, "").unwrap(), root);
        api.space_new_folder(id, "", "Drafts").await.unwrap();
        let path = "Drafts/Note.md";
        api.space_new_file(id, "Drafts", "Note.md", NewFileKind::Doc)
            .await
            .unwrap();
        let doc = api.space_read_file(id, path).await.unwrap().file;
        api.space_write_file(id, path, "offline".into(), doc.modified_at)
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(root.join("Drafts/Note.md")).unwrap(),
            "offline"
        );
        assert!(api.space_read_file(id, "/Drafts/Note.md").await.is_err());
        assert!(api.space_read_file(id, "../Drafts/Note.md").await.is_err());
        assert!(api.space_new_folder(id, "", "").await.is_err());
        assert!(api.space_new_folder(id, "", "../Bad").await.is_err());
        let tree = api.space_tree(id).await.unwrap();
        assert_eq!(
            tree.entries
                .iter()
                .map(|e| e.path.as_str())
                .collect::<Vec<_>>(),
            ["", "Drafts", path]
        );
        assert!(
            tree.entries
                .iter()
                .all(|e| e.local_available && e.local_owner)
        );
        fs::rename(&root, root.with_extension("moved")).unwrap();
        assert!(api.list_spaces().await.is_err());
        assert!(!root.exists());
        fs::create_dir(&root).unwrap();
        assert!(api.space_tree(id).await.is_err());
        assert!(api.space_new_folder(id, "", "Bad").await.is_err());
    }

    #[test]
    fn personal_space_rejects_symlinks_and_unrelated_grants() {
        let api = ApiClient::new("http://127.0.0.1:1", &"13".repeat(32)).unwrap();
        let home = api.personal_home().unwrap();
        fs::create_dir_all(&home).unwrap();
        let other = tempfile::Builder::new().prefix("prior").tempdir().unwrap();
        let space_link = home.join("space");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(other.path(), &space_link).unwrap();
        }
        #[cfg(windows)]
        {
            let link_s = space_link.to_string_lossy();
            let target_s = other.path().to_string_lossy();
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    link_s.strip_prefix(r"\\?\").unwrap_or(&link_s),
                    target_s.strip_prefix(r"\\?\").unwrap_or(&target_s),
                ])
                .status()
                .unwrap();
            assert!(status.success(), "mklink /J failed");
        }
        assert!(api.ensure_personal().is_err());
        #[cfg(unix)]
        fs::remove_file(&space_link).unwrap();
        #[cfg(windows)]
        fs::remove_dir(&space_link).unwrap();
        let path = api.binding_path(FolderSpace::PERSONAL_ID);
        let old = Binding::new(other.path()).unwrap();
        save(&path, &old).unwrap();
        assert!(api.ensure_personal().is_err());
        assert!(!home.join("space").exists());
        assert_eq!(
            serde_json::from_slice::<Binding>(&fs::read(path).unwrap())
                .unwrap()
                .token,
            old.token
        );
    }

    #[tokio::test]
    async fn first_sync_provisions_personal_and_sends_only_metadata() {
        let events = Events::default();
        let id = FolderSpace::PERSONAL_ID;
        let app = Router::new()
            .route("/api/spaces/personal", put(||async{Json(json!({"id":FolderSpace::PERSONAL_ID,"managed":false,"name":"My Space","path":""}))}))
            .route(&format!("/api/spaces/{id}/local"), post(|State(events): State<Events>, Json(body): Json<Value>| async move {
                let mut all = events.lock().unwrap();
                let denied = all.is_empty() && body["action"]=="check";
                all.push(body);
                if denied {
                    (axum::http::StatusCode::FORBIDDEN,Json(json!({"code":"local_link_forbidden","error":"No grant"})))
                } else {
                    (axum::http::StatusCode::OK,Json(json!({})))
                }
            })).with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = ApiClient::new(
            format!("http://{}", listener.local_addr().unwrap()),
            &"14".repeat(32),
        )
        .unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let space = api.ensure_personal().unwrap();
        fs::write(Path::new(&space.path).join("draft.md"), "LOCAL_BYTES").unwrap();
        api.sync_local(id).await.unwrap();
        assert!(!api.binding(id).unwrap().pending_link);
        api.refresh_local(id);
        api.sync_local(id).await.unwrap();
        let all = events.lock().unwrap();
        assert_eq!(
            all.iter()
                .map(|e| e["action"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["check", "link", "check", "sync"]
        );
        assert_eq!(all[1]["entries"][0]["path"], "draft.md");
        let body = json!(*all).to_string();
        assert!(!body.contains("LOCAL_BYTES") && !body.contains(&space.path));
        server.abort();
    }

    #[tokio::test]
    async fn only_metadata_crosses_the_link_even_for_a_large_movie() {
        let folder = tempfile::Builder::new()
            .prefix("space-test")
            .tempdir()
            .unwrap();
        let root = folder.path().join("Project");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("Draft.txt"), "NEVER_SHARE_THIS").unwrap();
        fs::write(root.join(".env"), "NEVER_SHARE_THIS").unwrap();
        fs::File::create(root.join("Interview.mov"))
            .unwrap()
            .set_len(10_u64 << 30)
            .unwrap();
        let events = Events::default();
        let app = Router::new()
            .route("/api/spaces/s/local", post(record))
            .route("/api/spaces/s/files/messages", post(record))
            .route(
                "/api/spaces/s/local-jobs",
                post(|| async { Json(json!({"job":null})) }),
            )
            .with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let owner = ApiClient::new(&url, &"11".repeat(32)).unwrap();
        let guest = ApiClient::new(&url, &"22".repeat(32)).unwrap();
        owner.link_local_space("s", &root).await.unwrap();
        let link = events.lock().unwrap()[0].clone();
        let bytes = serde_json::to_vec(&link).unwrap().len();
        eprintln!("Link request JSON for a 10 GiB video and a text file: {bytes} bytes");
        assert!(bytes < 1024);
        assert_eq!(link["entries"].as_array().unwrap().len(), 2);
        assert_eq!(link["entries"][1]["size"], 10_u64 << 30);
        assert!(owner.space_tree("s").await.unwrap().entries[0].local_available);
        assert!(guest.space_tree("s").await.is_err());
        let path = "Draft.txt";
        assert!(guest.local_space_path("s", path).is_err());
        assert!(owner.local_space_path("s", "../Draft.txt").is_err());
        let file = owner.space_read_file("s", path).await.unwrap().file;
        assert_eq!(file.content.as_deref(), Some("NEVER_SHARE_THIS"));
        owner
            .space_write_file(
                "s",
                path,
                "NEVER_SHARE_THIS_CHANGED".into(),
                file.modified_at.clone(),
            )
            .await
            .unwrap();
        assert!(
            owner
                .space_write_file("s", path, "bad".into(), file.modified_at)
                .await
                .is_err()
        );
        owner
            .rename_local_entry("s", path, "Final.txt")
            .await
            .unwrap();
        owner
            .space_new_file("s", "", "Theme.song", NewFileKind::Song)
            .await
            .unwrap();
        owner
            .space_new_file("s", "", "Design.canvas", NewFileKind::Canvas)
            .await
            .unwrap();
        owner
            .space_new_file("s", "", "Cut.rdvideo", NewFileKind::Video)
            .await
            .unwrap();
        assert!(owner.space_canvas("s", "Design.canvas").await.is_ok());
        owner.sync_local("s").await.unwrap();
        owner
            .space_file_message(
                "s",
                FileMessageRequest {
                    path: path.into(),
                    message: "hello".into(),
                    parent_id: None,
                },
                "sync-test-1",
            )
            .await
            .unwrap();
        owner.unlink_local_space("s").await.unwrap();
        assert!(owner.local_space_path("s", "Final.txt").is_err());
        assert!(root.join("Final.txt").exists());
        let all = events.lock().unwrap();
        let body = json!(*all).to_string();
        assert!(
            !body.contains("NEVER_SHARE_THIS")
                && !body.contains(".env")
                && !body.contains(root.to_str().unwrap())
        );
        let last = all.iter().rev().find(|e| e["action"] == "sync").unwrap();
        let final_file = last["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["path"] == "Final.txt")
            .unwrap();
        assert_eq!(final_file["id"], link["entries"][0]["id"]);
        server.abort();
    }
    #[tokio::test]
    async fn failed_disconnect_blocks_work_and_retries_before_relink() {
        use axum::http::StatusCode;
        async fn flaky(
            State(events): State<Events>,
            Json(req): Json<Value>,
        ) -> Result<Json<Value>, StatusCode> {
            let mut events = events.lock().unwrap();
            events.push(req["action"].clone());
            if events.len() == 2 {
                return Err(StatusCode::SERVICE_UNAVAILABLE);
            }
            Ok(Json(json!({"ok":true})))
        }
        let events = Events::default();
        let app = Router::new()
            .route("/api/spaces/s/local", post(flaky))
            .with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = tempfile::Builder::new()
            .prefix("access-test")
            .tempdir()
            .unwrap();
        let api = ApiClient::new(&url, &"25".repeat(32)).unwrap();
        api.link_local_space("s", root.path()).await.unwrap();
        let running = api.cancellation("s");
        assert!(api.unlink_local_space("s").await.is_err());
        assert!(running.load(std::sync::atomic::Ordering::Acquire));
        assert!(api.local_space_root("s").is_err());
        assert!(api.binding("s").unwrap().pending_revocation);
        api.link_local_space("s", root.path()).await.unwrap();
        assert_eq!(
            json!(*events.lock().unwrap()),
            json!(["link", "unlink", "unlink", "link"])
        );
        assert!(api.local_space_root("s").is_ok());
        server.abort();
    }
    #[tokio::test]
    async fn text_read_uses_link_without_an_extra_prompt_and_stops_on_disconnect() {
        let root = tempfile::Builder::new()
            .prefix("access-test")
            .tempdir()
            .unwrap();
        fs::write(root.path().join("brief.md"), "linked brief").unwrap();
        let events = Events::default();
        async fn jobs(State(events): State<Events>, Json(req): Json<Value>) -> Json<Value> {
            let mut all = events.lock().unwrap();
            let mut job = Value::Null;
            if req["action"] == "claim" && all.last().is_some_and(|e| e["action"] == "link") {
                let file = &all[0]["entries"][0];
                job = json!({"kind":"read","id":"job","leaseId":"lease","path":file["path"],"localId":file["id"],"size":file["size"],"modifiedAt":file["modifiedAt"]});
            }
            all.push(req);
            Json(json!({"job":job}))
        }
        let app = Router::new()
            .route("/api/spaces/s/local", post(record))
            .route("/api/spaces/s/local-jobs", post(jobs))
            .with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let api = ApiClient::new(&url, &"19".repeat(32)).unwrap();
        api.link_local_space("s", root.path()).await.unwrap();
        let token = api.binding("s").unwrap().token;
        api.poll_local_jobs("s", &token).await.unwrap();
        let old = api.cancellation("s");
        api.unlink_local_space("s").await.unwrap();
        assert!(old.load(std::sync::atomic::Ordering::Acquire));
        assert!(api.poll_local_jobs("s", &token).await.is_err());
        let events = events.lock().unwrap();
        let receipts: Vec<_> = events
            .iter()
            .filter(|e| e["action"] == "complete")
            .collect();
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0]["result"], "text:linked brief");
        assert_eq!(events.last().unwrap()["action"], "unlink");
        server.abort();
    }
    #[tokio::test]
    async fn desktop_text_jobs_create_exclusively_and_check_revisions() {
        async fn jobs(State(events): State<Events>, Json(req): Json<Value>) -> Json<Value> {
            let mut all = events.lock().unwrap();
            if req["action"] == "renew" {
                assert_eq!(req["leaseId"], "lease");
                all.push(req);
                return Json(json!({"ok":true}));
            }
            let mut job = Value::Null;
            if req["action"] == "claim" {
                let n = all.iter().filter(|r| r["action"] == "claim").count();
                if n < 5 {
                    let revision = all.iter().find(|r| r["action"] == "link").unwrap()["entries"]
                        [0]["modifiedAt"]
                        .clone();
                    let revision = if n == 4 {
                        all.iter()
                            .find(|r| r["action"] == "complete" && r["result"] == "new.md")
                            .unwrap()["entry"]["modifiedAt"]
                            .as_str()
                            .unwrap()
                            .to_owned()
                    } else {
                        revision.as_str().unwrap().to_owned()
                    };
                    let write = match n {
                        0 | 1 => json!({"content":format!("exclusive-{n}")}),
                        _ => json!({"content":format!("updated-{n}"),"revision":revision}),
                    };
                    // A plain text file accepts a matching revision. Markdown requires a section edit.
                    let path = if n < 2 || n == 4 {
                        "new.md"
                    } else {
                        "existing.txt"
                    };
                    job = json!({"kind":"create","id":uuid::Uuid::new_v4(),"leaseId":"lease","path":path,"localId":"write:test","size":0,"modifiedAt":"","write":write});
                }
            }
            all.push(req);
            Json(json!({"job":job}))
        }
        let events = Events::default();
        let app = Router::new()
            .route("/api/spaces/s/local", post(record))
            .route("/api/spaces/s/local-jobs", post(jobs))
            .with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = tempfile::Builder::new()
            .prefix("text-jobs")
            .tempdir()
            .unwrap();
        fs::write(root.path().join("existing.txt"), "before").unwrap();
        let api = ApiClient::new(&url, &"32".repeat(32)).unwrap();
        api.link_local_space("s", root.path()).await.unwrap();
        api.poll_local_jobs("s", &api.binding("s").unwrap().token)
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join("new.md")).unwrap(),
            "exclusive-0"
        );
        assert_eq!(
            fs::read_to_string(root.path().join("existing.txt")).unwrap(),
            "updated-2"
        );
        let all = events.lock().unwrap();
        let done: Vec<_> = all
            .iter()
            .filter(|r| r["action"] == "complete")
            .map(|r| r["result"].as_str().unwrap())
            .collect();
        assert_eq!(
            done,
            ["new.md", "failed", "existing.txt", "failed", "failed"]
        );
        assert!(!json!(*all).to_string().contains("updated-"));
        server.abort();
    }

    #[tokio::test]
    async fn creates_local_project_and_reports_only_its_relative_path() {
        async fn jobs(State(events): State<Events>, Json(req): Json<Value>) -> Json<Value> {
            let mut all = events.lock().unwrap();
            if req["action"] == "renew" {
                assert_eq!(req["leaseId"], "lease");
                all.push(req);
                return Json(json!({"ok":true}));
            }
            let mut job = Value::Null;
            if req["action"] == "claim"
                && req["supportsCreate"] == true
                && !all.iter().any(|e| e["action"] == "claim")
            {
                job = json!({"kind":"create","id":uuid::Uuid::new_v4().to_string(),"leaseId":"lease","path":"Film.rdvideo","localId":"video","size":0,"modifiedAt":""});
            }
            all.push(req);
            Json(json!({"job":job}))
        }
        let events = Events::default();
        let app = Router::new()
            .route("/api/spaces/s/local", post(record))
            .route("/api/spaces/s/local-jobs", post(jobs))
            .with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = tempfile::Builder::new()
            .prefix("project-test")
            .tempdir()
            .unwrap();
        let api = ApiClient::new(&url, &"24".repeat(32)).unwrap();
        api.link_local_space("s", root.path()).await.unwrap();
        api.poll_local_jobs("s", &api.binding("s").unwrap().token)
            .await
            .unwrap();
        let bytes = fs::read(root.path().join("Film.rdvideo")).unwrap();
        serde_json::from_slice::<rushdino_video::Project>(&bytes).unwrap();
        let all = events.lock().unwrap();
        assert!(
            !all.iter().any(|e| e["action"] == "sync"),
            "create completion should use inline entry instead of full-tree sync"
        );
        let done = all.iter().find(|e| e["action"] == "complete").unwrap();
        assert_eq!(done["result"], "Film.rdvideo");
        assert_eq!(done["entry"]["path"], "Film.rdvideo");
        assert_eq!(done["entry"]["kind"], "video");
        assert_eq!(done["entry"]["size"], bytes.len() as u64);
        assert!(done["entry"]["id"].as_str().is_some());
        assert!(done["entry"]["modifiedAt"].as_str().is_some());
        assert!(done["entry"].get("childCount").is_none());
        assert!(
            !json!(*all)
                .to_string()
                .contains(root.path().to_str().unwrap())
        );
        server.abort();
    }

    #[tokio::test]
    async fn relink_personal_space_rebinds_and_sends_catalog() {
        let events = Events::default();
        let id = FolderSpace::PERSONAL_ID;
        let app = Router::new()
            .route(
                "/api/spaces/personal",
                put(|| async {
                    Json(json!({"id":FolderSpace::PERSONAL_ID,"managed":false,"name":"My Space","path":""}))
                }),
            )
            .route(
                &format!("/api/spaces/{id}/local"),
                post(|State(events): State<Events>, Json(body): Json<Value>| async move {
                    events.lock().unwrap().push(body);
                    Json(json!({"ok":true}))
                }),
            )
            .with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = ApiClient::new(
            format!("http://{}", listener.local_addr().unwrap()),
            &"41".repeat(32),
        )
        .unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let first = api.ensure_personal().unwrap();
        let old_token = api.binding(id).unwrap().token;
        fs::write(Path::new(&first.path).join("relinked.md"), "ok").unwrap();
        let relinked = api.relink_personal_space().await.unwrap();
        assert_eq!(relinked.path, first.path);
        let new_binding = api.binding(id).unwrap();
        assert_ne!(new_binding.token, old_token);
        assert!(!new_binding.pending_link);
        let all = events.lock().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0]["action"], "relink");
        assert_eq!(all[0]["token"], new_binding.token);
        assert_eq!(all[0]["entries"][0]["path"], "relinked.md");
        server.abort();
    }

    #[tokio::test]
    async fn sync_local_auto_links_on_403_and_explains_409() {
        use axum::http::StatusCode;
        let events = Events::default();
        let id = FolderSpace::PERSONAL_ID;
        let mode = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let app = Router::new()
            .route(
                "/api/spaces/personal",
                put(|| async {
                    Json(json!({"id":FolderSpace::PERSONAL_ID,"managed":false,"name":"My Space","path":""}))
                }),
            )
            .route(
                &format!("/api/spaces/{id}/local"),
                post({
                    let mode = mode.clone();
                    move |State(events): State<Events>, Json(body): Json<Value>| {
                        let mode = mode.clone();
                        async move {
                            events.lock().unwrap().push(body.clone());
                            match (mode.load(std::sync::atomic::Ordering::SeqCst), body["action"].as_str()) {
                                (_, Some("check")) => (
                                    StatusCode::FORBIDDEN,
                                    Json(json!({"code":"local_link_forbidden","error":"No grant"})),
                                ),
                                (0, Some("link")) => (StatusCode::OK, Json(json!({"ok":true}))),
                                (1, Some("link")) => (
                                    StatusCode::CONFLICT,
                                    Json(json!({"error":"already linked"})),
                                ),
                                _ => (StatusCode::OK, Json(json!({"ok":true}))),
                            }
                        }
                    }
                }),
            )
            .with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = ApiClient::new(
            format!("http://{}", listener.local_addr().unwrap()),
            &"42".repeat(32),
        )
        .unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let _ = api.ensure_personal().unwrap();
        let mut b = api.binding(id).unwrap();
        b.pending_link = false;
        save(&api.binding_path(id), &b).unwrap();
        api.sync_local(id).await.unwrap();
        assert_eq!(
            events
                .lock()
                .unwrap()
                .iter()
                .map(|e| e["action"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["check", "link"]
        );
        mode.store(1, std::sync::atomic::Ordering::SeqCst);
        api.refresh_local(id);
        let err = api.sync_local(id).await.unwrap_err();
        assert_eq!(err.status_code, Some(409));
        assert!(err.message.contains("Relink"));
        assert!(matches!(
            api.local_sync_status(id),
            SyncStatus::NeedsRelink { .. }
        ));
        server.abort();
    }

    #[tokio::test]
    async fn space_open_file_retries_once_after_404_with_fresh_sync() {
        use axum::http::StatusCode;
        let events = Events::default();
        let open_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let app = Router::new()
            .route("/api/spaces/s/local", post(record))
            .route(
                "/api/spaces/s/files/open",
                post({
                    let open_calls = open_calls.clone();
                    move |State(events): State<Events>, Json(body): Json<Value>| {
                        let open_calls = open_calls.clone();
                        async move {
                            events.lock().unwrap().push(json!({"action":"open","body":body}));
                            let call = open_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            if call == 0 {
                                (StatusCode::NOT_FOUND, Json(json!({"error":"not in catalog"})))
                            } else {
                                (
                                    StatusCode::OK,
                                    Json(json!({
                                        "file":{"id":"f1","spaceId":"s","path":"ext.md","kind":"doc","conversationId":"c1"}
                                    })),
                                )
                            }
                        }
                    }
                }),
            )
            .with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = ApiClient::new(
            format!("http://{}", listener.local_addr().unwrap()),
            &"43".repeat(32),
        )
        .unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = tempfile::Builder::new()
            .prefix("open-retry")
            .tempdir()
            .unwrap();
        api.link_local_space("s", root.path()).await.unwrap();
        // Prime the 15s scanned cache before the external file appears.
        api.sync_local("s").await.unwrap();
        fs::write(root.path().join("ext.md"), "new external file").unwrap();
        let detail = api.space_open_file("s", "ext.md").await.unwrap();
        assert_eq!(detail.file.path, "ext.md");
        assert_eq!(open_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        let syncs = events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e["action"] == "sync")
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(syncs.len(), 2);
        assert_eq!(syncs[1]["entries"][0]["path"], "ext.md");
        server.abort();
    }

    #[tokio::test]
    async fn space_write_file_force_preserves_stable_alias() {
        let root = tempfile::Builder::new()
            .prefix("force-write")
            .tempdir()
            .unwrap();
        let root_path = root.path().canonicalize().unwrap();
        let url = "http://127.0.0.1:1";
        let api = ApiClient::new(url, &"44".repeat(32)).unwrap();
        let b = Binding::new(&root_path).unwrap();
        save(&api.binding_path("s"), &b).unwrap();
        let path = "note.md";
        fs::write(root_path.join(path), "v1").unwrap();
        let id_before = api
            .stable_id("s", &disk::identity(&root_path, path).unwrap())
            .unwrap();
        api.space_write_file_force("s", path, "v2".into())
            .await
            .unwrap();
        let id_after = api
            .stable_id("s", &disk::identity(&root_path, path).unwrap())
            .unwrap();
        assert_eq!(id_before, id_after);
        assert_eq!(fs::read_to_string(root_path.join(path)).unwrap(), "v2");
    }

    #[test]
    fn aliases_prune_dead_keys_and_resolve_inode_reuse_collisions() {
        let root = tempfile::Builder::new()
            .prefix("alias-dedup")
            .tempdir()
            .unwrap();
        let root_path = root.path().canonicalize().unwrap();
        fs::write(root_path.join("a.md"), "alpha").unwrap();
        fs::write(root_path.join("b.md"), "beta").unwrap();
        let b = Binding::new(&root_path).unwrap();
        let id_a = disk::identity(&root_path, "a.md").unwrap();
        let id_b = disk::identity(&root_path, "b.md").unwrap();
        let mut seeded = HashMap::new();
        // Simulate inode reuse: a.md's alias collides with b.md's live raw ID, plus a dead key.
        seeded.insert(id_a.clone(), id_b.clone());
        seeded.insert(
            "00000000-0000-4000-8000-00000000dead".to_owned(),
            "00000000-0000-4000-8000-00000000beef".to_owned(),
        );
        save(&b.aliases_path(), &seeded).unwrap();
        let entries = b.entries().unwrap();
        let ids: HashSet<_> = entries
            .iter()
            .map(|e| e["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(ids.len(), 2, "scanned IDs must be unique: {entries:?}");
        assert!(
            b.aliases().unwrap().is_empty(),
            "stale/dead aliases should be pruned"
        );
    }

    #[tokio::test]
    async fn send_catalog_splits_entries_into_numbered_chunks() {
        let events = Events::default();
        let app = Router::new()
            .route("/api/spaces/s/local", post(record))
            .with_state(events.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = ApiClient::new(
            format!("http://{}", listener.local_addr().unwrap()),
            &"45".repeat(32),
        )
        .unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = tempfile::Builder::new()
            .prefix("chunked-sync")
            .tempdir()
            .unwrap();
        let b = Binding::new(root.path()).unwrap();
        let total = SYNC_CHUNK_MAX_ENTRIES * 2 + 7;
        let entries: Vec<Value> = (0..total)
            .map(|i| {
                json!({
                    "id": uuid::Uuid::new_v4().to_string(),
                    "path": format!("f{i}.txt"),
                    "kind": "text",
                    "size": 1,
                    "modifiedAt": "2026-12-22T00:00:00Z"
                })
            })
            .collect();
        api.send_catalog_with_entries("s", &b, "sync", entries)
            .await
            .unwrap();
        let all = events.lock().unwrap();
        assert_eq!(all.len(), 3);
        let sync_id = all[0]["syncId"].as_str().unwrap();
        for (idx, req) in all.iter().enumerate() {
            assert_eq!(req["syncId"], sync_id);
            assert_eq!(req["chunkIndex"], idx as u32);
            assert_eq!(req["chunkTotal"], 3);
            assert_eq!(req["truncated"], false);
        }
        assert_eq!(
            all[0]["entries"].as_array().unwrap().len(),
            SYNC_CHUNK_MAX_ENTRIES
        );
        assert_eq!(
            all[1]["entries"].as_array().unwrap().len(),
            SYNC_CHUNK_MAX_ENTRIES
        );
        assert_eq!(all[2]["entries"].as_array().unwrap().len(), 7);
        server.abort();
    }

    #[tokio::test]
    async fn disk_inner_maps_not_found_to_404() {
        let root = tempfile::Builder::new().prefix("nf-404").tempdir().unwrap();
        let api = ApiClient::new("http://127.0.0.1:1", &"46".repeat(32)).unwrap();
        let b = Binding::new(root.path()).unwrap();
        save(&api.binding_path("s"), &b).unwrap();
        let err = api.space_read_file("s", "missing.svg").await.unwrap_err();
        assert_eq!(err.status_code, Some(404));
        assert_eq!(err.code.as_deref(), Some("not_found"));
    }

    #[tokio::test]
    async fn relink_personal_space_rolls_back_on_409_and_cleans_old_aliases() {
        use axum::http::StatusCode;
        let id = FolderSpace::PERSONAL_ID;
        let reject = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let app = Router::new()
            .route(
                "/api/spaces/personal",
                put(|| async {
                    Json(json!({"id":FolderSpace::PERSONAL_ID,"managed":false,"name":"My Space","path":""}))
                }),
            )
            .route(
                &format!("/api/spaces/{id}/local"),
                post({
                    let reject = reject.clone();
                    move || {
                        let reject = reject.clone();
                        async move {
                            if reject.load(std::sync::atomic::Ordering::SeqCst) {
                                (StatusCode::CONFLICT, Json(json!({"error":"nope"})))
                            } else {
                                (StatusCode::OK, Json(json!({"ok":true,"buffered":false})))
                            }
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = ApiClient::new(
            format!("http://{}", listener.local_addr().unwrap()),
            &"47".repeat(32),
        )
        .unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let _ = api.ensure_personal().unwrap();
        let old = api.binding(id).unwrap();
        let fake_old_aliases = directory().join(format!(
            "aliases-{}-{}.json",
            old.device,
            old.inode + 999_999
        ));
        let mut stale = old.clone();
        stale.inode += 999_999;
        save(&fake_old_aliases, &json!({"a":"b"})).unwrap();
        save(&api.binding_path(id), &stale).unwrap();
        assert!(api.relink_personal_space().await.is_err());
        assert_eq!(api.binding(id).unwrap().token, stale.token);
        assert!(matches!(
            api.local_sync_status(id),
            SyncStatus::NeedsRelink { .. }
        ));
        reject.store(false, std::sync::atomic::Ordering::SeqCst);
        api.relink_personal_space().await.unwrap();
        assert!(!fake_old_aliases.exists());
        assert_eq!(api.local_sync_status(id), SyncStatus::Synced);
        server.abort();
    }

    #[test]
    fn chunk_entries_splits_long_paths_by_byte_budget() {
        let long_path = format!("{}/note.md", "deep".repeat(150));
        let entries: Vec<Value> = (0..1_200)
            .map(|i| {
                json!({
                    "id": format!("00000000-0000-4000-8000-{i:012}"),
                    "path": format!("{i}-{long_path}"),
                    "kind": "doc",
                    "size": 12,
                })
            })
            .collect();
        let chunks = chunk_entries(&entries, SYNC_CHUNK_MAX_BYTES, SYNC_CHUNK_MAX_ENTRIES);
        assert!(chunks.len() > 1, "expected multiple byte-budgeted chunks");
        assert_eq!(chunks.iter().map(Vec::len).sum::<usize>(), entries.len());
        for chunk in chunks {
            let bytes = serde_json::to_vec(&chunk).unwrap().len();
            assert!(
                bytes <= SYNC_CHUNK_MAX_BYTES,
                "chunk exceeded budget: {bytes} > {SYNC_CHUNK_MAX_BYTES}"
            );
        }
    }

    #[test]
    fn auto_reclaim_applies_only_to_loopback_personal_space() {
        let personal = FolderSpace::PERSONAL_ID;
        assert!(should_auto_reclaim_personal(
            personal,
            "http://127.0.0.1:57978",
            true
        ));
        assert!(should_auto_reclaim_personal(
            personal,
            "http://localhost:28847",
            true
        ));
        assert!(!should_auto_reclaim_personal(
            personal,
            "https://dino.example.com:8443",
            true
        ));
        assert!(!should_auto_reclaim_personal(
            "other-space",
            "http://127.0.0.1:57978",
            true
        ));
        assert!(!should_auto_reclaim_personal(
            personal,
            "http://127.0.0.1:57978",
            false
        ));
    }
}
