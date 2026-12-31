//! Failure modes: a bot's private files imported as General Memory, an import that fails half
//! way and leaves files renamed or rows written, and a retry that adds rows twice.
use std::fs;

use sqlx::Row;

use super::*;

fn old_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    fs::create_dir_all(root.join("memory/daily")).unwrap();
    fs::create_dir_all(root.join("memory/agents/scout")).unwrap();
    fs::create_dir_all(root.join("agents/scout")).unwrap();
    fs::write(
        root.join("MEMORY.md"),
        "# MEMORY\n\nThe user prefers tabs.\n\nDeploys happen on Fridays.\n",
    )
    .unwrap();
    fs::write(
        root.join("memory/daily/2026-11-01.md"),
        "Met about invoices.\n",
    )
    .unwrap();
    fs::write(
        root.join("agents/scout/MEMORY.md"),
        "Prefer primary RFC drafts.\n",
    )
    .unwrap();
    fs::write(
        root.join("memory/agents/scout/tasks.md"),
        "## 2026-11-01T10:00:00Z\n\n**Task**: Check RFC\n**Outcome**: private-task-token-99\n\n---\n\n\
         ## 2026-11-02T10:00:00Z\n\n**Task**: Check draft\n**Outcome**: done\n\n---\n\n",
    )
    .unwrap();
    home
}

async fn general_texts(pool: &SqlitePool) -> Vec<(String, String, String)> {
    sqlx::query(
        "SELECT content, provenance, scope FROM memory_lessons WHERE provenance GLOB 'legacy:import:*' ORDER BY content",
    )
    .fetch_all(pool)
    .await
    .unwrap()
    .into_iter()
    .map(|row| (row.get("content"), row.get("provenance"), row.get("scope")))
    .collect()
}

#[tokio::test]
async fn files_become_scoped_rows_and_are_renamed_once() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let home = old_home();
    let report = import_memory_files(&pool, home.path()).await.unwrap();
    assert_eq!(
        report,
        ImportReport {
            files: 4,
            records: 3,
            seat_notes: 1,
            tasks: 2
        }
    );

    let general = general_texts(&pool).await;
    let texts: Vec<&str> = general.iter().map(|(text, ..)| text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Deploys happen on Fridays.",
            "Met about invoices.",
            "The user prefers tabs."
        ]
    );
    assert!(general.iter().all(|(_, _, scope)| scope == "general"));
    assert!(general[2].1.contains("MEMORY.md#L3"), "{:?}", general[2]);
    assert!(
        !general
            .iter()
            .any(|(text, ..)| text.contains("private-task-token-99") || text.contains("RFC")),
        "a bot's private files must not become General Memory"
    );

    let archived: String = sqlx::query_scalar(
        "SELECT text FROM bot_notes WHERE bot_id='scout' AND version=1 AND source='import'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(archived, "Prefer primary RFC drafts.");
    let notes = super::super::unified::search(&pool, &["bot:scout".into()], "draft", 5)
        .await
        .unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].content, "Prefer primary RFC drafts.");
    assert_eq!(notes[0].provenance, "legacy:notes:import");
    let log: Vec<(String, String)> = sqlx::query_as(
        "SELECT task, outcome FROM bot_task_log WHERE bot_id='scout' ORDER BY created_at",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        log,
        [
            ("Check RFC".into(), "private-task-token-99".into()),
            ("Check draft".into(), "done".into()),
        ]
    );

    let root = home.path();
    assert!(!root.join("MEMORY.md").exists());
    assert!(root.join("MEMORY.md.imported").exists());
    assert!(root.join("memory/agents/scout/tasks.md.imported").exists());
    assert!(root.join("agents/scout/MEMORY.md.imported").exists());

    // The import runs once: a file an agent writes later never becomes a record.
    fs::write(root.join("MEMORY.md"), "Injected after the import.\n").unwrap();
    assert_eq!(
        import_memory_files(&pool, root).await.unwrap(),
        ImportReport::default()
    );
    assert!(root.join("MEMORY.md").exists());
    assert_eq!(general_texts(&pool).await.len(), 3);
}

#[tokio::test]
async fn a_failed_import_leaves_every_file_and_no_row_then_a_retry_imports_once() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let home = old_home();
    let root = home.path();
    sqlx::query("ALTER TABLE bot_notes RENAME TO seat_notes_away")
        .execute(&pool)
        .await
        .unwrap();
    assert!(import_memory_files(&pool, root).await.is_err());
    for file in [
        "MEMORY.md",
        "memory/daily/2026-11-01.md",
        "agents/scout/MEMORY.md",
        "memory/agents/scout/tasks.md",
    ] {
        assert!(root.join(file).exists(), "{file} must be left as it was");
    }
    assert!(general_texts(&pool).await.is_empty());

    sqlx::query("ALTER TABLE seat_notes_away RENAME TO bot_notes")
        .execute(&pool)
        .await
        .unwrap();
    let report = import_memory_files(&pool, root).await.unwrap();
    assert_eq!((report.records, report.seat_notes, report.tasks), (3, 1, 2));
}

#[tokio::test]
async fn a_file_that_cannot_be_renamed_is_imported_and_never_read_again() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let home = old_home();
    let root = home.path();
    let report = import_with(&pool, root, |from, to| {
        if from.ends_with("MEMORY.md") && from.parent() == Some(root) {
            return Err(std::io::Error::other("disk full"));
        }
        fs::rename(from, to)
    })
    .await
    .unwrap();
    assert_eq!(report.records, 3);
    assert!(root.join("MEMORY.md").exists());
    assert_eq!(
        import_memory_files(&pool, root).await.unwrap(),
        ImportReport::default()
    );
    assert_eq!(general_texts(&pool).await.len(), 3);
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_out_of_the_home_is_never_read() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.md"), "outside secret\n").unwrap();
    fs::create_dir_all(home.path().join("memory")).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.md"),
        home.path().join("memory/link.md"),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.md"),
        home.path().join("MEMORY.md"),
    )
    .unwrap();
    assert_eq!(
        import_memory_files(&pool, home.path()).await.unwrap(),
        ImportReport::default()
    );
    assert!(outside.path().join("secret.md").exists());
}

#[test]
fn rejects_invalid_legacy_bot_names() {
    for name in ["../escape", "a/b", r"a\b", "", ".hidden", "a\nb"] {
        assert!(validate_name(name).is_err());
    }
    assert!(validate_name("scout").is_ok());
}
