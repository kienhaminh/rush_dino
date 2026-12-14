//! One-time migration of files owned by bots whose database identities changed.
//!
//! The database migration records only pre-existing accounts in `bot_file_rekeys`.
//! Keep those rows until every file operation has succeeded so startup can retry.

use std::{
    fs,
    io::Write,
    path::{Component, Path},
};

use sqlx::SqlitePool;

use crate::{AppError, Result};

/// Move legacy bot-owned files before loading credentials or starting workers.
/// The caller must hold the server home lock for the duration of startup.
pub async fn migrate(home: &Path, pool: &SqlitePool) -> Result<()> {
    let mappings: Vec<(String, String)> =
        sqlx::query_as("SELECT old_id, new_id FROM bot_file_rekeys ORDER BY old_id")
            .fetch_all(pool)
            .await?;
    if mappings.is_empty() {
        return Ok(());
    }
    for (old, new) in &mappings {
        validate_component(old)?;
        validate_component(new)?;
        if old != new && mappings.iter().any(|(other, _)| other == new) {
            return Err(AppError::Conflict(
                "bot file migration has overlapping old and new identities".into(),
            ));
        }
    }
    // Config writers use the same lock. The file may contain unknown future fields,
    // so transform TOML values instead of deserializing into CredentialsConfig.
    let credentials = home.join("credentials.toml");
    let _lock = crate::config::lock_config(&home.join("config.toml"))?;
    rekey_credentials(&credentials, &mappings)?;
    for root in [home.join("agents"), home.join("memory").join("agents")] {
        check_directory_chain(home, &root)?;
        for (old, new) in &mappings {
            if old == new {
                continue;
            }
            let source = root.join(old);
            let destination = root.join(new);
            let source_metadata = metadata(&source)?;
            let destination_metadata = metadata(&destination)?;
            if source_metadata
                .as_ref()
                .is_some_and(|m| !m.file_type().is_dir())
                || destination_metadata
                    .as_ref()
                    .is_some_and(|m| !m.file_type().is_dir())
            {
                return Err(AppError::Conflict(format!(
                    "bot file migration requires real directories: {}",
                    root.display()
                )));
            }
            match (source_metadata, destination_metadata) {
                (Some(_), Some(_)) => {
                    return Err(AppError::Conflict(format!(
                        "bot file migration destination already exists: {}",
                        destination.display()
                    )))
                }
                (Some(_), None) => fs::rename(source, destination)?,
                _ => {}
            }
        }
    }
    sqlx::query("DELETE FROM bot_file_rekeys")
        .execute(pool)
        .await?;
    Ok(())
}

fn validate_component(value: &str) -> Result<()> {
    let mut parts = Path::new(value).components();
    if !matches!(parts.next(), Some(Component::Normal(_)))
        || parts.next().is_some()
        || value.contains(['/', '\\'])
    {
        return Err(AppError::Validation(
            "invalid bot file migration identity".into(),
        ));
    }
    Ok(())
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn check_directory_chain(home: &Path, root: &Path) -> Result<()> {
    let mut path = home.to_path_buf();
    for part in root
        .strip_prefix(home)
        .map_err(|_| AppError::Validation("invalid bot file root".into()))?
        .components()
    {
        path.push(part);
        if let Some(m) = metadata(&path)? {
            if !m.file_type().is_dir() {
                return Err(AppError::Conflict(format!(
                    "bot file migration root is not a real directory: {}",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

fn rekey_credentials(path: &Path, mappings: &[(String, String)]) -> Result<()> {
    let Some(meta) = metadata(path)? else {
        return Ok(());
    };
    if !meta.file_type().is_file() {
        return Err(AppError::Conflict(
            "credentials file is not a regular file".into(),
        ));
    }
    let raw = fs::read_to_string(path)?;
    let mut value: toml::Value = toml::from_str(&raw).map_err(|e| {
        AppError::Validation(format!("cannot parse credentials for bot migration: {e}"))
    })?;
    let table = value
        .as_table_mut()
        .ok_or_else(|| AppError::Validation("credentials must be a TOML table".into()))?;
    let mut changed = false;
    if let Some((_, main_id)) = mappings.iter().find(|(old, _)| old == "main") {
        if let Some(legacy) = table.remove("telegram_bot_token") {
            changed = true;
            if let Some(token) = legacy.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                let tokens = table
                    .entry("telegram_bot_tokens")
                    .or_insert_with(|| toml::Value::Table(Default::default()))
                    .as_table_mut()
                    .ok_or_else(|| {
                        AppError::Validation("telegram_bot_tokens must be a table".into())
                    })?;
                if !tokens.contains_key("main") && !tokens.contains_key(main_id) {
                    tokens.insert("main".into(), toml::Value::String(token.into()));
                }
            } else if !legacy.is_str() {
                return Err(AppError::Validation(
                    "telegram_bot_token must be a string".into(),
                ));
            }
        }
    }
    if let Some(tokens) = table.get_mut("telegram_bot_tokens") {
        let tokens = tokens
            .as_table_mut()
            .ok_or_else(|| AppError::Validation("telegram_bot_tokens must be a table".into()))?;
        for (old, new) in mappings {
            if old == new {
                continue;
            }
            if let Some(token) = tokens.get(old).cloned() {
                if tokens.contains_key(new) {
                    return Err(AppError::Conflict(format!(
                        "Telegram credential migration destination already exists for bot {new}"
                    )));
                }
                tokens.remove(old);
                tokens.insert(new.clone(), token);
                changed = true;
            }
        }
    }
    if changed {
        let serialized = toml::to_string(&value).map_err(|e| {
            AppError::Validation(format!(
                "cannot serialize credentials for bot migration: {e}"
            ))
        })?;
        let temp = path.with_extension(format!("{:032x}.tmp", rand::random::<u128>()));
        let result = (|| -> Result<()> {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            #[cfg(windows)]
            crate::windows_permissions::credential_file_options(&mut options);
            let mut file = options.open(&temp)?;
            #[cfg(windows)]
            crate::windows_permissions::secure_file(&file)?;
            file.write_all(serialized.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    async fn fixture() -> (TempDir, SqlitePool) {
        let dir = tempfile::tempdir().unwrap();
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE bot_file_rekeys (old_id TEXT PRIMARY KEY, new_id TEXT UNIQUE NOT NULL)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO bot_file_rekeys VALUES ('main', 'uuid-main'), ('writer', 'uuid-writer')",
        )
        .execute(&pool)
        .await
        .unwrap();
        (dir, pool)
    }

    #[tokio::test]
    async fn migrates_files_and_tokens_once_preserving_unrelated_fields() {
        let (home, pool) = fixture().await;
        fs::create_dir_all(home.path().join("agents/writer/workspace")).unwrap();
        fs::write(home.path().join("agents/writer/workspace/note"), "mine").unwrap();
        fs::create_dir_all(home.path().join("memory/agents/main")).unwrap();
        fs::write(home.path().join("memory/agents/main/tasks.md"), "old").unwrap();
        fs::write(home.path().join("credentials.toml"), "telegram_bot_token = 'legacy'\nfuture_field = 'kept'\n[telegram_bot_tokens]\nwriter = 'writer-token'\nother = 'other-token'\n").unwrap();
        migrate(home.path(), &pool).await.unwrap();
        assert_eq!(
            fs::read_to_string(home.path().join("agents/uuid-writer/workspace/note")).unwrap(),
            "mine"
        );
        assert!(home
            .path()
            .join("memory/agents/uuid-main/tasks.md")
            .exists());
        let value: toml::Value =
            toml::from_str(&fs::read_to_string(home.path().join("credentials.toml")).unwrap())
                .unwrap();
        assert_eq!(value["future_field"].as_str(), Some("kept"));
        assert_eq!(
            value["telegram_bot_tokens"]["uuid-main"].as_str(),
            Some("legacy")
        );
        assert_eq!(
            value["telegram_bot_tokens"]["uuid-writer"].as_str(),
            Some("writer-token")
        );
        assert_eq!(
            value["telegram_bot_tokens"]["other"].as_str(),
            Some("other-token")
        );
        assert!(value.get("telegram_bot_token").is_none());
        assert!(value["telegram_bot_tokens"].get("writer").is_none());
        // A new bot reusing the old slug is never touched on subsequent starts.
        fs::create_dir(home.path().join("agents/writer")).unwrap();
        migrate(home.path(), &pool).await.unwrap();
        assert!(home.path().join("agents/writer").is_dir());
    }

    #[tokio::test]
    async fn collision_fails_without_losing_data_and_retry_finishes() {
        let (home, pool) = fixture().await;
        fs::create_dir_all(home.path().join("agents/main")).unwrap();
        fs::create_dir_all(home.path().join("agents/writer")).unwrap();
        fs::create_dir_all(home.path().join("agents/uuid-writer")).unwrap();
        fs::write(
            home.path().join("credentials.toml"),
            "[telegram_bot_tokens]\nmain = 'token'\n",
        )
        .unwrap();
        assert!(migrate(home.path(), &pool).await.is_err());
        assert!(home.path().join("agents/uuid-main").is_dir());
        assert!(home.path().join("agents/writer").is_dir());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM bot_file_rekeys")
                .fetch_one(&pool)
                .await
                .unwrap(),
            2
        );
        fs::remove_dir(home.path().join("agents/uuid-writer")).unwrap();
        migrate(home.path(), &pool).await.unwrap();
        assert!(home.path().join("agents/uuid-writer").is_dir());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_symlinked_directories() {
        use std::os::unix::fs::symlink;
        let (home, pool) = fixture().await;
        let elsewhere = tempfile::tempdir().unwrap();
        symlink(elsewhere.path(), home.path().join("agents")).unwrap();
        assert!(migrate(home.path(), &pool).await.is_err());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM bot_file_rekeys")
                .fetch_one(&pool)
                .await
                .unwrap(),
            2
        );
    }

    #[tokio::test]
    async fn conflicting_tokens_are_not_overwritten() {
        let (home, pool) = fixture().await;
        let path = home.path().join("credentials.toml");
        let raw = "[telegram_bot_tokens]\nmain = 'old'\nuuid-main = 'new'\n";
        fs::write(&path, raw).unwrap();
        assert!(migrate(home.path(), &pool).await.is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), raw);
    }
}
