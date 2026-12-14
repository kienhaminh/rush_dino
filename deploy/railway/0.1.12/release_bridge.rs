pub use rushdino_common::{config, error, AppError, Result};
use rushdino_common::{db, server_lifetime};
use sqlx::SqlitePool;
use std::{fs, path::Path};
#[path = "bridge/src/bot_files.rs"]
mod files;
#[allow(dead_code)]
#[path = "bridge/src/db.rs"]
mod old;
type Res<T> = std::result::Result<T, Box<dyn std::error::Error>>;
async fn counts(p: &SqlitePool) -> Res<(i64, i64, i64, i64)> {
    Ok(sqlx::query_as("SELECT (SELECT count(*) FROM bots),(SELECT count(*) FROM conversations),(SELECT count(*) FROM messages),(SELECT count(*) FROM bot_telegram_connections)").fetch_one(p).await?)
}
async fn close(p: SqlitePool) -> Res<()> {
    let (busy, _, _): (i64, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)")
        .fetch_one(&p)
        .await?;
    p.close().await;
    if busy != 0 {
        return Err("busy".into());
    }
    Ok(())
}
async fn run(home: &Path) -> Res<()> {
    let live = home.join("data.db");
    if !live.exists() {
        return Ok(());
    }
    let _server = server_lifetime::lock_home(home)?;
    let _config = config::lock_config(&home.join("config.toml"))?;
    let pool = db::init_pool(&live).await?;
    let v: Option<i64> = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(&pool)
        .await?;
    if v == Some(db::latest_schema_version()) {
        pool.close().await;
        return Ok(());
    }
    if v != Some(20261215100700) {
        return Err("not 0.1.11".into());
    }
    let stats = counts(&pool).await?;
    if sqlx::query("SELECT 1 FROM dream_judge_retries WHERE stage='team_recheck' LIMIT 1")
        .fetch_optional(&pool)
        .await?
        .is_some()
    {
        return Err("pending review".into());
    }
    close(pool).await?;
    let b = home.join("service/before-release-20261216");
    fs::create_dir_all(&b)?;
    let creds = home.join("credentials.toml");
    for name in ["data.db", "credentials.toml"] {
        let src = home.join(name);
        let out = b.join(name);
        if src.exists() && !out.exists() {
            if !src.symlink_metadata()?.is_file() {
                return Err("invalid file".into());
            }
            let tmp = b.join(format!("{}.part", name));
            fs::copy(&src, &tmp)?;
            fs::File::open(&tmp)?.sync_all()?;
            fs::rename(tmp, out)?;
        }
    }
    let stage = tempfile::tempdir_in(home)?;
    let work = stage.path();
    let next = work.join("data.db");
    fs::copy(&live, &next)?;
    if creds.exists() {
        fs::copy(&creds, work.join("credentials.toml"))?;
    }
    old::migrate_copy(&next).await?;
    let p = db::init_pool(&next).await?;
    let mappings: Vec<(String, String)> =
        sqlx::query_as("SELECT old_id,new_id FROM bot_file_rekeys")
            .fetch_all(&p)
            .await?;
    files::migrate(work, &p).await?;
    let mut moves = Vec::new();
    for root in ["agents", "memory/agents"] {
        let root = home.join(root);
        if root.is_symlink() || root.parent().unwrap().is_symlink() {
            return Err("invalid root".into());
        }
        for (from, to) in &mappings {
            let src = root.join(from);
            let dst = root.join(to);
            if src.is_symlink()
                || dst.is_symlink()
                || src.exists() && (!src.is_dir() || dst.exists())
            {
                return Err("file collision".into());
            }
            if src.exists() {
                moves.push((src, dst));
            }
        }
    }
    let keys = config::CredentialsConfig::load_from_path(&work.join("credentials.toml"))?;
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT agent_id FROM bot_telegram_connections WHERE enabled=1")
            .fetch_all(&p)
            .await?;
    if !ids.iter().all(|id| {
        keys.telegram_bot_tokens
            .get(id)
            .is_some_and(|s| !s.is_empty())
    }) {
        return Err("missing key".into());
    }
    let fresh = SqlitePool::connect("sqlite::memory:").await?;
    db::run_migrations(&fresh).await?;
    let (version, sum): (i64, Vec<u8>) =
        sqlx::query_as("SELECT version,checksum FROM _sqlx_migrations")
            .fetch_one(&fresh)
            .await?;
    sqlx::query("DROP TABLE bot_file_rekeys")
        .execute(&p)
        .await?;
    async fn schema(pool: &SqlitePool) -> Res<Vec<(String, String, String)>> {
        let mut rows:Vec<(String,String,String)>=sqlx::query_as("SELECT type,name,sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*' ORDER BY type,name").fetch_all(pool).await?;
        for (_, _, sql) in &mut rows {
            *sql = sql
                .lines()
                .filter(|line| !line.trim_start().starts_with("--"))
                .flat_map(str::chars)
                .filter(|c| !c.is_whitespace())
                .collect();
        }
        Ok(rows)
    }
    let a = schema(&fresh).await?;
    let z = schema(&p).await?;
    if a != z {
        return Err("schema mismatch".into());
    }
    sqlx::query("DELETE FROM _sqlx_migrations")
        .execute(&p)
        .await?;
    sqlx::query("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(?,'initial',1,?,0)").bind(version).bind(sum).execute(&p).await?;
    if stats != counts(&p).await?
        || sqlx::query_scalar::<_, String>("pragma integrity_check")
            .fetch_one(&p)
            .await?
            != "ok"
        || sqlx::query("pragma foreign_key_check")
            .fetch_optional(&p)
            .await?
            .is_some()
    {
        return Err("integrity".into());
    }
    close(p).await?;
    db::migrate_copy(&next).await?;
    for f in [home.join("data.db-wal"), work.join("data.db-wal")] {
        if f.exists() && f.metadata()?.len() > 0 {
            return Err("wal".into());
        }
    }
    fs::write(b.join("bot-mapping.json"), serde_json::to_vec(&mappings)?)?;
    fs::File::open(&b)?.sync_all()?;
    for (src, dst) in &moves {
        fs::rename(src, dst)?;
    }
    if creds.exists() {
        fs::rename(work.join("credentials.toml"), creds)?;
    }
    for name in ["data.db-wal", "data.db-shm"] {
        let f = home.join(name);
        if f.exists() {
            fs::rename(f, work.join(format!("original-{name}")))?;
        }
    }
    fs::rename(next, live)?;
    fs::File::open(home)?.sync_all()?;
    println!("RushDino release migration verified: bots={} conversations={} messages={} telegram={} directory_moves={} schema={}",stats.0,stats.1,stats.2,stats.3,moves.len(),version);
    Ok(())
}
#[tokio::main]
async fn main() {
    if let Err(e) = run(Path::new(&std::env::var("RUSHDINO_HOME").unwrap())).await {
        if let Some(reason) = e.downcast_ref::<std::io::Error>() {
            eprintln!("Migration I/O: {:?}", reason.kind());
        } else {
            eprintln!("Migration could not validate or upgrade the database and files");
        }
        std::process::exit(1);
    }
}
