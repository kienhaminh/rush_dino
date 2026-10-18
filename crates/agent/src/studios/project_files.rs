//! Bridge `files.*` (ADR 0035): text files in the managed folder of the
//! Project a Studio session is bound to. Paths are walked without following
//! links; approved Specs and uploads stay read-only, as for agents.
use std::path::{Path, PathBuf};

use serde::Serialize;

use rushdino_common::{error::RefusalKind, AppError, Result};
use rushdino_security::workspace_fs::{Condition, EntryKind, FsError, WorkspaceRoot};

use super::{bridge::Bridge, manifest::ProjectFiles, StudioStore};
use crate::{library, specs};

pub const SESSION_UNBOUND: &str = "studio_session_unbound";
pub const READ_ONLY: &str = "studio_project_file_read_only";
pub const MAX_PROJECT_FILE_BYTES: usize = 1024 * 1024;
const MAX_LISTED: usize = 2_000;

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

/// The managed folder, or `None` while the Project has none yet.
fn open(managed: &Path) -> Result<Option<WorkspaceRoot>> {
    if !managed.exists() {
        return Ok(None);
    }
    WorkspaceRoot::open(managed, &[])
        .map(Some)
        .map_err(fs_error)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| AppError::Agent(format!("Project file task failed: {e}")))?
}

impl StudioStore {
    /// The managed folder of the Project `conversation` is bound to, once
    /// `revision` holds `access`.
    async fn project_folder(
        &self,
        id: &str,
        conversation: &str,
        revision: i64,
        access: ProjectFiles,
    ) -> Result<PathBuf> {
        self.require_permission(id, revision, Bridge::ProjectFiles(access))
            .await?;
        let session = self
            .session_by_conversation(conversation)
            .await?
            .filter(|session| session.studio_id == id)
            .ok_or_else(|| AppError::NotFound(format!("studio {id} session {conversation}")))?;
        let project = session.project_id.ok_or_else(|| AppError::Refused {
            kind: RefusalKind::Invalid,
            code: SESSION_UNBOUND,
            message: format!(
                "studio {id} session {conversation} is bound to no Project; open it for a Project \
                 to use files"
            ),
        })?;
        Ok(library::managed_dir(&self.home, &project))
    }

    pub async fn project_files_list(
        &self,
        id: &str,
        conversation: &str,
        revision: i64,
    ) -> Result<ProjectFileListing> {
        let managed = self
            .project_folder(id, conversation, revision, ProjectFiles::Read)
            .await?;
        blocking(move || {
            let Some(root) = open(&managed)? else {
                return Ok(ProjectFileListing {
                    entries: Vec::new(),
                    truncated: false,
                });
            };
            let (entries, truncated) = root.walk(MAX_LISTED).map_err(fs_error)?;
            Ok(ProjectFileListing {
                entries: entries
                    .into_iter()
                    .filter(|entry| entry.kind == EntryKind::File)
                    .map(|entry| ProjectFileEntry {
                        path: entry.path,
                        bytes: entry.size,
                    })
                    .collect(),
                truncated,
            })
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
        let managed = self
            .project_folder(id, conversation, revision, ProjectFiles::Read)
            .await?;
        let path = path.to_owned();
        blocking(move || {
            let missing = || AppError::NotFound(format!("Project file {path}"));
            let root = open(&managed)?.ok_or_else(missing)?;
            let relative = root.relative(&path).map_err(fs_error)?;
            match root.inspect(&relative).map_err(fs_error)? {
                Some(found) if found.kind == EntryKind::File => too_large(found.size)?,
                Some(_) => {
                    return Err(AppError::Validation(format!(
                        "Project file {path} is not a regular file"
                    )))
                }
                None => return Err(missing()),
            }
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

    /// Creates or replaces one text file atomically.
    pub async fn project_file_write(
        &self,
        id: &str,
        conversation: &str,
        revision: i64,
        path: &str,
        content: &str,
    ) -> Result<ProjectFileWritten> {
        let managed = self
            .project_folder(id, conversation, revision, ProjectFiles::ReadWrite)
            .await?;
        too_large(content.len() as u64)?;
        let home = self.home.clone();
        let path = path.to_owned();
        let content = content.to_owned();
        blocking(move || {
            std::fs::create_dir_all(&managed)?;
            let root = WorkspaceRoot::open(&managed, &[]).map_err(fs_error)?;
            let relative = root.relative(&path).map_err(fs_error)?;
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
            root.create_parents(&relative).map_err(fs_error)?;
            let current = match root.inspect(&relative).map_err(fs_error)? {
                Some(found) if found.kind == EntryKind::File => {
                    Some(root.read(&relative).map_err(fs_error)?.digest)
                }
                Some(_) => {
                    return Err(AppError::Validation(format!(
                        "Project file {path} is not a regular file"
                    )))
                }
                None => None,
            };
            let condition = match &current {
                Some(digest) => Condition::Digest(digest),
                None => Condition::CreateOnly,
            };
            let replaced = root
                .replace(&relative, condition, content.as_bytes(), |_| Ok(()))
                .map_err(fs_error)?;
            Ok(ProjectFileWritten {
                path: relative.display(),
                digest: replaced.new_digest,
                created: replaced.created,
            })
        })
        .await
    }
}

#[cfg(test)]
#[path = "project_files_tests.rs"]
mod tests;
