//! Pure-local Space (`~/.rushdino/space`): direct folder access, atomic writes, and OS watching.

use super::{disk, page_data, versions};
use crate::client::{ApiClient, ApiError};
use crate::models::spaces::{
    FileKind, FolderSpace, SavedBy, SpaceTree, TreeEntry, canonical_space_id,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};
use tokio::sync::Mutex as AsyncMutex;

/// Renames or moves an entry together with its versions and sidecar page data.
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

/// Moves an entry to the Space trash along with its versions and sidecar page data.
pub(in crate::client) fn trash_entry(root: &Path, path: &str) -> Result<(), String> {
    disk::trash(root, path)?;
    versions::deleted(root, path);
    page_data::deleted(root, path);
    Ok(())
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

static DISK_LOCKS: LazyLock<Mutex<HashMap<String, Arc<AsyncMutex<()>>>>> =
    LazyLock::new(Default::default);

impl ApiClient {
    fn disk_lock(&self, id: &str) -> Arc<AsyncMutex<()>> {
        DISK_LOCKS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(self.local_scope(canonical_space_id(id)))
            .or_default()
            .clone()
    }

    pub(crate) fn stop_local_work(&self, id: &str) {
        self.local_coordinator().stop(canonical_space_id(id));
    }

    #[cfg(not(test))]
    fn personal_home(&self) -> Result<PathBuf, ApiError> {
        crate::client::backend::local_home().ok_or_else(|| error("Missing RushDino home"))
    }

    #[cfg(test)]
    fn personal_home(&self) -> Result<PathBuf, ApiError> {
        Ok(directory().join(self.local_scope("test-home")))
    }

    fn ensure_root(&self) -> Result<PathBuf, ApiError> {
        let home = self.personal_home()?;
        if !home.is_absolute() || home.is_symlink() {
            return Err(error("Space requires a real RushDino home directory"));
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
            return Err(error("Space must be a real directory"));
        }
        Ok(root)
    }

    fn ensure_space(&self) -> Result<FolderSpace, ApiError> {
        let id = FolderSpace::PERSONAL_ID;
        let root = self.ensure_root()?;
        self.local_coordinator().watch_root(id, root.clone());
        Ok(FolderSpace {
            id: id.into(),
            name: "Space".into(),
            path: root.to_string_lossy().into_owned(),
            ..Default::default()
        })
    }

    pub async fn personal_space(&self) -> Result<FolderSpace, ApiError> {
        let api = self.clone();
        tokio::task::spawn_blocking(move || api.ensure_space())
            .await
            .map_err(error)?
    }

    pub(in crate::client) fn local_space_root(&self, id: &str) -> Result<PathBuf, ApiError> {
        if canonical_space_id(id) != FolderSpace::PERSONAL_ID {
            return Err(error("Only Space is available on this desktop"));
        }
        self.ensure_root()
    }

    pub fn local_space_path(&self, id: &str, path: &str) -> Result<PathBuf, ApiError> {
        disk::resolve(&self.local_space_root(id)?, path).map_err(error)
    }

    /// Returns the Space-relative `/` path if `target` resolves inside Space's local root.
    pub fn local_space_relative_path(&self, id: &str, target: &Path) -> Option<String> {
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

    pub(in crate::client) async fn local_tree(&self, id: &str) -> Result<SpaceTree, ApiError> {
        let space = self.personal_space().await?;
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
                }
                Ok(entries)
            })
            .await?;
        let truncated = entries.len().saturating_sub(1) >= disk::MAX_SCAN_ENTRIES;
        Ok(SpaceTree {
            space: Some(space),
            entries,
            truncated,
        })
    }

    pub(in crate::client) async fn disk<T: Send + 'static>(
        &self,
        id: &str,
        modified: bool,
        op: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
    ) -> Result<T, ApiError> {
        let canonical = canonical_space_id(id).to_owned();
        let guard = self.disk_lock(&canonical).lock_owned().await;
        let api = self.clone();
        let space = canonical.clone();
        let output = tokio::task::spawn_blocking(move || {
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
            self.local_coordinator().emit_catalog_changed(canonical);
        }
        Ok(output)
    }

    pub(in crate::client) async fn save_local(
        &self,
        id: &str,
        path: &str,
        content: String,
        revision: Option<String>,
    ) -> Result<Value, ApiError> {
        let path = path.to_owned();
        self.disk(id, true, move |root| {
            versions::keeping(root, &path, content.as_bytes(), SavedBy::You, || {
                disk::write(root, &path, &content, revision.as_deref()).map(|entry| json!(entry))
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
        let path = path.to_owned();
        self.disk(id, true, move |root| {
            versions::keeping(root, &path, content.as_bytes(), SavedBy::You, || {
                disk::write_force(root, &path, &content).map(|entry| json!(entry))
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
    use crate::models::spaces::NewFileKind;

    #[tokio::test]
    async fn office_files_and_decks_keep_their_kind_in_the_folder_list() {
        let api = ApiClient::new("http://127.0.0.1:1", &"48".repeat(32)).unwrap();
        let space = api.personal_space().await.unwrap();
        assert_eq!(space.name, "Space");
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
    async fn personal_space_works_offline_and_enforces_path_boundaries() {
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
    }

    #[test]
    fn personal_space_rejects_symlinks() {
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
        assert!(api.ensure_space().is_err());
        #[cfg(unix)]
        fs::remove_file(&space_link).unwrap();
        #[cfg(windows)]
        fs::remove_dir(&space_link).unwrap();
    }
}
