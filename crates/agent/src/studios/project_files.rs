//! Bridge `files.*` (ADR 0035): text files in the managed folder of the
//! Project a Studio session is bound to. Paths are walked without following
//! links; approved Specs and uploads stay read-only, as for agents.
use std::path::Path;

use serde::Serialize;

use rushdino_common::{error::RefusalKind, AppError, Result};
use rushdino_security::workspace_fs::{Condition, EntryKind, FsError, RelPath, WorkspaceRoot};

use super::{bridge::Bridge, manifest::ProjectFiles, StudioStore};
use crate::{library, specs};

pub const SESSION_UNBOUND: &str = "studio_session_unbound";
pub const READ_ONLY: &str = "studio_project_file_read_only";
pub const CHANGED: &str = "studio_project_file_changed";
pub const MAX_PROJECT_FILE_BYTES: usize = 1024 * 1024;
pub const MAX_LISTED: usize = 2_000;
/// Entries walked, directories included, to find up to `MAX_LISTED` files.
const MAX_WALKED: usize = 10_000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFileEntry {
    pub path: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFileListing {
    pub entries: Vec<ProjectFileEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFile {
    pub path: String,
    pub content: String,
    pub digest: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFileWritten {
    pub path: String,
    pub digest: String,
    pub created: bool,
}

fn fs_error(error: FsError) -> AppError {
    match error {
        FsError::Denied(message) | FsError::Invalid(message) => {
            AppError::Validation(format!("Project file path refused: {message}"))
        }
        FsError::NotFound(message) => AppError::NotFound(format!("Project file: {message}")),
        FsError::Conflict { message, .. } => AppError::Conflict(message),
        FsError::TooLarge { size, limit } => AppError::Validation(format!(
            "the Project file is {size} bytes; the limit is {limit}"
        )),
        FsError::Io(error) => error.into(),
    }
}

fn too_large(bytes: u64) -> Result<()> {
    if bytes > MAX_PROJECT_FILE_BYTES as u64 {
        return Err(AppError::Validation(format!(
            "a Studio reads and writes Project files of at most {MAX_PROJECT_FILE_BYTES} bytes"
        )));
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| AppError::Agent(format!("Project file task failed: {e}")))?
}

/// The Project's managed folder, opened from the runtime home's descriptor
/// so no link on the way is followed; `None` while it does not exist and
/// `create` is off.
fn managed_root(home: &Path, project: &str, create: bool) -> Result<Option<WorkspaceRoot>> {
    let home = std::fs::canonicalize(home)?;
    WorkspaceRoot::open_below(&home, &library::managed_parts(project), create).map_err(
        |e| match e {
            FsError::Denied(_) | FsError::NotFound(_) => AppError::Validation(format!(
                "the managed folder of Project {project} is not a plain directory"
            )),
            other => fs_error(other),
        },
    )
}

/// The size of the regular file at `relative`, or `None` when it is absent.
fn regular_file(root: &WorkspaceRoot, relative: &RelPath) -> Result<Option<u64>> {
    match root.inspect(relative).map_err(fs_error)? {
        Some(found) if found.kind == EntryKind::File => Ok(Some(found.size)),
        Some(_) => Err(AppError::Validation(format!(
            "Project file {} is not a regular file",
            relative.display()
        ))),
        None => Ok(None),
    }
}

fn changed(path: &str, current: Option<&str>) -> AppError {
    let message = match current {
        Some(digest) => {
            format!("Project file {path} changed since it was read; its current digest is {digest}")
        }
        None => format!("Project file {path} changed since it was read"),
    };
    AppError::Refused {
        kind: RefusalKind::Conflict,
        code: CHANGED,
        message,
    }
}

fn vanished(path: &str) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Conflict,
        code: CHANGED,
        message: format!("Project file {path} no longer exists"),
    }
}

/// Replaces `relative` with `content` when it still holds `base`; with no
/// base, whatever it holds, retrying once when another write races it.
/// `race` runs before each replace so tests can interleave a writer.
fn replace_text(
    root: &WorkspaceRoot,
    relative: &RelPath,
    base: Option<&str>,
    content: &[u8],
    mut race: impl FnMut(usize),
) -> Result<ProjectFileWritten> {
    let path = relative.display();
    for attempt in 0..2 {
        root.create_parents(relative).map_err(fs_error)?;
        let current = match regular_file(root, relative)? {
            Some(_) => match root.read(relative) {
                Ok(read) => Some(read.digest),
                Err(FsError::NotFound(_)) => None,
                Err(error) => return Err(fs_error(error)),
            },
            None => None,
        };
        let condition = match (base, &current) {
            (Some(base), Some(_)) => Condition::Digest(base),
            (Some(_), None) => return Err(vanished(&path)),
            (None, Some(current)) => Condition::Digest(current),
            (None, None) => Condition::CreateOnly,
        };
        race(attempt);
        let retry = base.is_none() && attempt == 0;
        match root.replace(relative, condition, content, |_| Ok(())) {
            Ok(replaced) => {
                return Ok(ProjectFileWritten {
                    path,
                    digest: replaced.new_digest,
                    created: replaced.created,
                })
            }
            Err(FsError::Conflict { .. } | FsError::NotFound(_)) if retry => {}
            Err(FsError::Conflict { current, .. }) => {
                return Err(changed(&path, current.as_deref()))
            }
            Err(FsError::NotFound(_)) => return Err(vanished(&path)),
            Err(error) => return Err(fs_error(error)),
        }
    }
    unreachable!("the second attempt returns")
}

/// Up to `listed` files found among the first `walked` entries.
fn listing(root: &WorkspaceRoot, listed: usize, walked: usize) -> Result<ProjectFileListing> {
    let (entries, walk_truncated) = root.walk(walked).map_err(fs_error)?;
    let mut entries: Vec<ProjectFileEntry> = entries
        .into_iter()
        .filter(|entry| entry.kind == EntryKind::File)
        .map(|entry| ProjectFileEntry {
            path: entry.path,
            bytes: entry.size,
        })
        .collect();
    let truncated = walk_truncated || entries.len() > listed;
    entries.truncate(listed);
    Ok(ProjectFileListing { entries, truncated })
}

impl StudioStore {
    /// The Project `conversation` is bound to, once `revision` holds `access`.
    async fn bound_project(
        &self,
        id: &str,
        conversation: &str,
        revision: i64,
        access: ProjectFiles,
    ) -> Result<String> {
        self.require_permission(id, revision, Bridge::ProjectFiles(access))
            .await?;
        let session = self
            .session_by_conversation(conversation)
            .await?
            .filter(|session| session.studio_id == id)
            .ok_or_else(|| AppError::NotFound(format!("studio {id} session {conversation}")))?;
        session.project_id.ok_or_else(|| AppError::Refused {
            kind: RefusalKind::Invalid,
            code: SESSION_UNBOUND,
            message: format!(
                "studio {id} session {conversation} is bound to no Project; open it for a Project \
                 to use files"
            ),
        })
    }

    pub async fn project_files_list(
        &self,
        id: &str,
        conversation: &str,
        revision: i64,
    ) -> Result<ProjectFileListing> {
        let project = self
            .bound_project(id, conversation, revision, ProjectFiles::Read)
            .await?;
        let home = self.home.clone();
        blocking(move || {
            let Some(root) = managed_root(&home, &project, false)? else {
                return Ok(ProjectFileListing {
                    entries: Vec::new(),
                    truncated: false,
                });
            };
            listing(&root, MAX_LISTED, MAX_WALKED)
        })
        .await
    }

    pub async fn project_file_read(
        &self,
        id: &str,
        conversation: &str,
        revision: i64,
        path: &str,
    ) -> Result<ProjectFile> {
        let project = self
            .bound_project(id, conversation, revision, ProjectFiles::Read)
            .await?;
        let home = self.home.clone();
        let path = path.to_owned();
        blocking(move || {
            let missing = || AppError::NotFound(format!("Project file {path}"));
            let root = managed_root(&home, &project, false)?.ok_or_else(missing)?;
            let relative = root.relative(&path).map_err(fs_error)?;
            too_large(regular_file(&root, &relative)?.ok_or_else(missing)?)?;
            let read = root.read(&relative).map_err(fs_error)?;
            too_large(read.bytes.len() as u64)?;
            let content = String::from_utf8(read.bytes).map_err(|_| {
                AppError::Validation(format!("Project file {path} is not UTF-8 text"))
            })?;
            Ok(ProjectFile {
                path: relative.display(),
                content,
                digest: read.digest,
            })
        })
        .await
    }

    /// Creates or replaces one text file atomically; see `replace_text`.
    pub async fn project_file_write(
        &self,
        id: &str,
        conversation: &str,
        revision: i64,
        path: &str,
        content: &str,
        base_digest: Option<&str>,
    ) -> Result<ProjectFileWritten> {
        let project = self
            .bound_project(id, conversation, revision, ProjectFiles::ReadWrite)
            .await?;
        too_large(content.len() as u64)?;
        let home = self.home.clone();
        let path = path.to_owned();
        let content = content.to_owned();
        let base = base_digest.map(str::to_owned);
        blocking(move || {
            let root = managed_root(&home, &project, true)?
                .ok_or_else(|| AppError::NotFound(format!("Project {project} library")))?;
            let relative = root.relative(&path).map_err(fs_error)?;
            let managed = library::managed_dir(&std::fs::canonicalize(&home)?, &project);
            let target = managed.join(relative.display());
            if specs::protected(&home, &target) || library::uploads::contains(&home, &target) {
                return Err(AppError::Refused {
                    kind: RefusalKind::Invalid,
                    code: READ_ONLY,
                    message: format!(
                        "Project file {path} is read-only: approved Specs and uploads are never \
                         written through the bridge"
                    ),
                });
            }
            replace_text(
                &root,
                &relative,
                base.as_deref(),
                content.as_bytes(),
                |_| {},
            )
        })
        .await
    }
}

#[cfg(test)]
#[path = "project_files_tests.rs"]
mod tests;
