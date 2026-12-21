//! Durable journal for installed skill changes. A pending transition is replayed only
//! when the file still matches one of its two recorded images.
use std::{
    io::Write,
    path::{Path, PathBuf},
};

use chrono::Utc;
use rushdino_common::{digest::sha256_hex, AppError, Result};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use super::{
    sim::{self, NewSimEntry},
    skill_proposals,
};

fn conflict(message: &str) -> AppError {
    AppError::Conflict(message.into())
}

// Reject links at every user-controlled component. Never create directories here.
fn checked_path(home: &Path, skill: &str) -> Result<PathBuf> {
    if skill.is_empty()
        || skill.starts_with('.')
        || skill.contains("..")
        || skill.contains(['/', '\\'])
        || skill.chars().any(char::is_control)
    {
        return Err(conflict("invalid skill name"));
    }
    let skills = home.join("skills");
    let dir = skills.join(skill);
    let path = dir.join("SKILL.md");
    for (part, directory) in [(&skills, true), (&dir, true), (&path, false)] {
        let meta =
            std::fs::symlink_metadata(part).map_err(|_| conflict("skill path is unavailable"))?;
        if meta.file_type().is_symlink()
            || (directory && !meta.is_dir())
            || (!directory && !meta.is_file())
        {
            return Err(conflict(
                "skill path contains a link or unexpected file type",
            ));
        }
    }
    Ok(path)
}

fn checked_new_path(home: &Path, skill: &str) -> Result<PathBuf> {
    rushdino_common::skill_format::validate_name(skill)
        .map_err(|e| conflict(&format!("invalid skill name: {e}")))?;
    let skills = home.join("skills");
    if let Ok(meta) = std::fs::symlink_metadata(&skills) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(conflict("skills directory is not a regular directory"));
        }
    }
    let dir = skills.join(skill);
    if let Ok(meta) = std::fs::symlink_metadata(&dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(conflict(
                "skill directory contains a link or unexpected file type",
            ));
        }
    }
    let path = dir.join("SKILL.md");
    if std::fs::symlink_metadata(&path).is_ok() {
        return Err(conflict("skill already exists on disk"));
    }
    Ok(path)
}

fn write_new_atomic(home: &Path, skill: &str, content: &[u8]) -> Result<()> {
    let path = checked_new_path(home, skill)?;
    let dir = path
        .parent()
        .ok_or_else(|| conflict("skill directory is unavailable"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".SKILL.md.tmp.{}", Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(content)?;
        file.sync_all()?;
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(conflict("skill already exists on disk"));
        }
        std::fs::rename(&tmp, &path)?;
        std::fs::File::open(dir)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

pub(super) fn read_image(home: &Path, skill: &str) -> Result<Vec<u8>> {
    let path = checked_path(home, skill)?;
    let bytes = std::fs::read(path).map_err(|_| conflict("skill base is unavailable"))?;
    if bytes.len() > 32_768 {
        return Err(conflict("skill exceeds size limit"));
    }
    Ok(bytes)
}

fn replace(home: &Path, skill: &str, expected: &[u8], desired: &[u8]) -> Result<()> {
    let path = checked_path(home, skill)?;
    let dir = path
        .parent()
        .ok_or_else(|| conflict("skill directory is unavailable"))?;
    let tmp = dir.join(format!(".SKILL.md.tmp.{}", Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(desired)?;
        file.sync_all()?;
        // Preserve the original file mode instead of silently replacing it with defaults.
        std::fs::set_permissions(&tmp, std::fs::metadata(&path)?.permissions())?;
        if read_image(home, skill)? != expected {
            return Err(conflict("skill changed during version transition"));
        }
        std::fs::rename(&tmp, &path)?;
        std::fs::File::open(dir)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Begin a journaled activation. The journal is committed before the file changes.
pub(super) async fn activate(pool: &SqlitePool, home: &Path, proposal_id: &str) -> Result<()> {
    activate_inner(pool, home, proposal_id, false).await
}

/// Activate only while the automatic learning gate remains eligible.
pub(super) async fn activate_automatic(
    pool: &SqlitePool,
    home: &Path,
    proposal_id: &str,
) -> Result<()> {
    activate_inner(pool, home, proposal_id, true).await
}

async fn activate_inner(
    pool: &SqlitePool,
    home: &Path,
    proposal_id: &str,
    automatic: bool,
) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if automatic && !super::learning::eligible(tx.as_mut(), proposal_id).await? {
        return Err(conflict("automatic skill activation is no longer eligible"));
    }
    let row = sqlx::query("SELECT * FROM dream_skill_proposals WHERE id=?1")
        .bind(proposal_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("skill proposal".into()))?;
    let status: String = row.try_get("status")?;
    if !matches!(status.as_str(), "proposed" | "acknowledged") {
        return Err(conflict("skill proposal cannot be applied"));
    }
    let skill: String = row.try_get("skill")?;
    let base_hash: String = row.try_get("base_hash")?;
    let candidate: String = row.try_get("candidate")?;
    if candidate.len() > 32_768 {
        return Err(conflict("candidate exceeds size limit"));
    }
    rushdino_common::skill_format::parse_installed(&skill, &candidate)
        .map_err(|e| AppError::Conflict(format!("candidate skill is invalid: {e}")))?;
    let (before, stored_before_hash) = if base_hash.is_empty() {
        if automatic {
            return Err(conflict("new playbook proposals require manual approval"));
        }
        let _ = checked_new_path(home, &skill)?;
        (Vec::new(), sha256_hex(b""))
    } else {
        let before = read_image(home, &skill)?;
        if sha256_hex(&before) != base_hash {
            return Err(conflict("skill base changed since proposal"));
        }
        let base =
            std::str::from_utf8(&before).map_err(|_| conflict("skill base is not valid UTF-8"))?;
        if !skill_proposals::invariants_preserved(base, &candidate) {
            return Err(conflict(
                "candidate modifies or removes the skill Invariants section",
            ));
        }
        if !skill_proposals::playbook_frontmatter_preserved(&skill, base, &candidate) {
            return Err(conflict(
                "candidate modifies or removes playbook frontmatter metadata",
            ));
        }
        (before, base_hash)
    };
    let now = Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO dream_skill_versions(proposal_id,skill,before_content,after_content,before_hash,after_hash,automatic,state,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,'activating',?8,?8)")
        .bind(proposal_id).bind(&skill).bind(&before).bind(candidate.as_bytes()).bind(&stored_before_hash).bind(sha256_hex(candidate.as_bytes())).bind(automatic).bind(now).execute(&mut *tx).await?;
    tx.commit().await?;
    finish(pool, home, proposal_id, false).await
}

/// Restore the before image only if the installed file still matches this version.
pub(super) async fn rollback(pool: &SqlitePool, home: &Path, proposal_id: &str) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = sqlx::query(
        "SELECT skill,after_content,state FROM dream_skill_versions WHERE proposal_id=?1",
    )
    .bind(proposal_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound("skill version".into()))?;
    let state: String = row.try_get("state")?;
    if state != "active" {
        return Err(conflict("skill version is not active"));
    }
    let skill: String = row.try_get("skill")?;
    let after: Vec<u8> = row.try_get("after_content")?;
    if read_image(home, &skill)? != after {
        return Err(conflict("skill changed since activation"));
    }
    sqlx::query(
        "UPDATE dream_skill_versions SET state='rolling_back',updated_at=?2 WHERE proposal_id=?1",
    )
    .bind(proposal_id)
    .bind(Utc::now().to_rfc3339())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    finish(pool, home, proposal_id, false).await
}

/// Complete interrupted transitions; refuse to overwrite an independently edited file.
pub(super) async fn recover(pool: &SqlitePool, home: &Path) -> Result<()> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT proposal_id FROM dream_skill_versions WHERE state IN ('activating','rolling_back') ORDER BY created_at").fetch_all(pool).await?;
    let mut failure = None;
    for id in ids {
        if let Err(err) = finish(pool, home, &id, true).await {
            // One externally edited file must not block independent recovery.
            failure = Some(err);
        }
    }
    failure.map_or(Ok(()), Err)
}

async fn finish(pool: &SqlitePool, home: &Path, id: &str, recovering: bool) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = sqlx::query("SELECT v.*,p.dream_id,p.diff,p.rationale,p.status AS proposal_status FROM dream_skill_versions v JOIN dream_skill_proposals p ON p.id=v.proposal_id WHERE v.proposal_id=?1").bind(id).fetch_optional(&mut *tx).await?.ok_or_else(|| AppError::NotFound("skill version".into()))?;
    let state: String = row.try_get("state")?;
    if !matches!(state.as_str(), "activating" | "rolling_back") {
        tx.commit().await?;
        return Ok(());
    }
    let proposal_status: String = row.try_get("proposal_status")?;
    if state == "activating" && !matches!(proposal_status.as_str(), "proposed" | "acknowledged") {
        return Err(conflict("proposal decision changed during activation"));
    }
    let skill: String = row.try_get("skill")?;
    let before: Vec<u8> = row.try_get("before_content")?;
    let after: Vec<u8> = row.try_get("after_content")?;
    let before_hash: String = row.try_get("before_hash")?;
    let after_hash: String = row.try_get("after_hash")?;
    if sha256_hex(&before) != before_hash || sha256_hex(&after) != after_hash {
        return Err(conflict("skill version journal is corrupt"));
    }
    let final_state = if state == "activating" {
        "active"
    } else {
        "rolled_back"
    };
    if before.is_empty() {
        let path = home.join("skills").join(&skill).join("SKILL.md");
        if state == "activating" {
            if std::fs::symlink_metadata(&path).is_ok() {
                if read_image(home, &skill)? != after {
                    return Err(conflict(
                        "skill already exists or changed during pending creation",
                    ));
                }
            } else {
                write_new_atomic(home, &skill, &after)?;
            }
        } else if std::fs::symlink_metadata(&path).is_ok() {
            let checked = checked_path(home, &skill)?;
            if read_image(home, &skill)? != after {
                return Err(conflict(
                    "skill changed during pending rollback; recovery requires review",
                ));
            }
            std::fs::remove_file(&checked)?;
            if let Some(dir) = checked.parent() {
                let _ = std::fs::remove_dir(dir);
            }
        }
    } else {
        let (source, target) = if state == "activating" {
            (&before, &after)
        } else {
            (&after, &before)
        };
        let current = read_image(home, &skill)?;
        if current == *source {
            let automatic: bool = row.try_get("automatic")?;
            // On startup an unused automatic journal goes back through the current
            // model, enabled-skill and idle checks. A completed rename is finalized below.
            if state == "activating"
                && automatic
                && (recovering || !super::learning::eligible(tx.as_mut(), id).await?)
            {
                sqlx::query("DELETE FROM dream_skill_versions WHERE proposal_id=?1")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
                return Err(conflict("automatic skill activation is no longer eligible"));
            }
            replace(home, &skill, source, target)?;
        } else if current != *target {
            return Err(conflict(
                "skill changed during pending transition; recovery requires review",
            ));
        }
    }
    let now = Utc::now().to_rfc3339();
    if state == "activating" {
        sqlx::query("UPDATE dream_skill_proposals SET status='applied',decided_at=COALESCE(decided_at,?2),applied_at=?2 WHERE id=?1 AND status IN ('proposed','acknowledged')").bind(id).bind(&now).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE dream_skill_versions SET state=?2,updated_at=?3 WHERE proposal_id=?1")
        .bind(id)
        .bind(final_state)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    let dream_id: String = row.try_get("dream_id")?;
    let diff: String = row.try_get("diff")?;
    let rationale: String = row.try_get("rationale")?;
    let scope = format!("skill:{skill}");
    sim::record_in(
        &mut tx,
        &NewSimEntry {
            dream_id: Some(&dream_id),
            change_id: None,
            proposal_id: Some(id),
            record_id: None,
            issue_key: &scope,
            target_scope: &scope,
            target_model: if row.try_get::<bool, _>("automatic")? {
                "automatic"
            } else {
                "operator"
            },
            edit_diff: &diff,
            rationale: &rationale,
            predicted_effect: if state == "activating" {
                "applied skill proposal"
            } else {
                "rolled back skill proposal"
            },
            status: if state == "activating" {
                "applied"
            } else {
                "reverted"
            },
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const BEFORE: &str = "---\nname: deploy\ndescription: Deployment.\n---\n\n# Invariants\nDo not force push.\n\n# Steps\nTest.\n";
    const AFTER: &str = "---\nname: deploy\ndescription: Deployment.\n---\n\n# Invariants\nDo not force push.\n\n# Steps\nTest twice.\n";

    async fn fixture() -> (tempfile::TempDir, SqlitePool, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap();
        let dir = home.path().join("skills/deploy");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("SKILL.md");
        std::fs::write(&path, BEFORE).unwrap();
        sqlx::query("INSERT INTO dream_runs(id,trigger,status,started_at) VALUES('dream','manual','running','now')").execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO dream_skill_proposals(id,dream_id,skill,base_hash,candidate,diff,rationale,evidence_json,through_sequence,status,created_at) VALUES('p','dream','deploy',?1,?2,'diff','reason','[]',0,'proposed','now')").bind(sha256_hex(BEFORE.as_bytes())).bind(AFTER).execute(&pool).await.unwrap();
        (home, pool, path)
    }

    #[tokio::test]
    async fn activation_rollback_and_external_edit_protection() {
        let (home, pool, path) = fixture().await;
        activate(&pool, home.path(), "p").await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), AFTER);
        std::fs::write(&path, "user edit").unwrap();
        assert!(rollback(&pool, home.path(), "p").await.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "user edit");
        std::fs::write(&path, AFTER).unwrap();
        rollback(&pool, home.path(), "p").await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), BEFORE);
        let state: String =
            sqlx::query_scalar("SELECT state FROM dream_skill_versions WHERE proposal_id='p'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(state, "rolled_back");
        let audit: i64 =
            sqlx::query_scalar("SELECT count(*) FROM dream_sim_entries WHERE proposal_id='p'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(audit, 2);
    }

    #[tokio::test]
    async fn recovery_finishes_interrupted_write_and_refuses_unknown_content() {
        let (home, pool, path) = fixture().await;
        activate(&pool, home.path(), "p").await.unwrap();
        sqlx::query("UPDATE dream_skill_versions SET state='rolling_back' WHERE proposal_id='p'")
            .execute(&pool)
            .await
            .unwrap();
        std::fs::write(&path, "user edit").unwrap();
        assert!(recover(&pool, home.path()).await.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "user edit");
        std::fs::write(&path, BEFORE).unwrap();
        recover(&pool, home.path()).await.unwrap();
        let state: String =
            sqlx::query_scalar("SELECT state FROM dream_skill_versions WHERE proposal_id='p'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(state, "rolled_back");
    }

    #[tokio::test]
    async fn create_playbook_proposal_writes_atomically_conflicts_if_exists_and_rolls_back() {
        let home = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO dream_runs(id,trigger,status,started_at) VALUES('d','manual','running','now')")
            .execute(&pool)
            .await
            .unwrap();
        let playbook = "---\nname: weekly-triage\ndescription: Weekly triage playbook.\nmetadata:\n  playbook: \"true\"\n  default_schedule: \"0 9 * * 1\"\n---\n\n# Steps\n\nCheck open issues.\n";
        sqlx::query(
            "INSERT INTO dream_skill_proposals(id,dream_id,skill,base_hash,candidate,diff,rationale,evidence_json,through_sequence,status,created_at) \
             VALUES('pb','d','weekly-triage','',?1,'diff','reason','[]',0,'proposed','now')",
        )
        .bind(playbook)
        .execute(&pool)
        .await
        .unwrap();

        // Apply creates the new SKILL.md cleanly.
        activate(&pool, home.path(), "pb").await.unwrap();
        let created_path = home.path().join("skills/weekly-triage/SKILL.md");
        assert_eq!(std::fs::read_to_string(&created_path).unwrap(), playbook);

        // Rollback removes the created file and its empty skill directory when untouched,
        // marks the version 'rolled_back', and emits 'rolled_back' without a spurious
        // 'dismissed' event from dream_archive_skill_status.
        rollback(&pool, home.path(), "pb").await.unwrap();
        assert!(!created_path.exists());
        assert!(!created_path.parent().unwrap().exists());
        let version_state: String =
            sqlx::query_scalar("SELECT state FROM dream_skill_versions WHERE proposal_id = 'pb'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(version_state, "rolled_back");
        let events: Vec<String> = sqlx::query_scalar(
            "SELECT status FROM dream_proposal_events WHERE proposal_id = 'pb' ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(events, ["proposed", "applied", "rolled_back"]);

        // Existing file blocks creation with Conflict.
        sqlx::query(
            "INSERT INTO dream_skill_proposals(id,dream_id,skill,base_hash,candidate,diff,rationale,evidence_json,through_sequence,status,created_at) \
             VALUES('pb2','d','weekly-triage','',?1,'diff','reason','[]',0,'proposed','now')",
        )
        .bind(playbook)
        .execute(&pool)
        .await
        .unwrap();
        std::fs::create_dir_all(created_path.parent().unwrap()).unwrap();
        std::fs::write(&created_path, "existing content").unwrap();
        let err = activate(&pool, home.path(), "pb2").await.unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
        assert_eq!(
            std::fs::read_to_string(&created_path).unwrap(),
            "existing content"
        );
    }

    #[tokio::test]
    async fn update_rejects_stripping_playbook_frontmatter() {
        let home = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap();
        let base = "---\nname: digest\ndescription: Daily digest.\nmetadata:\n  playbook: \"true\"\n  default_schedule: \"0 9 * * *\"\n  needs: \"github\"\n---\n\n# Steps\n\nSummarize.\n";
        let stripped =
            "---\nname: digest\ndescription: Daily digest.\n---\n\n# Steps\n\nSummarize more.\n";
        let dir = home.path().join("skills/digest");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), base).unwrap();
        sqlx::query("INSERT INTO dream_runs(id,trigger,status,started_at) VALUES('d','manual','running','now')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO dream_skill_proposals(id,dream_id,skill,base_hash,candidate,diff,rationale,evidence_json,through_sequence,status,created_at) \
             VALUES('p-strip','d','digest',?1,?2,'diff','reason','[]',0,'proposed','now')",
        )
        .bind(sha256_hex(base.as_bytes()))
        .bind(stripped)
        .execute(&pool)
        .await
        .unwrap();
        let err = activate(&pool, home.path(), "p-strip").await.unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }
}
