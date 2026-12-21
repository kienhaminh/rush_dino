//! Legacy linked Spaces: Spaces whose folder is outside the runtime home (a project in `~/Code`, say).
//! A move clones a repository that has a remote again on the target, copies any other folder in
//! the bundle (without what its `.gitignore` ignores), or leaves it out, Space by Space. On the
//! target the folder lands in the user's home, like a Space cloned there by hand, and the Space
//! points at it.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};

use super::export::{tables, Item};
use super::git;
use crate::spaces::free_name;

/// Inside the bundle: `linked/<space id>/<path in the folder>`.
pub(super) const PREFIX: &str = "linked";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum LinkedMode {
    /// Clone the repository again from its remote.
    Clone,
    /// Carry the folder's files in the bundle.
    Copy,
    /// Leave the folder out; the Space points at a folder the target may not have.
    Leave,
}

/// A linked Space as the operator chooses what to do with it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedSpace {
    pub id: String,
    pub name: String,
    pub path: String,
    /// Whether the folder is on this machine.
    pub exists: bool,
    /// The `origin` remote a clone would use.
    pub remote: Option<String>,
    pub branch: Option<String>,
    /// Changes a clone would not carry.
    pub dirty: bool,
    /// What a copy would carry.
    pub files: u64,
    pub bytes: u64,
    pub suggested: LinkedMode,
}

/// What the bundle records about a linked Space.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LinkedRecord {
    pub id: String,
    pub name: String,
    pub path: String,
    pub mode: LinkedMode,
    pub remote: Option<String>,
    pub branch: Option<String>,
}

async fn rows(conn: &mut SqliteConnection, home: &Path) -> Result<Vec<(String, String, String)>> {
    if !tables(conn).await?.iter().any(|name| name == "spaces") {
        return Ok(Vec::new());
    }
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, name, path FROM spaces WHERE managed = 0 AND id != '00000000-0000-4000-8000-000000000001' AND path != '' ORDER BY name",
    )
    .fetch_all(&mut *conn)
    .await?;
    let home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    Ok(rows
        .into_iter()
        .filter(|(_, _, path)| {
            let path = Path::new(path);
            !path.starts_with(&home)
                && !path
                    .canonicalize()
                    .is_ok_and(|real| real.starts_with(&home))
        })
        .collect())
}

async fn git_line(folder: &Path, args: &[&str]) -> Option<String> {
    let mut command = git::git(folder);
    command.args(args);
    let output = git::run(command).await?;
    let text = String::from_utf8_lossy(&output).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// The `origin` remote of the repository at `folder`, when it is one a Space may clone.
async fn remote(folder: &Path) -> Option<String> {
    if !folder.join(".git").exists() {
        return None;
    }
    let url = git_line(folder, &["remote", "get-url", "origin"]).await?;
    git::clone_name(&url).map(|_| url)
}

/// The linked Spaces of the database `pool`, with what a clone or a copy would take.
pub async fn linked_spaces(home: &Path, pool: &SqlitePool) -> Result<Vec<LinkedSpace>> {
    let mut conn = pool.acquire().await?;
    let mut spaces = Vec::new();
    for (id, name, path) in rows(&mut conn, home).await? {
        let folder = PathBuf::from(&path);
        let exists = folder.is_dir();
        let remote = if exists { remote(&folder).await } else { None };
        let (branch, dirty) = if folder.join(".git").exists() {
            (
                git_line(&folder, &["rev-parse", "--abbrev-ref", "HEAD"]).await,
                git_line(&folder, &["status", "--porcelain"])
                    .await
                    .is_some(),
            )
        } else {
            (None, false)
        };
        let (files, bytes) = if exists {
            let items = copy_items(&folder, "").await.unwrap_or_default();
            (items.len() as u64, items.iter().map(|item| item.size).sum())
        } else {
            (0, 0)
        };
        let suggested = if remote.is_some() {
            LinkedMode::Clone
        } else if exists {
            LinkedMode::Copy
        } else {
            LinkedMode::Leave
        };
        spaces.push(LinkedSpace {
            id,
            name,
            path,
            exists,
            remote,
            branch,
            dirty,
            files,
            bytes,
            suggested,
        });
    }
    Ok(spaces)
}

/// The files of `folder` a copy carries, at `prefix/<path>`: in a repository what git tracks or
/// does not ignore, and its history (`.git`); elsewhere every file. Links and special files are
/// left out.
async fn copy_items(folder: &Path, prefix: &str) -> io::Result<Vec<Item>> {
    let mut names: Vec<String> = Vec::new();
    let in_repo = folder.join(".git").is_dir();
    if in_repo {
        let mut command = git::git(folder);
        command.args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ]);
        let output = git::run(command)
            .await
            .ok_or_else(|| io::Error::other("git could not list the repository"))?;
        names.extend(
            output
                .split(|byte| *byte == 0)
                .filter(|name| !name.is_empty())
                .filter_map(|name| std::str::from_utf8(name).ok().map(str::to_owned)),
        );
    }
    let folder = folder.to_path_buf();
    let prefix = prefix.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut items = Vec::new();
        let mut push = |rel: &str| -> io::Result<()> {
            let source = folder.join(rel);
            let Ok(meta) = std::fs::symlink_metadata(&source) else {
                // Listed by git but deleted from the folder.
                return Ok(());
            };
            if meta.is_file() {
                items.push(Item::file(join(&prefix, rel), source, &meta));
            }
            Ok(())
        };
        if in_repo {
            for name in &names {
                push(name)?;
            }
            for rel in walk_files(&folder, ".git")? {
                push(&rel)?;
            }
        } else {
            for rel in walk_files(&folder, "")? {
                push(&rel)?;
            }
        }
        Ok(items)
    })
    .await
    .map_err(io::Error::other)?
}

fn join(prefix: &str, rel: &str) -> String {
    if prefix.is_empty() {
        rel.to_owned()
    } else {
        format!("{prefix}/{rel}")
    }
}

/// Paths of the regular files under `root/start`, relative to `root`, `/`-separated.
fn walk_files(root: &Path, start: &str) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack = vec![start.to_owned()];
    while let Some(rel) = stack.pop() {
        let dir = if rel.is_empty() {
            root.to_path_buf()
        } else {
            root.join(&rel)
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let child = join(&rel, &name);
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(child),
                Ok(kind) if kind.is_file() => out.push(child),
                _ => {}
            }
        }
    }
    out.sort();
    Ok(out)
}

/// For an export: what to record and the files to carry for each linked Space of the snapshot,
/// by the operator's `choices` (a Space not named gets its suggestion: clone when it has a
/// remote, else copy).
pub(super) async fn plan(
    home: &Path,
    pool: &SqlitePool,
    choices: &BTreeMap<String, LinkedMode>,
) -> Result<(Vec<LinkedRecord>, Vec<Item>)> {
    let mut records = Vec::new();
    let mut items = Vec::new();
    for space in linked_spaces(home, pool).await? {
        let mut mode = choices.get(&space.id).copied().unwrap_or(space.suggested);
        if mode == LinkedMode::Clone && space.remote.is_none() {
            return Err(AppError::Validation(format!(
                "Space \"{}\" has no remote to clone from; copy it or leave it out",
                space.name
            )));
        }
        if mode == LinkedMode::Copy && !space.exists {
            mode = LinkedMode::Leave;
        }
        if mode == LinkedMode::Copy {
            let prefix = format!("{PREFIX}/{}", space.id);
            items.extend(copy_items(Path::new(&space.path), &prefix).await?);
        }
        records.push(LinkedRecord {
            id: space.id,
            name: space.name,
            path: space.path,
            mode,
            remote: space.remote,
            branch: space.branch,
        });
    }
    Ok((records, items))
}

/// Whether a bundle path is a linked Space's file.
pub(super) fn allowed(path: &str) -> bool {
    let mut steps = path.splitn(3, '/');
    steps.next() == Some(PREFIX)
        && steps.next().is_some_and(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        && steps.next().is_some_and(|rest| !rest.is_empty())
}

/// For an import: puts each copied or cloned folder in `parent` (the user's home) and points its
/// Space at it in the staged database. Returns notes, and the folders made, which the caller
/// removes if staging fails after.
pub(super) async fn place(
    incoming: &Path,
    records: &[LinkedRecord],
    parent: Option<&Path>,
    runtime_home: &Path,
    conn: &mut SqliteConnection,
) -> Result<(Vec<String>, Vec<PathBuf>)> {
    let mut notes = Vec::new();
    let mut made = Vec::new();
    for record in records {
        if record.mode == LinkedMode::Leave {
            continue;
        }
        let Some(parent) = parent.filter(|parent| !parent.starts_with(runtime_home)) else {
            notes.push(format!(
                "Space \"{}\" was left out: this server has no home folder outside RushDino's \
                 to put it in.",
                record.name
            ));
            continue;
        };
        let base = Path::new(&record.path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty() && !name.starts_with('.'))
            .unwrap_or_else(|| record.id.clone());
        let dest = parent.join(free_name(parent, &base));
        let placed = match record.mode {
            LinkedMode::Copy => {
                let source = incoming.join(PREFIX).join(&record.id);
                move_tree(&source, &dest).map_err(|error| error.to_string())
            }
            _ => match record.remote.as_deref() {
                Some(remote) => clone(remote, record.branch.as_deref(), &dest).await,
                None => Err("it has no remote".into()),
            },
        };
        match placed {
            Ok(()) => {
                made.push(dest.clone());
                super::import::rewrite_prefix(conn, &record.path, &dest.to_string_lossy()).await?;
                notes.push(format!(
                    "Space \"{}\" is now at {}.",
                    record.name,
                    dest.display()
                ));
            }
            Err(error) => notes.push(format!(
                "Space \"{}\" could not be {} ({error}); it points at {}, which this server may \
                 not have.",
                record.name,
                if record.mode == LinkedMode::Copy {
                    "copied"
                } else {
                    "cloned"
                },
                record.path
            )),
        }
    }
    Ok((notes, made))
}

async fn clone(remote: &str, branch: Option<&str>, dest: &Path) -> std::result::Result<(), String> {
    git::clone(remote, dest).await?;
    if let Some(branch) = branch.filter(|branch| *branch != "HEAD") {
        let mut command = git::git(dest);
        command.args(["checkout", branch]);
        // The default branch stays checked out when the source's is not on the remote.
        let _ = git::run(command).await;
    }
    Ok(())
}

/// Renames `from` to `to`, copying across disks.
fn move_tree(from: &Path, to: &Path) -> io::Result<()> {
    if !from.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "the bundle carries none of its files",
        ));
    }
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
            copy_tree(from, to)?;
            std::fs::remove_dir_all(from)
        }
        Err(error) => Err(error),
    }
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
