//! Legacy mission folder fences and retirement checks. Desktop artifact chats
//! use a Space mission ID without a backend folder. Reject any old folder pin
//! for such a mission, including pins left from earlier installations.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use rushdino_common::{AppError, Result};
use sqlx::SqlitePool;

/// First-class binding between a turn and a Space or legacy pinned folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SpaceBinding {
    #[default]
    None,
    DesktopSpace {
        space_id: Option<String>,
        mission_id: String,
        file_chat_id: Option<String>,
    },
    LegacyPinnedFolder {
        mission_id: String,
        root: PathBuf,
    },
}

impl SpaceBinding {
    pub fn is_space(&self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn is_desktop_space(&self) -> bool {
        matches!(self, Self::DesktopSpace { .. })
    }

    pub fn is_pinned_folder(&self) -> bool {
        matches!(self, Self::LegacyPinnedFolder { .. })
    }

    pub fn pinned_root(&self) -> Option<&Path> {
        match self {
            Self::LegacyPinnedFolder { root, .. } if !root.as_os_str().is_empty() => {
                Some(root.as_path())
            }
            Self::LegacyPinnedFolder { .. } | Self::DesktopSpace { .. } | Self::None => None,
        }
    }

    pub fn mission_id(&self) -> Option<&str> {
        match self {
            Self::DesktopSpace { mission_id, .. } | Self::LegacyPinnedFolder { mission_id, .. } => {
                Some(mission_id.as_str()).filter(|id| !id.is_empty())
            }
            Self::None => None,
        }
    }

    pub fn space_id(&self) -> Option<&str> {
        match self {
            Self::DesktopSpace { space_id, .. } => space_id.as_deref(),
            Self::LegacyPinnedFolder { .. } | Self::None => None,
        }
    }

    /// Single source of truth for whether a turn under this binding may route `tool_name`
    /// to a connected client device runtime.
    pub fn allows_client_tool(&self, tool_name: &str) -> bool {
        match self {
            Self::None => true,
            Self::DesktopSpace { .. } => tool_name == "read",
            Self::LegacyPinnedFolder { .. } => false,
        }
    }

    pub fn desktop(mission_id: impl Into<String>) -> Self {
        Self::DesktopSpace {
            space_id: None,
            mission_id: mission_id.into(),
            file_chat_id: None,
        }
    }

    pub fn legacy_pinned(mission_id: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self::LegacyPinnedFolder {
            mission_id: mission_id.into(),
            root: root.into(),
        }
    }

    pub(crate) fn from_mission_prefix(mission_id: Option<&str>) -> Self {
        match mission_id.filter(|id| !id.is_empty()) {
            Some(id) if desktop_mission(Some(id)) => Self::desktop(id),
            _ => Self::None,
        }
    }

    /// Resolves the turn's Space binding from SQLite. Calls [`folder_for`] first so retired
    /// pins and legacy pins on `space-file-*` missions still fail closed.
    pub async fn resolve(
        pool: &SqlitePool,
        mission_id: Option<&str>,
        conversation_id: Option<&str>,
    ) -> Result<Self> {
        if let Some(root) = folder_for(pool, mission_id).await? {
            return Ok(Self::LegacyPinnedFolder {
                mission_id: mission_id.unwrap_or_default().to_owned(),
                root,
            });
        }
        if desktop_mission(mission_id) {
            let mission = mission_id.expect("desktop_mission checked Some");
            let row: Option<(String, String)> = sqlx::query_as(
                "SELECT space_id, id FROM space_files \
                 WHERE mission_id = ?1 \
                 ORDER BY CASE WHEN ?2 IS NOT NULL AND conversation_id = ?2 THEN 0 ELSE 1 END \
                 LIMIT 1",
            )
            .bind(mission)
            .bind(conversation_id.filter(|id| !id.is_empty()))
            .fetch_optional(pool)
            .await?;
            let (space_id, file_chat_id) = match row {
                Some((space_id, id)) => (
                    Some(space_id).filter(|s| !s.is_empty()),
                    Some(id).filter(|s| !s.is_empty()),
                ),
                None => (None, None),
            };
            return Ok(Self::DesktopSpace {
                space_id,
                mission_id: mission.to_owned(),
                file_chat_id,
            });
        }
        Ok(Self::None)
    }
}

/// Tool rounds a turn on a pinned mission may take: work on a folder's files
/// reads, edits and checks far more than a chat reply. A higher `agent.max_iterations` still wins.
pub const PINNED_MAX_ITERATIONS: usize = 150;

/// The tool-round limit for a turn: [`PINNED_MAX_ITERATIONS`] when the turn is pinned to a folder.
pub fn iteration_limit(pinned: bool, configured: usize) -> usize {
    if pinned {
        configured.max(PINNED_MAX_ITERATIONS)
    } else {
        configured
    }
}

/// Pins `mission_id` to `folder`. The folder must exist; it is stored canonical.
pub async fn pin(pool: &SqlitePool, mission_id: &str, folder: &Path) -> Result<()> {
    let folder = folder.canonicalize().map_err(|error| {
        AppError::Validation(format!(
            "Space folder `{}` is not available: {error}",
            folder.display()
        ))
    })?;
    // A retired mission keeps an empty folder; pinning it again would revive a removed file's work.
    ensure_live(Some(mission_id))?;
    let pinned = sqlx::query(
        "INSERT INTO mission_folders (mission_id, folder) VALUES (?1, ?2)
         ON CONFLICT(mission_id) DO UPDATE SET folder = excluded.folder
         WHERE mission_folders.folder <> ''",
    )
    .bind(mission_id)
    .bind(folder.to_string_lossy().as_ref())
    .execute(pool)
    .await?;
    if pinned.rows_affected() == 0 {
        return Err(AppError::Validation(
            "this Space or file was removed; its work stops here".into(),
        ));
    }
    Ok(())
}

/// Missions retired since the server started. A turn checks its folder once, when it starts; its
/// shell commands and file writes check this set too, so removing a Space or file stops a turn
/// that is already running at its next command.
static RETIRED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// Timestamps compared by text; milliseconds keep a review and a later retirement apart.
const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

/// Retires `mission_id`'s folder when its Space or file is removed. The row stays with an
/// empty folder, so a message still queued on the mission fails instead of running unfenced, and
/// keeps the folder it had in `retired_folder`.
pub async fn retire(pool: &SqlitePool, mission_id: &str) -> Result<()> {
    RETIRED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(mission_id.to_owned());
    sqlx::query(&format!(
        "INSERT INTO mission_folders (mission_id, folder) VALUES (?1, '')
         ON CONFLICT(mission_id) DO UPDATE SET
           retired_folder = CASE WHEN folder <> '' THEN folder ELSE retired_folder END,
           retired_at = CASE WHEN folder <> '' THEN {NOW} ELSE retired_at END,
           folder = ''"
    ))
    .bind(mission_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Refuses work for a mission retired while its turn was running.
pub fn ensure_live(mission_id: Option<&str>) -> Result<()> {
    let retired = mission_id.is_some_and(|mission| {
        RETIRED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(mission)
    });
    if retired {
        return Err(AppError::Validation(
            "this Space or file was removed; its work stops here".into(),
        ));
    }
    Ok(())
}

/// Loads the missions retired before this start into the set [`ensure_live`] checks.
pub async fn load_retired(pool: &SqlitePool) -> Result<()> {
    let retired: Vec<String> =
        sqlx::query_scalar("SELECT mission_id FROM mission_folders WHERE folder = ''")
            .fetch_all(pool)
            .await?;
    RETIRED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .extend(retired);
    Ok(())
}

/// Runs `work` until it finishes or `mission_id` is retired, checking every 250 ms. Dropping the
/// work kills a shell's process group, so a command already running stops with its mission.
pub async fn until_retired<T>(
    mission_id: Option<&str>,
    work: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let Some(mission) = mission_id else {
        return work.await;
    };
    tokio::pin!(work);
    loop {
        tokio::select! {
            done = &mut work => return done,
            _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => {
                ensure_live(Some(mission))?;
            }
        }
    }
}

/// The folder `mission_id` is pinned to, if any. A pinned folder that no longer exists fails, so
/// the turn stops instead of running unfenced.
pub async fn folder_for(pool: &SqlitePool, mission_id: Option<&str>) -> Result<Option<PathBuf>> {
    let Some(mission_id) = mission_id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let folder: Option<String> =
        sqlx::query_scalar("SELECT folder FROM mission_folders WHERE mission_id = ?1")
            .bind(mission_id)
            .fetch_optional(pool)
            .await?;
    let Some(folder) = folder else {
        return Ok(None);
    };
    if desktop_mission(Some(mission_id)) || folder.is_empty() {
        return Err(AppError::Validation(
            "this Space or file was removed; its work stops here".into(),
        ));
    }
    let canonical = Path::new(&folder).canonicalize().map_err(|error| {
        AppError::Validation(format!(
            "this mission's Space folder `{folder}` is not available: {error}"
        ))
    })?;
    // The folder was stored canonical. A turn can replace it, or a folder above it that it may
    // write, with a link elsewhere; following that link would move the fence there.
    if canonical != Path::new(&folder) {
        return Err(AppError::Validation(format!(
            "this mission's Space folder `{folder}` now leads to `{}`; its work stops here",
            canonical.display()
        )));
    }
    Ok(Some(canonical))
}

/// Refuses a write to `target` (already resolved) outside a pinned `folder` and the temp
/// directories. Used by the in-process file tools, which do not run under the shell fence.
pub fn check_write(folder: &Path, target: &Path) -> Result<()> {
    let resolved = resolve_existing_prefix(target);
    if let Ok(relative) = resolved.strip_prefix(folder) {
        if touches_git_dir(relative) {
            return Err(AppError::Validation(format!(
                "`{}` is inside a `.git` folder; bots on a Space mission do not write git internals",
                target.display()
            )));
        }
        return Ok(());
    }
    if crate::shell_runner::temp_roots()
        .iter()
        .any(|root| resolved.starts_with(root))
    {
        return Ok(());
    }
    Err(AppError::Validation(format!(
        "`{}` is outside this mission's Space folder `{}`; write inside it",
        target.display(),
        folder.display()
    )))
}

/// Whether `rel` (relative to the mission's folder) goes through a `.git` entry, in any case.
fn touches_git_dir(rel: &Path) -> bool {
    rel.components().any(|part| {
        part.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(".git")
    })
}

/// `path` with its longest existing ancestor canonicalized, so a symlink inside the folder that
/// points elsewhere, or a `/tmp` alias, is judged by where it really leads.
fn resolve_existing_prefix(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        if let Ok(canonical) = current.canonicalize() {
            return rest
                .into_iter()
                .rev()
                .fold(canonical, |acc, part| acc.join(part));
        }
        match (current.parent(), current.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                current = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

#[cfg(test)]
#[path = "mission_folders_tests.rs"]
mod tests;

pub(crate) fn desktop_mission(id: Option<&str>) -> bool {
    id.is_some_and(|id| id.starts_with("space-file-"))
}
