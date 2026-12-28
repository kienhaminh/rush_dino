//! Files moved, copied, deleted and changed in their own format.
use super::{
    tests::{complete, request, space_with_device_grant, PAYLOADS},
    *,
};

async fn linked() -> (tempfile::TempDir, SqlitePool) {
    let temp = tempfile::tempdir().unwrap();
    let pool = space_with_device_grant(&temp).await;
    sqlx::query(
        "INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) \
         VALUES ('s','f','Reports','folder',NULL,'rev'), \
                ('s','n','notes.md','doc',90,'rev'), \
                ('s','m','Reports/may.md','doc',90,'rev'), \
                ('s','b','budget.xlsx','other',9000,'rev'), \
                ('s','c','Home.canvas','canvas',NULL,'rev')",
    )
    .execute(&pool)
    .await
    .unwrap();
    (temp, pool)
}

async fn claim(pool: &SqlitePool, supports_files: bool) -> Value {
    let claim = Request {
        bot_access: true,
        supports_create: true,
        supports_files,
        ..request("claim", None)
    };
    execute(pool, "s", claim).await.unwrap().0["job"].clone()
}

async fn ask(
    pool: &SqlitePool,
    path: &str,
    operation: &str,
    creation: Creation<'_>,
) -> Result<Value> {
    enqueue_create(pool, "s", path, operation, creation, "bot", "chat").await
}

fn cells() -> Creation<'static> {
    let cells =
        json!([{"cell": "Costs!B2", "value": 1500000}, {"cell": "B9", "value": "=SUM(B2:B8)"}]);
    Creation::Cells(serde_json::from_value(cells).unwrap())
}

#[tokio::test]
async fn folder_retry_checks_the_exact_directory_on_device() {
    let (_temp, pool) = linked().await;
    for path in ["reports", "notes.md"] {
        assert!(ask(&pool, path, path, Creation::Template("folder"))
            .await
            .is_err());
    }
    ask(&pool, "Reports", "retry", Creation::Template("folder"))
        .await
        .unwrap();
    assert_eq!(claim(&pool, true).await["path"], "Reports");
}

#[tokio::test]
async fn a_move_goes_to_a_device_that_can_and_ends_at_its_new_path() {
    let (_temp, pool) = linked().await;
    let to = "Reports/june.md";
    ask(&pool, "notes.md", "move", Creation::Move(to))
        .await
        .unwrap();
    // The same request again is the same job, another destination is not.
    ask(&pool, "notes.md", "move", Creation::Move(to))
        .await
        .unwrap();
    let other = Creation::Move("june.md");
    assert!(ask(&pool, "notes.md", "move", other).await.is_err());

    // An app from before this waits for its update, and the bot is not told it failed.
    assert!(claim(&pool, false).await.is_null());
    let job = claim(&pool, true).await;
    assert_eq!(job["localId"], "move");
    assert_eq!(job["path"], "notes.md");
    assert_eq!(job["request"], json!({"into": to}));
    assert!(complete(&pool, &job, "notes.md", |_| {}).await.is_err());
    complete(&pool, &job, to, |_| {}).await.unwrap();
    let done = status_for(&pool, "s", "move", "bot", "chat").await.unwrap();
    assert_eq!(done["kind"], "move");
    assert_eq!(done["to"], to);
    assert_eq!(
        (&done["state"], &done["result"]),
        (&json!("completed"), &json!(to))
    );
}

#[tokio::test]
async fn what_goes_to_the_trash_needs_no_place_and_a_failure_says_why() {
    let (_temp, pool) = linked().await;
    ask(&pool, "Home.canvas", "drop", Creation::Trash)
        .await
        .unwrap();
    let job = claim(&pool, true).await;
    assert_eq!(
        (&job["localId"], &job["request"]),
        (&json!("trash"), &Value::Null)
    );
    complete(&pool, &job, "failed", |done| {
        done.reason = Some("It is open".into());
    })
    .await
    .unwrap();
    let done = status_for(&pool, "s", "drop", "bot", "chat").await.unwrap();
    assert_eq!(done["kind"], "trash");
    assert_eq!(
        (&done["result"], &done["reason"]),
        (&json!("failed"), &json!("It is open"))
    );
    assert!(ask(&pool, "gone.md", "none", Creation::Trash)
        .await
        .is_err());
}

// Failure cases: a file is lost under another one, leaves My Space, or is called what it is not.
#[tokio::test]
async fn names_a_file_cannot_have_are_refused_before_the_device_is_asked() {
    let (_temp, pool) = linked().await;
    let refused = [
        ("notes.md", "Reports/May.md", "already exists"),
        ("notes.md", "Old/notes.md", "create_folder"),
        ("notes.md", "../notes.md", ""),
        ("notes.md", "Reports/.notes.md", "path in My Space"),
        ("notes.md", ".ssh/id.md", "path in My Space"),
        ("notes.md", "notes.md", "another place"),
        ("Reports", "Reports/2026", "another place"),
        ("notes.md", "notes.pdf", "copy_file"),
        ("budget.xlsx", "budget.csv", "keep its ending"),
        ("budget.xlsx", "budget", "keep its ending"),
        ("Reports", "Reports.canvas", "keep its ending"),
        ("Home.canvas", "Home.slides", "keep its ending"),
        ("gone.md", "back.md", "not found"),
    ];
    for (at, (path, to, why)) in refused.into_iter().enumerate() {
        let error = ask(&pool, path, &format!("no-{at}"), Creation::Move(to)).await;
        let error = error.expect_err(to).to_string();
        assert!(error.contains(why), "{path} to {to}: {error}");
    }
    let copies = [
        ("notes.md", "notes.docx", true),
        ("notes.md", "Reports/notes.pdf", true),
        ("notes.md", "notes.xlsx", false),
        ("notes.md", "notes.txt", true),
        ("budget.xlsx", "Reports/budget.xlsx", true),
        ("budget.xlsx", "budget.pdf", false),
        ("Home.canvas", "Home.pdf", true),
        ("Home.canvas", "Reports/Home 2.canvas", true),
        ("Home.canvas", "Home.canvas/Home 2.canvas", false),
        ("Home.canvas/Login.html", "Login.png", true),
        ("Reports", "Reports 2", true),
    ];
    for (at, (path, to, fits)) in copies.into_iter().enumerate() {
        let asked = ask(&pool, path, &format!("copy-{at}"), Creation::Copy(to)).await;
        assert_eq!(asked.is_ok(), fits, "{path} to {to}: {asked:?}");
    }
    // Another spelling of its own name is a rename, not another file.
    ask(&pool, "notes.md", "case", Creation::Move("Notes.md"))
        .await
        .unwrap();
}

#[tokio::test]
async fn cells_reach_the_device_but_never_the_database_and_its_notes_reach_the_bot() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    ask(&pool, "budget.xlsx", "fill", cells()).await.unwrap();
    assert!(claim(&pool, false).await.is_null());
    let job = claim(&pool, true).await;
    let sent =
        json!([{"cell": "Costs!B2", "value": "1500000"}, {"cell": "B9", "value": "=SUM(B2:B8)"}]);
    assert_eq!(job["cells"], json!({ "cells": sent }));
    let kept: String =
        sqlx::query_scalar("SELECT local_id || request || path FROM space_local_jobs")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!kept.contains("1500000"), "{kept}");
    complete(&pool, &job, "budget.xlsx", |done| {
        done.notes = vec!["#REF! is now in\nCosts!D2".into()];
    })
    .await
    .unwrap();
    let done = status_for(&pool, "s", "fill", "bot", "chat").await.unwrap();
    assert_eq!(done["notes"], json!(["#REF! is now in Costs!D2"]));
    assert_eq!(done["result"], "budget.xlsx");
}

// Failure cases: text ends up in a file that then opens nowhere, or a bot is not told how to go on.
#[tokio::test]
async fn a_document_takes_only_the_changes_that_fit_it() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    let text = || Creation::Text {
        content: "# Plan".into(),
        revision: None,
    };
    for name in ["plan.docx", "plan.xlsx", "plan.md"] {
        ask(&pool, name, name, text()).await.unwrap();
    }
    let edits = || {
        Creation::Edits(vec![TextEdit {
            old_text: "a".into(),
            new_text: "b".into(),
            replace_all: false,
        }])
    };
    let refused = [
        ("plan.pdf", text(), "copy_file"),
        ("plan.pptx", text(), ".slides"),
        ("plan.docx", Creation::Template("file"), "Markdown"),
        ("budget.xlsx", edits(), "cells"),
        ("plan.pdf", edits(), "cannot be changed"),
        ("plan.doc", edits(), ".docx"),
        ("notes.md", cells(), "with edits"),
    ];
    for (at, (path, creation, why)) in refused.into_iter().enumerate() {
        let error = ask(&pool, path, &format!("no-{at}"), creation).await;
        let error = error.expect_err(path).to_string();
        assert!(error.contains(why), "{path}: {error}");
    }
}
