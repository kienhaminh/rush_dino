//! Earlier versions of the pages, tables, Office files and canvas frames in My Space: what one
//! held after each save, kept on this computer so the user can look at one and put it back. They
//! belong to the folder, not to a server, and go when the file is deleted.
pub(in crate::client) mod sections;
use super::{disk, spaces};
use crate::client::{ApiClient, ApiError};
use crate::models::spaces::{PageVersion, SavedBy, has_versions, is_office};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

/// The oldest versions go when a file has more than this, or all they hold passes the total.
const MAX_VERSIONS: usize = 100;
const MAX_TOTAL_BYTES: u64 = 24 * 1024 * 1024;
/// Office files have their pictures in them.
const MAX_OFFICE_BYTES: u64 = 256 * 1024 * 1024;
/// However large they are: what the file holds, and what it held before that.
const LEAST_VERSIONS: usize = 2;
const INDEX: &str = "index.json";

#[derive(Default, Serialize, Deserialize)]
struct PageVersions {
    path: String,
    /// Oldest first.
    versions: Vec<KeptVersion>,
}

#[derive(Clone, Serialize, Deserialize)]
struct KeptVersion {
    #[serde(flatten)]
    version: PageVersion,
    /// The digest that names the file with what it held; equal versions share one.
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    patch: Option<sections::Record>,
}

fn digest(parts: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
        hash.update([0]);
    }
    hex::encode(hash.finalize())
}

/// Where the versions of every page under `root` live.
fn folder(root: &Path) -> PathBuf {
    spaces::directory()
        .join("versions")
        .join(digest(&[root.as_os_str().as_encoded_bytes()]))
}

fn page_folder(root: &Path, path: &str) -> PathBuf {
    folder(root).join(digest(&[path.as_bytes()]))
}

fn index(dir: &Path) -> PageVersions {
    fs::read(dir.join(INDEX))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Adds `held` as the newest version, unless it is what the newest one already holds.
fn keep(
    root: &Path,
    path: &str,
    held: &[u8],
    by: SavedBy,
    saved_at: String,
    patch: Option<sections::Record>,
) -> Result<(), String> {
    let dir = page_folder(root, path);
    let mut index = index(&dir);
    let name = digest(&[held]);
    if index.versions.last().is_some_and(|kept| {
        kept.text == name
            && (kept.version.saved_at == saved_at
                || crate::models::spaces::FileKind::from_name(path)
                    != crate::models::spaces::FileKind::Doc)
    }) {
        return Ok(());
    }
    let file = dir.join(&name);
    if !file.exists() {
        spaces::save_bytes(&file, held).map_err(|e| e.message)?;
    }
    index.path = path.to_owned();
    index.versions.push(KeptVersion {
        version: PageVersion {
            id: uuid::Uuid::new_v4().to_string(),
            saved_at,
            by,
            size: held.len() as u64,
        },
        text: name,
        patch,
    });
    let most = match is_office(path) {
        true => MAX_OFFICE_BYTES,
        false => MAX_TOTAL_BYTES,
    };
    let mut total = 0;
    let fits = index
        .versions
        .iter()
        .rev()
        .take(MAX_VERSIONS)
        .take_while(|kept| {
            total += kept.version.size;
            total <= most
        })
        .count()
        .max(LEAST_VERSIONS)
        .min(index.versions.len());
    index.versions.drain(..index.versions.len() - fits);
    spaces::save(&dir.join(INDEX), &index).map_err(|e| e.message)?;
    let used: HashSet<&str> = index
        .versions
        .iter()
        .map(|kept| kept.text.as_str())
        .collect();
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if name != INDEX && !used.contains(name.to_string_lossy().as_ref()) {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

/// Every page under `path` that has versions, with the folder that holds them.
fn kept_under(root: &Path, path: &str) -> Vec<(String, PathBuf)> {
    fs::read_dir(folder(root))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            let page = index(&dir).path;
            let under = page == path
                || page
                    .strip_prefix(path)
                    .is_some_and(|rest| rest.starts_with('/'));
            under.then_some((page, dir))
        })
        .collect()
}

/// The versions follow a page, or a folder of pages, to its new path.
pub(in crate::client) fn renamed(root: &Path, from: &str, to: &str) {
    for (page, dir) in kept_under(root, from) {
        let path = format!("{to}{}", &page[from.len()..]);
        let moved = page_folder(root, &path);
        let _ = fs::remove_dir_all(&moved);
        if fs::rename(&dir, &moved).is_ok() {
            let mut index = index(&moved);
            index.path = path;
            let _ = spaces::save(&moved.join(INDEX), &index);
        }
    }
}

/// A deleted page takes its versions with it.
pub(in crate::client) fn deleted(root: &Path, path: &str) {
    for (_, dir) in kept_under(root, path) {
        let _ = fs::remove_dir_all(dir);
    }
}

/// Runs `save`, which gives the file at `path` this to `hold`, and keeps what it held before (when
/// something else wrote that) and what it holds now. A version that cannot be kept never stops
/// the save.
pub(in crate::client) fn keeping<T>(
    root: &Path,
    path: &str,
    hold: &[u8],
    by: SavedBy,
    save: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    keeping_patch(root, path, hold, by, None, save)
}

pub(in crate::client) fn keeping_patch<T>(
    root: &Path,
    path: &str,
    hold: &[u8],
    by: SavedBy,
    patch: Option<sections::Record>,
    save: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    if !has_versions(path) {
        return save();
    }
    let before = found(root, path);
    let saved = save()?;
    if let Err(e) = before.unwrap_or(Ok(())).and_then(|()| {
        let at = disk::inspect(root, path)
            .map(|info| info.2)
            .unwrap_or_else(|_| now());
        keep(root, path, hold, by, at, patch)
    }) {
        log::warn!("page version not kept: {e}");
    }
    Ok(saved)
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Keeps what the file holds now, when that came from outside RushDino. `None` when it cannot be
/// read whole.
fn found(root: &Path, path: &str) -> Option<Result<(), String>> {
    let (held, saved_at) = disk::whole(root, path).ok()?;
    let is_readable = is_office(path) || std::str::from_utf8(&held).is_ok();
    is_readable.then(|| keep(root, path, &held, SavedBy::Elsewhere, saved_at, None))
}

/// Where what the file held in one of its versions is.
fn kept_file(root: &Path, path: &str, version: &str) -> Result<PathBuf, String> {
    let dir = page_folder(root, path);
    let mut versions = index(&dir).versions.into_iter();
    let kept = versions.find(|kept| kept.version.id == version);
    kept.map(|kept| dir.join(kept.text))
        .filter(|file| file.is_file())
        .ok_or_else(|| "That version is no longer kept".to_owned())
}

impl ApiClient {
    /// A page's versions, newest first. The first is what the file holds now.
    pub async fn space_versions(&self, id: &str, path: &str) -> Result<Vec<PageVersion>, ApiError> {
        let path = path.to_owned();
        self.disk(id, false, move |root| {
            if let Some(kept) = found(root, &path) {
                kept?;
            }
            let versions = index(&page_folder(root, &path)).versions;
            Ok(versions
                .into_iter()
                .rev()
                .map(|kept| kept.version)
                .collect())
        })
        .await
    }

    /// What the page held in one of its versions.
    pub async fn space_version_text(
        &self,
        id: &str,
        path: &str,
        version: &str,
    ) -> Result<String, ApiError> {
        let (path, version) = (path.to_owned(), version.to_owned());
        self.disk(id, false, move |root| {
            fs::read_to_string(kept_file(root, &path, &version)?).map_err(|e| e.to_string())
        })
        .await
    }

    /// Copies what the file held in one of its versions to `to`, outside My Space.
    pub async fn space_version_copy(
        &self,
        id: &str,
        path: &str,
        version: &str,
        to: PathBuf,
    ) -> Result<(), ApiError> {
        let (path, version) = (path.to_owned(), version.to_owned());
        self.disk(id, false, move |root| {
            fs::copy(kept_file(root, &path, &version)?, to)
                .map(drop)
                .map_err(|e| e.to_string())
        })
        .await
    }

    /// Gives the file what it held in one of its versions. What it holds now stays a version.
    pub async fn space_restore_version(
        &self,
        id: &str,
        path: &str,
        version: &str,
    ) -> Result<(), ApiError> {
        let (api, space) = (self.clone(), id.to_owned());
        let (path, version) = (path.to_owned(), version.to_owned());
        self.disk(id, true, move |root| {
            let held = fs::read(kept_file(root, &path, &version)?).map_err(|e| e.to_string())?;
            let (_, _, revision) = disk::inspect(root, &path)?;
            keeping(root, &path, &held, SavedBy::You, || {
                api.save_with_aliases(&space, root, &path, &held, Some(&revision))
                    .map(drop)
            })
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(root: &Path, path: &str) -> Vec<(SavedBy, String)> {
        let dir = page_folder(root, path);
        index(&dir)
            .versions
            .iter()
            .map(|kept| {
                (
                    kept.version.by.clone(),
                    fs::read_to_string(dir.join(&kept.text)).unwrap(),
                )
            })
            .collect()
    }

    fn save(root: &Path, path: &str, text: &str, by: SavedBy) {
        keeping(root, path, text.as_bytes(), by, || {
            fs::write(root.join(path), text).map_err(|e| e.to_string())
        })
        .unwrap();
    }

    #[test]
    fn versions_records_authors_external_edits_and_skips_failed_saves() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::write(root.join("plan.html"), "first").unwrap();
        save(&root, "plan.html", "second", SavedBy::Bot("mira".into()));
        save(&root, "plan.html", "second", SavedBy::You);
        fs::write(root.join("plan.html"), "by hand").unwrap();
        save(&root, "plan.html", "first", SavedBy::You);
        assert_eq!(
            page(&root, "plan.html"),
            [
                (SavedBy::Elsewhere, "first".to_owned()),
                (SavedBy::Bot("mira".into()), "second".to_owned()),
                (SavedBy::Elsewhere, "by hand".to_owned()),
                (SavedBy::You, "first".to_owned()),
            ]
        );
        // Markdown also keeps versions. A save that fails leaves none.
        fs::write(root.join("notes.md"), "a").unwrap();
        save(&root, "notes.md", "b", SavedBy::You);
        assert_eq!(page(&root, "notes.md").len(), 2);
        assert!(
            keeping(&root, "new.html", b"x", SavedBy::You, || Err::<(), _>(
                "disk full".into()
            ))
            .is_err()
        );
        assert!(page(&root, "new.html").is_empty());
    }

    #[test]
    fn versions_follow_a_renamed_folder_go_with_a_deleted_one_and_stay_bounded() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::create_dir(root.join("site")).unwrap();
        for n in 0..MAX_VERSIONS + 5 {
            save(&root, "site/a.html", &format!("text {n}"), SavedBy::You);
        }
        let kept = page(&root, "site/a.html");
        assert_eq!(kept.len(), MAX_VERSIONS);
        assert_eq!(kept[0].1, "text 5");
        let files = fs::read_dir(page_folder(&root, "site/a.html"))
            .unwrap()
            .count();
        assert_eq!(files, MAX_VERSIONS + 1);
        renamed(&root, "site", "web");
        assert!(page(&root, "site/a.html").is_empty());
        assert_eq!(page(&root, "web/a.html").len(), MAX_VERSIONS);
        deleted(&root, "we");
        assert_eq!(page(&root, "web/a.html").len(), MAX_VERSIONS);
        deleted(&root, "web");
        assert!(page(&root, "web/a.html").is_empty());
    }
}
