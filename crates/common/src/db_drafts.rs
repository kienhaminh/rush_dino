//! Migrations a development build applied while their file was still a draft.
//!
//! sqlx refuses a database whose recorded checksum differs from the migration this build embeds,
//! and a migration that has shipped never changes. A database that ran a known draft is brought
//! to the shipped schema here, with its rows, and then records the shipped checksum, so the
//! migrator accepts it. An unknown checksum is left for sqlx to refuse.

use sqlx::{Executor, SqliteConnection, SqlitePool};

use super::{migrations_tracked, MIGRATOR};
use crate::error::Result;

/// `migrations/20261210141000_bot_personal_lessons.sql`.
pub(super) const PERSONAL_LESSONS_VERSION: i64 = 20261210141000;

/// Drafts of `20261210141000_bot_personal_lessons.sql` that development builds applied on
/// 2026-12-10 before the file was committed, oldest first. None has `search_text`; the earlier
/// ones also lack the lesson a processed exchange links to, the failure table, or the foreign
/// keys to `bots`.
pub(super) const PERSONAL_LESSONS_DRAFTS: [&str; 4] = [
    "17c9b2bf60a93c8b8ac6c0028540ff11e81d960b14421b4a07f0f9c5d832e37ad293f7af93c9a92e40ea665bfc5a2b02",
    "4cd17e84990f71feba7bd0925ff3810af463c185d6dc209a1742e123abd0ddc6fad6613935b0099ae3f4328424973f65",
    "bced0753625ab227114e758a3a461e586fe2ed71395e5b6cc97c12002e336b807c0972296c90cc532f70925f9d78e125",
    "4135386a010853d2868e5715af21d93e6b50cac9fa6dd49b8b1dd0805df510f5ea3a5276d2b2f7ca06480724cb72a1ac",
];

/// A database that recorded a draft of the personal-lessons migration and nothing after it gets
/// the shipped tables with its rows, and the shipped checksum, in one transaction. Rows of bots
/// that no longer exist are dropped, as the shipped foreign keys would have.
pub(super) async fn heal_personal_lessons_draft(pool: &SqlitePool) -> Result<()> {
    if !migrations_tracked(pool).await? {
        return Ok(());
    }
    let shipped = MIGRATOR
        .iter()
        .find(|migration| migration.version == PERSONAL_LESSONS_VERSION)
        .expect("the personal-lessons migration is embedded");
    let recorded: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT checksum FROM _sqlx_migrations WHERE version = ? AND success = 1",
    )
    .bind(PERSONAL_LESSONS_VERSION)
    .fetch_optional(pool)
    .await?;
    if !recorded
        .is_some_and(|recorded| PERSONAL_LESSONS_DRAFTS.contains(&hex::encode(recorded).as_str()))
    {
        return Ok(());
    }
    // A later migration was built on the draft tables; rebuilding them would drop its triggers.
    let later: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM _sqlx_migrations WHERE version > ?)")
            .bind(PERSONAL_LESSONS_VERSION)
            .fetch_one(pool)
            .await?;
    if later {
        return Ok(());
    }

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let lessons: Vec<(String, String, String)> =
        sqlx::query_as("SELECT bot_id, lesson, created_at FROM bot_personal_lessons")
            .fetch_all(&mut *tx)
            .await?;
    let linked = has_column(&mut tx, "bot_experience_processed", "lesson").await?;
    let processed_lesson = if linked { "lesson" } else { "NULL" };
    sqlx::query(&format!(
        "CREATE TEMP TABLE draft_experience_processed AS \
         SELECT bot_id, request_id, processed_at, {processed_lesson} AS lesson \
         FROM bot_experience_processed"
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "CREATE TEMP TABLE draft_experience_failures \
         (bot_id TEXT NOT NULL, request_id TEXT NOT NULL, retry_after TEXT NOT NULL)",
    )
    .execute(&mut *tx)
    .await?;
    if has_table(&mut tx, "bot_experience_failures").await? {
        sqlx::query(
            "INSERT INTO draft_experience_failures (bot_id, request_id, retry_after) \
             SELECT bot_id, request_id, retry_after FROM bot_experience_failures",
        )
        .execute(&mut *tx)
        .await?;
    }

    // Children first: a processed exchange may refer to a lesson.
    for table in [
        "bot_experience_failures",
        "bot_experience_processed",
        "bot_personal_lessons",
    ] {
        sqlx::query(&format!("DROP TABLE IF EXISTS {table}"))
            .execute(&mut *tx)
            .await?;
    }
    // As sqlx runs a migration: one call, every statement of the file.
    (&mut *tx).execute(shipped.sql.as_ref()).await?;

    for (bot_id, lesson, created_at) in &lessons {
        // The same folding `experience::save` stores, Unicode-aware unlike SQLite's lower().
        sqlx::query(
            "INSERT INTO bot_personal_lessons (bot_id, lesson, search_text, created_at) \
             SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM bots WHERE id = ?1)",
        )
        .bind(bot_id)
        .bind(lesson)
        .bind(lesson.to_lowercase())
        .bind(created_at)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "INSERT INTO bot_experience_processed (bot_id, request_id, processed_at, lesson) \
         SELECT d.bot_id, d.request_id, d.processed_at, \
                (SELECT l.lesson FROM bot_personal_lessons l \
                 WHERE l.bot_id = d.bot_id AND l.lesson = d.lesson) \
         FROM draft_experience_processed d \
         WHERE EXISTS (SELECT 1 FROM bots WHERE id = d.bot_id)",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO bot_experience_failures (bot_id, request_id, retry_after) \
         SELECT d.bot_id, d.request_id, d.retry_after FROM draft_experience_failures d \
         WHERE EXISTS (SELECT 1 FROM bots WHERE id = d.bot_id)",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query("DROP TABLE temp.draft_experience_processed")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DROP TABLE temp.draft_experience_failures")
        .execute(&mut *tx)
        .await?;

    sqlx::query("UPDATE _sqlx_migrations SET checksum = ? WHERE version = ?")
        .bind(shipped.checksum.as_ref())
        .bind(PERSONAL_LESSONS_VERSION)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    tracing::info!(
        version = PERSONAL_LESSONS_VERSION,
        lessons = lessons.len(),
        "brought a draft of the personal-lessons migration to its shipped schema"
    );
    Ok(())
}

async fn has_table(conn: &mut SqliteConnection, table: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE type = 'table' AND name = ?)",
    )
    .bind(table)
    .fetch_one(conn)
    .await?)
}

async fn has_column(conn: &mut SqliteConnection, table: &str, column: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)")
            .bind(table)
            .bind(column)
            .fetch_one(conn)
            .await?,
    )
}

#[cfg(test)]
#[path = "db_drafts_tests.rs"]
mod tests;
