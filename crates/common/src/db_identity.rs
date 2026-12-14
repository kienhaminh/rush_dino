//! SQLite must rekey all references and their parent rows in the same transaction.
//! Schema migration history is recorded only when that transaction commits.
use super::{bot_refs, migrations_tracked, pre_identity_schema, MIGRATOR};
use crate::{AppError, Result};
use sqlx::{Executor, SqlitePool};

pub(super) const VERSION: i64 = 20261215100800;

pub(super) async fn upgrade(pool: &SqlitePool) -> Result<()> {
    if migrations_tracked(pool).await? && applied(pool).await? {
        return Ok(());
    }
    pre_identity_schema().run(pool).await?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if applied(&mut *tx).await? {
        tx.commit().await?;
        return Ok(());
    }
    tx.execute("PRAGMA defer_foreign_keys=ON").await?;
    tx.execute("CREATE TEMP TABLE bot_rekey(old_id TEXT PRIMARY KEY, new_id TEXT NOT NULL UNIQUE, created_at TEXT NOT NULL)").await?;
    tx.execute("INSERT INTO bot_rekey SELECT id,account_id,created_at FROM bots")
        .await?;
    let ids: Vec<String> = sqlx::query_scalar("SELECT new_id FROM bot_rekey")
        .fetch_all(&mut *tx)
        .await?;
    for id in ids {
        if uuid::Uuid::try_parse(&id).is_err() {
            return Err(AppError::Validation(
                "Cannot migrate an invalid bot account UUID".into(),
            ));
        }
    }
    // Re-keying is not an application event. Suppress feed/queue side effects and
    // append-only guards for this atomic transition, then restore their definitions.
    let triggers: Vec<(String, String)> =
        sqlx::query_as("SELECT name,sql FROM sqlite_schema WHERE type='trigger' ORDER BY rowid")
            .fetch_all(&mut *tx)
            .await?;
    for (name, _) in &triggers {
        let drop = format!("DROP TRIGGER \"{}\"", name.replace('"', "\"\""));
        tx.execute(drop.as_str()).await?;
    }
    bot_refs::rekey(&mut tx).await?;
    let migration = MIGRATOR
        .iter()
        .find(|m| m.version == VERSION)
        .expect("UUID migration embedded");
    tx.execute(migration.sql.as_ref()).await?;
    // Keep the original projections, changing only the role predicate.
    for name in [
        "operator_chat_dialogue",
        "bot_experience_signals",
        "dream_skill_support",
    ] {
        let view: String =
            sqlx::query_scalar("SELECT sql FROM sqlite_schema WHERE type='view' AND name=?")
                .bind(name)
                .fetch_one(&mut *tx)
                .await?;
        tx.execute(format!("DROP VIEW {name}").as_str()).await?;
        tx.execute(with_primary(&view).as_str()).await?;
    }
    for (name, sql) in triggers {
        if name == "bots_assign_account_id" {
            continue;
        }
        let sql = if matches!(
            name.as_str(),
            "desktop_peer_history" | "telegram_dm_peer_history"
        ) {
            with_primary(&sql)
        } else {
            sql
        };
        tx.execute(sql.as_str()).await?;
    }
    tx.execute("DROP TABLE bot_rekey").await?;
    if sqlx::query("PRAGMA foreign_key_check")
        .fetch_optional(&mut *tx)
        .await?
        .is_some()
    {
        return Err(AppError::Validation(
            "Inconsistent links after bot UUID migration".into(),
        ));
    }
    sqlx::query("INSERT INTO _sqlx_migrations (version,description,success,checksum,execution_time) VALUES (?,?,1,?,0)")
        .bind(VERSION).bind(migration.description.as_ref()).bind(migration.checksum.as_ref()).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

async fn applied<'a>(conn: impl sqlx::Executor<'a, Database = sqlx::Sqlite>) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM _sqlx_migrations WHERE version=? AND success=1)",
    )
    .bind(VERSION)
    .fetch_one(conn)
    .await?)
}

fn with_primary(sql: &str) -> String {
    sql.replace("b.id='main'", "b.is_main=1")
        .replace(
            "t.agent_id='main'",
            "t.agent_id=(SELECT id FROM bots WHERE is_main=1)",
        )
        .replace("<> 'main'", "<> (SELECT id FROM bots WHERE is_main=1)")
}
