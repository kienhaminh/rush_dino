//! An owner grant is local to this credential, server and Space. Only the explicitly
//! constructed catalog request (never the binding itself) crosses the network.
use super::{ApiClient, ApiError, local_disk, uploads::UploadTarget};
use crate::models::spaces::TreeEntry;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Serialize, Deserialize, Clone)]
struct Binding {
    root: PathBuf,
    device: u64,
    inode: u64,
    token: String,
    #[serde(default)]
    pending_revocation: bool,
}
fn error(e: impl ToString) -> ApiError {
    ApiError::new(e.to_string(), None, None)
}
pub(super) fn local(path: &str) -> bool {
    path == "@local" || path.starts_with("@local/")
}

#[cfg(not(test))]
pub(super) fn directory() -> PathBuf {
    super::profiles::servers_file_path().with_file_name("local-spaces")
}
#[cfg(test)]
pub(super) fn directory() -> PathBuf {
    static BASE: LazyLock<tempfile::TempDir> = LazyLock::new(|| tempfile::tempdir().unwrap());
    BASE.path().join("links")
}

pub(super) fn save(path: &Path, data: &impl Serialize) -> Result<(), ApiError> {
    let dir = directory();
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(error)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(error)?;
    serde_json::to_writer(tmp.as_file_mut(), data).map_err(error)?;
    tmp.as_file().sync_all().map_err(error)?;
    tmp.persist(path).map_err(error)?;
    Ok(())
}

impl Binding {
    fn new(root: &Path) -> Result<Self, ApiError> {
        if !root.is_absolute() || root.is_symlink() {
            return Err(error("Choose a project folder on this computer"));
        }
        let root = root.canonicalize().map_err(error)?;
        let meta = root.metadata().map_err(error)?;
        let home = dirs::home_dir().ok_or_else(|| error("Missing home directory"))?;
        let private = std::env::var_os("RUSHDINO_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".rushdino"));
        if !meta.is_dir()
            || home.starts_with(&root)
            || root.starts_with(home.join("Library"))
            || [private, directory()]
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
            device: meta.dev(),
            inode: meta.ino(),
            pending_revocation: false,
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
            || meta.dev() != self.device
            || meta.ino() != self.inode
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
        let mut entries = local_disk::scan(&self.verify()?).map_err(error)?;
        let aliases = self.aliases()?;
        for entry in &mut entries {
            if let Some(id) = entry["id"].as_str().and_then(|key| aliases.get(key)) {
                entry["id"] = json!(id);
            }
        }
        self.verify()?;
        Ok(entries)
    }
}

#[derive(Default)]
struct LinkState {
    rendering: Mutex<std::sync::Weak<std::sync::atomic::AtomicBool>>,
    cancel: Mutex<Arc<std::sync::atomic::AtomicBool>>,
    sync: Arc<AsyncMutex<()>>,
    disk: Arc<AsyncMutex<()>>,
    poll: Arc<AsyncMutex<Option<std::time::Instant>>>,
    scanned: Mutex<Option<std::time::Instant>>,
    generation: std::sync::atomic::AtomicU64,
    sent: Mutex<Option<([u8; 32], std::time::Instant)>>,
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
    pub(super) fn stable_id(&self, space: &str, id: &str) -> Result<String, ApiError> {
        Ok(self
            .binding(space)?
            .aliases()?
            .remove(id)
            .unwrap_or_else(|| id.to_string()))
    }
    pub(super) fn cancellation(&self, id: &str) -> Arc<std::sync::atomic::AtomicBool> {
        self.gate(id)
            .cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub(super) fn track_render(&self, id: &str, stop: &Arc<std::sync::atomic::AtomicBool>) {
        *self
            .gate(id)
            .rendering
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(stop);
    }
    fn stop_local_work(&self, id: &str) {
        let gate = self.gate(id);
        let mut cancel = gate.cancel.lock().unwrap_or_else(|e| e.into_inner());
        cancel.store(true, std::sync::atomic::Ordering::Release);
        *cancel = Arc::default();
        if let Some(render) = gate
            .rendering
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .upgrade()
        {
            render.store(true, std::sync::atomic::Ordering::Release);
        }
    }
    pub(super) fn local_access(&self, id: &str, token: &str) -> bool {
        self.binding(id)
            .is_ok_and(|b| token == b.token && b.verify().is_ok())
    }
    pub(super) fn forget_local_space(&self, id: &str) {
        self.stop_local_work(id);
        let _ = fs::remove_file(self.binding_path(id));
        GATES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.local_scope(id));
    }
    pub(crate) fn refresh_local(&self, id: &str) {
        *self
            .gate(id)
            .scanned
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }
    // Pre-hybrid Spaces could contain a real server directory named @local.
    // Only route writes there after explicitly observing that legacy root.
    pub(super) async fn desktop_target(&self, id: &str, path: &str) -> Result<bool, ApiError> {
        if !local(path) {
            return Ok(false);
        }
        if self.has_link(id) {
            return Ok(true);
        }
        let tree: crate::models::spaces::SpaceTree = self
            .get(&format!("/api/spaces/{}/tree", Self::path_segment(id)))
            .await?;
        if tree
            .entries
            .iter()
            .any(|e| e.path == "@local" && e.device_name.is_none())
        {
            return Ok(false);
        }
        Err(error("Open this file on its linked computer"))
    }
    pub(crate) fn has_link(&self, id: &str) -> bool {
        self.binding_path(id).exists()
    }
    fn binding_path(&self, id: &str) -> PathBuf {
        directory().join(self.local_scope(id))
    }
    fn binding(&self, id: &str) -> Result<Binding, ApiError> {
        let data = fs::read(self.binding_path(id))
            .map_err(|_| error("Open this file on its linked computer"))?;
        serde_json::from_slice(&data).map_err(error)
    }
    pub(super) fn local_space_root(&self, id: &str) -> Result<PathBuf, ApiError> {
        self.binding(id)?.verify()
    }
    pub(super) async fn verified_local_root(&self, id: &str) -> Result<PathBuf, ApiError> {
        let _guard = self.gate(id).sync.clone().lock_owned().await;
        let binding = self.binding(id)?;
        binding.verify()?;
        self.send_catalog(id, &binding, "check").await?;
        let current = self.binding(id)?;
        if current.token != binding.token {
            return Err(error("The linked folder changed. Try again."));
        }
        binding.verify()?;
        current.verify()
    }
    pub fn local_space_path(&self, id: &str, path: &str) -> Result<PathBuf, ApiError> {
        local_disk::resolve(&self.local_space_root(id)?, path).map_err(error)
    }
    async fn send_catalog(&self, id: &str, b: &Binding, action: &str) -> Result<(), ApiError> {
        let entries = if matches!(action, "link" | "sync") {
            let _disk = self.gate(id).disk.clone().lock_owned().await;
            let binding = b.clone();
            tokio::task::spawn_blocking(move || binding.entries())
                .await
                .map_err(error)??
        } else {
            vec![]
        };
        let body = json!({"action":action,"token":b.token,"deviceName":if cfg!(target_os="macos"){"Mac"}else{"Desktop"},"entries":entries});
        use sha2::{Digest, Sha256};
        let gate = self.gate(id);
        let digest: [u8; 32] = Sha256::digest(serde_json::to_vec(&body).map_err(error)?).into();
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
        let _: Value = self
            .post_json(
                &format!("/api/spaces/{}/local", Self::path_segment(id)),
                Some(&body),
            )
            .await?;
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
    pub(super) async fn sync_local(&self, id: &str) -> Result<(), ApiError> {
        let _guard = self.gate(id).sync.clone().lock_owned().await;
        let b = self.binding(id)?;
        if b.pending_revocation {
            return self.finish_unlink(id, &b).await;
        }
        b.verify()?;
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
        self.send_catalog(id, &b, "check").await?;
        self.send_catalog(id, &b, "sync").await?;
        let mut scanned = gate.scanned.lock().unwrap_or_else(|e| e.into_inner());
        if generation == gate.generation.load(std::sync::atomic::Ordering::Acquire) {
            *scanned = Some(std::time::Instant::now());
        }
        drop(scanned);
        self.schedule_checks(id);
        Ok(())
    }
    pub(crate) fn schedule_checks(&self, id: &str) {
        if let Ok(b) = self.binding(id) {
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
                if b.pending_revocation {
                    let _guard = api.gate(&id).sync.clone().lock_owned().await;
                    if api
                        .binding(&id)
                        .is_ok_and(|current| current.pending_revocation && current.token == b.token)
                    {
                        let _ = api.finish_unlink(&id, &b).await;
                    }
                } else {
                    let _ = api.poll_local_jobs(&id, &b.token).await;
                }
            });
        }
    }
    pub(super) async fn disk<T: Send + 'static>(
        &self,
        id: &str,
        modified: bool,
        op: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
    ) -> Result<T, ApiError> {
        let gate = self.gate(id);
        let guard = gate.disk.clone().lock_owned().await;
        let root = self.local_space_root(id)?;
        let output = tokio::task::spawn_blocking(move || op(&root))
            .await
            .map_err(error)?
            .map_err(|message| {
                if message.starts_with("File changed") {
                    ApiError::new(message, Some(409), None)
                } else {
                    error(message)
                }
            })?;
        drop(guard);
        if modified {
            gate.generation
                .fetch_add(1, std::sync::atomic::Ordering::Release);
            self.refresh_local(id);
            let api = self.clone();
            let space = id.to_owned();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let _ = api.sync_local(&space).await;
            });
        }
        Ok(output)
    }
    pub(super) async fn save_local(
        &self,
        id: &str,
        path: &str,
        content: String,
        revision: Option<String>,
    ) -> Result<Value, ApiError> {
        let b = self.binding(id)?;
        let path = path.to_owned();
        self.disk(id, true, move |root| {
            if root != b.root {
                return Err("The linked folder changed".into());
            }
            let mut aliases = b.aliases().map_err(|e| e.message)?;
            let old = local_disk::identity(root, &path)?;
            let entry = local_disk::write(root, &path, &content, revision.as_deref())?;
            let new = local_disk::identity(root, &path)?;
            let stable = aliases.remove(&old).unwrap_or(old);
            aliases.insert(new, stable);
            save(&b.aliases_path(), &aliases).map_err(|e| e.message)?;
            Ok(json!(entry))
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
        self.disk(id, true, move |root| local_disk::rename(root, &path, &to))
            .await
    }
    pub async fn import_local_space(
        &self,
        id: &str,
        folder: &str,
        paths: &[PathBuf],
    ) -> Result<Vec<String>, ApiError> {
        let (folder, paths) = (folder.to_owned(), paths.to_vec());
        self.disk(id, true, move |root| {
            local_disk::import(root, &folder, &paths)
        })
        .await
    }
    /// Explicit single-file copy. Retain the original and its chat on both success and failure.
    pub async fn relocate_space_file(&self, id: &str, path: &str) -> Result<String, ApiError> {
        self.local_space_root(id)?;
        let stage = tempfile::tempdir().map_err(error)?;
        let leaf = Path::new(path)
            .file_name()
            .ok_or_else(|| error("Select a file"))?;
        let file = stage.path().join(leaf);
        let paths = if local(path) {
            let dest = file.clone();
            let src = path.to_string();
            self.disk(id, false, move |root| local_disk::export(root, &src, &dest))
                .await?;
            self.upload(
                UploadTarget::Space {
                    id: id.into(),
                    parent: String::new(),
                },
                vec![file],
            )
            .await?
        } else {
            let route = format!(
                "/api/spaces/{}/download?path={}",
                Self::path_segment(id),
                Self::path_segment(path)
            );
            self.download_to_file(&route, &file, Duration::from_secs(600), &|_| {})
                .await?;
            self.import_local_space(id, "@local", &[file]).await?
        };
        paths
            .into_iter()
            .next()
            .ok_or_else(|| error("No file was copied"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::spaces::{FileMessageRequest, NewFileKind};
    use axum::{
        Json, Router,
        extract::State,
        routing::{get, post},
    };

    type Events = Arc<Mutex<Vec<Value>>>;
    async fn record(State(events): State<Events>, Json(request): Json<Value>) -> Json<Value> {
        events.lock().unwrap().push(request);
        Json(json!({"ok":true}))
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
        let app=Router::new().route("/api/spaces/s/local",post(record))
            .route("/api/spaces/s/files/messages",post(record))
            .route("/api/spaces/s/local-jobs",post(||async{Json(json!({"job":null}))}))
            .route("/api/spaces/s/tree",get(||async{Json(json!({"entries":[{"path":"@local","kind":"folder","deviceName":"Mac","localAvailable":true}]}))}))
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
        assert!(!guest.space_tree("s").await.unwrap().entries[0].local_available);
        let path = "@local/Draft.txt";
        assert!(guest.local_space_path("s", path).is_err());
        assert!(owner.local_space_path("s", "@local/../Draft.txt").is_err());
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
            .rename_local_entry("s", path, "@local/Final.txt")
            .await
            .unwrap();
        owner
            .space_new_file("s", "@local", "Theme.song", NewFileKind::Song)
            .await
            .unwrap();
        owner
            .space_new_file("s", "@local", "Design.canvas", NewFileKind::Canvas)
            .await
            .unwrap();
        owner
            .space_new_file("s", "@local", "Cut.rdvideo", NewFileKind::Video)
            .await
            .unwrap();
        assert!(
            owner
                .space_canvas("s", "@local/Design.canvas")
                .await
                .is_ok()
        );
        owner.sync_local("s").await.unwrap();
        owner
            .space_file_message(
                "s",
                FileMessageRequest {
                    path: path.into(),
                    message: "hello".into(),
                    selection: Some("NEVER_SHARE_THIS".into()),
                },
                None,
            )
            .await
            .unwrap();
        owner.unlink_local_space("s").await.unwrap();
        assert!(owner.local_space_path("s", "@local/Final.txt").is_err());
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
            .find(|e| e["path"] == "@local/Final.txt")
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
    async fn creates_local_project_and_reports_only_its_relative_path() {
        async fn jobs(State(events): State<Events>, Json(req): Json<Value>) -> Json<Value> {
            let mut all = events.lock().unwrap();
            let mut job = Value::Null;
            if req["action"] == "claim"
                && req["supportsCreate"] == true
                && !all.iter().any(|e| e["action"] == "claim")
            {
                job = json!({"kind":"create","id":uuid::Uuid::new_v4().to_string(),"leaseId":"lease","path":"@local/Film.rdvideo","localId":"video","size":0,"modifiedAt":""});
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
        tokio::time::timeout(Duration::from_secs(5), async {
            while !events
                .lock()
                .unwrap()
                .iter()
                .any(|e| e["action"] == "sync" && e["entries"][0]["path"] == "@local/Film.rdvideo")
            {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        let all = events.lock().unwrap();
        let done = all.iter().find(|e| e["action"] == "complete").unwrap();
        assert_eq!(done["result"], "@local/Film.rdvideo");
        assert!(
            !json!(*all)
                .to_string()
                .contains(root.path().to_str().unwrap())
        );
        server.abort();
    }
}
