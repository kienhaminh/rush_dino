use serde_json::json;

use super::*;

async fn pool() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&dir.path().join("office.db"))
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../../../spaces/office/migrations/001_office_pages.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    (dir, pool)
}

fn page(title: &str, parent: Option<&str>) -> NewPage {
    NewPage {
        title: title.into(),
        section: None,
        parent_id: parent.map(Into::into),
    }
}

fn trash(value: bool) -> PagePatch {
    PagePatch {
        trashed: Some(value),
        ..PagePatch::default()
    }
}

#[tokio::test]
async fn child_page_takes_its_parents_section() {
    let (_dir, pool) = pool().await;
    let parent = create(
        &pool,
        NewPage {
            title: "Reading".into(),
            section: Some(Section::Private),
            parent_id: None,
        },
    )
    .await
    .unwrap();
    let child = create(&pool, page("Books", Some(&parent.summary.id)))
        .await
        .unwrap();
    assert_eq!(child.summary.section, Section::Private);
    assert_eq!(
        child.summary.parent_id.as_deref(),
        Some(&*parent.summary.id)
    );
}

#[tokio::test]
async fn trash_restore_and_delete_follow_the_tree() {
    let (_dir, pool) = pool().await;
    let parent = create(&pool, page("Product", None)).await.unwrap();
    let pid = parent.summary.id.clone();
    let child = create(&pool, page("Roadmap", Some(&pid))).await.unwrap();
    let cid = child.summary.id.clone();
    let other = create(&pool, page("Other", Some(&pid))).await.unwrap();

    // No new page under a page in Trash, and only a page in Trash is deleted for good.
    assert!(matches!(
        delete_forever(&pool, &pid).await,
        Err(AppError::Refused {
            code: "page_not_in_trash",
            ..
        })
    ));
    update(&pool, &pid, trash(true)).await.unwrap();
    assert!(create(&pool, page("Late", Some(&pid))).await.is_err());
    // A child in Trash only through its parent can be deleted for good.
    delete_forever(&pool, &other.summary.id).await.unwrap();

    // A child trashed with its parent, then restored alone, moves to the top of its section.
    update(&pool, &cid, trash(true)).await.unwrap();
    let restored = update(&pool, &cid, trash(false)).await.unwrap();
    assert!(!restored.summary.trashed);
    assert_eq!(restored.summary.parent_id, None);

    // Deleting a page for good deletes its children.
    let grandchild = create(&pool, page("Q1", Some(&cid))).await.unwrap();
    update(&pool, &cid, trash(true)).await.unwrap();
    delete_forever(&pool, &cid).await.unwrap();
    assert!(get(&pool, &grandchild.summary.id).await.is_err());
    assert!(get(&pool, &pid).await.is_ok());
}

#[tokio::test]
async fn an_edit_keeps_the_trash_time() {
    let (_dir, pool) = pool().await;
    let p = create(&pool, page("Old", None)).await.unwrap();
    update(&pool, &p.summary.id, trash(true)).await.unwrap();
    let edited = update(
        &pool,
        &p.summary.id,
        PagePatch {
            title: Some("Older".into()),
            ..PagePatch::default()
        },
    )
    .await
    .unwrap();
    assert!(edited.summary.trashed);
}

#[tokio::test]
async fn a_patch_changes_only_what_it_names() {
    let (_dir, pool) = pool().await;
    let p = create(&pool, page("Notes", None)).await.unwrap();
    let id = p.summary.id;
    update(
        &pool,
        &id,
        PagePatch {
            blocks: Some(json!([{ "id": "b1", "type": "paragraph", "text": "kept" }])),
            ..PagePatch::default()
        },
    )
    .await
    .unwrap();
    // A trash sent after the save keeps the saved blocks and title.
    let trashed = update(&pool, &id, trash(true)).await.unwrap();
    assert!(trashed.summary.trashed);
    assert_eq!(trashed.summary.title, "Notes");
    assert_eq!(trashed.blocks[0].text, "kept");
}

#[tokio::test]
async fn a_title_keeps_its_spaces_while_typed() {
    let (_dir, pool) = pool().await;
    let p = create(&pool, page("", None)).await.unwrap();
    let typed = PagePatch {
        title: Some("Release ".into()),
        ..PagePatch::default()
    };
    let saved = update(&pool, &p.summary.id, typed).await.unwrap();
    assert_eq!(saved.summary.title, "Release ");
}

#[tokio::test]
async fn the_first_recorded_conversation_wins() {
    let (_dir, pool) = pool().await;
    let p = create(&pool, page("Notes", None)).await.unwrap();
    let id = p.summary.id;
    assert_eq!(set_conversation(&pool, &id, "c1").await.unwrap(), "c1");
    assert_eq!(set_conversation(&pool, &id, "c2").await.unwrap(), "c1");
}

#[tokio::test]
async fn pages_made_in_the_same_second_keep_their_order() {
    let (_dir, pool) = pool().await;
    let mut made = Vec::new();
    for i in 0..5 {
        made.push(
            create(&pool, page(&format!("p{i}"), None))
                .await
                .unwrap()
                .summary
                .id,
        );
    }
    let listed: Vec<_> = list(&pool)
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect();
    assert_eq!(listed, made);
}

#[test]
fn blocks_are_checked() {
    let table = |cells: serde_json::Value, group: Option<&str>| {
        json!([{ "id": "t", "type": "table", "table": {
            "name": "Changes",
            "columns": [{ "id": "name", "name": "Name" }, { "id": "kind", "name": "Type" }],
            "rows": [{ "id": "r1", "cells": cells }],
            "view": "board",
            "groupBy": group,
        }}])
    };
    assert!(check_blocks(table(json!({ "name": "Fix", "kind": "Fix" }), Some("kind"))).is_ok());
    assert!(check_blocks(table(json!({ "nope": "x" }), None)).is_err());
    assert!(check_blocks(table(json!({}), Some("nope"))).is_err());
    assert!(check_blocks(json!([{ "id": "a", "type": "table" }])).is_err());
    assert!(check_blocks(json!([{ "id": "a", "type": "script", "text": "x" }])).is_err());
    assert!(
        check_blocks(json!([{ "id": "a", "type": "todo", "text": "x", "html": "<b>" }])).is_err()
    );
    let many: Vec<_> = (0..=MAX_BLOCKS)
        .map(|i| json!({ "id": format!("b{i}"), "type": "paragraph" }))
        .collect();
    assert!(check_blocks(json!(many)).is_err());
    let big = "x".repeat(MAX_BLOCKS_BYTES);
    assert!(check_blocks(json!([{ "id": "a", "type": "paragraph", "text": big }])).is_err());
}

#[test]
fn properties_are_checked() {
    let ok = check_properties(json!({
        "status": "in_review", "owner": " main ", "tags": ["Release", " "], "shipDate": "2026-12-02"
    }))
    .unwrap();
    assert_eq!(ok.owner.as_deref(), Some("main"));
    assert_eq!(ok.tags, vec!["Release".to_owned()]);
    assert!(check_properties(json!({ "status": "shipped" })).is_err());
    assert!(check_properties(json!({ "shipDate": "2 Dec" })).is_err());
    assert!(check_properties(json!({ "tags": vec!["a"; MAX_TAGS + 1] })).is_err());
    assert!(check_properties(json!({ "color": "red" })).is_err());
}
