//! Shared mission cleanup for Spaces that pin folders and own background processes.

use rushdino_agent::background_processes::BackgroundProcesses;
use rushdino_common::Result;
use sqlx::SqlitePool;

/// Retires `mission_id` and stops any background processes started inside it.
pub(crate) async fn retire_mission(
    pool: &SqlitePool,
    background_processes: &BackgroundProcesses,
    mission_id: &str,
) -> Result<()> {
    rushdino_agent::mission_folders::retire_and_stop(pool, background_processes, mission_id)
        .await?;
    Ok(())
}
