use serde_json::json;

use super::*;

async fn pool() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&dir.path().join("office.db"))
        .await
        .unwrap();
    for migration in [
        include_str!("../../../../spaces/office/migrations/001_office_pages.sql"),
        include_str!("../../../../spaces/office/migrations/002_office_page_authors.sql"),
    ] {
        sqlx::raw_sql(migration).execute(&pool).await.unwrap();
    }
    (dir, pool)
}

fn page(title: &str, parent: Option<&str>) -> NewPage {
    NewPage {
        title: title.into(),
        section: None,
        parent_id: parent.map(Into::into),
        markdown: None,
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
            markdown: None,
        },
        Writer::Operator,
    )
    .await
    .unwrap();
    let child = create(
        &pool,
        page("Books", Some(&parent.summary.id)),
        Writer::Operator,
    )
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
    let parent = create(&pool, page("Product", None), Writer::Operator)
        .await
        .unwrap();
    let pid = parent.summary.id.clone();
    let child = create(&pool, page("Roadmap", Some(&pid)), Writer::Operator)
        .await
        .unwrap();
    let cid = child.summary.id.clone();
    let other = create(&pool, page("Other", Some(&pid)), Writer::Operator)
        .await
        .unwrap();

    // No new page under a page in Trash, and only a page in Trash is deleted for good.
    assert!(matches!(
        delete_forever(&pool, &pid).await,
        Err(AppError::Refused {
            code: "page_not_in_trash",
            ..
        })
    ));
    update(&pool, &pid, trash(true), Writer::Operator)
        .await
        .unwrap();
    assert!(create(&pool, page("Late", Some(&pid)), Writer::Operator)
        .await
        .is_err());
    // A child in Trash only through its parent can be deleted for good.
    delete_forever(&pool, &other.summary.id).await.unwrap();

    // A child trashed with its parent, then restored alone, moves to the top of its section.
    update(&pool, &cid, trash(true), Writer::Operator)
        .await
        .unwrap();
    let restored = update(&pool, &cid, trash(false), Writer::Operator)
        .await
        .unwrap();
    assert!(!restored.summary.trashed);
    assert_eq!(restored.summary.parent_id, None);

    // Deleting a page for good deletes its children.
    let grandchild = create(&pool, page("Q1", Some(&cid)), Writer::Operator)
        .await
        .unwrap();
    update(&pool, &cid, trash(true), Writer::Operator)
        .await
        .unwrap();
    delete_forever(&pool, &cid).await.unwrap();
    assert!(get(&pool, &grandchild.summary.id).await.is_err());
    assert!(get(&pool, &pid).await.is_ok());
}

#[tokio::test]
async fn an_edit_keeps_the_trash_time() {
    let (_dir, pool) = pool().await;
    let p = create(&pool, page("Old", None), Writer::Operator)
        .await
        .unwrap();
    update(&pool, &p.summary.id, trash(true), Writer::Operator)
        .await
        .unwrap();
    let edited = update(
        &pool,
        &p.summary.id,
        PagePatch {
            title: Some("Older".into()),
            ..PagePatch::default()
        },
        Writer::Operator,
    )
    .await
    .unwrap();
    assert!(edited.summary.trashed);
}

#[tokio::test]
async fn a_patch_changes_only_what_it_names() {
    let (_dir, pool) = pool().await;
    let p = create(&pool, page("Notes", None), Writer::Operator)
        .await
        .unwrap();
    let id = p.summary.id;
    update(
        &pool,
        &id,
        PagePatch {
            blocks: Some(json!([{ "id": "b1", "type": "paragraph", "text": "kept" }])),
            ..PagePatch::default()
        },
        Writer::Operator,
    )
    .await
    .unwrap();
    // A trash sent after the save keeps the saved blocks and title.
    let trashed = update(&pool, &id, trash(true), Writer::Operator)
        .await
        .unwrap();
    assert!(trashed.summary.trashed);
    assert_eq!(trashed.summary.title, "Notes");
    assert_eq!(trashed.blocks[0].text, "kept");
}

#[tokio::test]
async fn a_title_keeps_its_spaces_while_typed() {
    let (_dir, pool) = pool().await;
    let p = create(&pool, page("", None), Writer::Operator)
        .await
        .unwrap();
    let typed = PagePatch {
        title: Some("Release ".into()),
        ..PagePatch::default()
    };
    let saved = update(&pool, &p.summary.id, typed, Writer::Operator)
        .await
        .unwrap();
    assert_eq!(saved.summary.title, "Release ");
}

#[tokio::test]
async fn the_first_recorded_conversation_wins() {
    let (_dir, pool) = pool().await;
    let p = create(&pool, page("Notes", None), Writer::Operator)
        .await
        .unwrap();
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
            create(&pool, page(&format!("p{i}"), None), Writer::Operator)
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

fn body(markdown: &str) -> PagePatch {
    PagePatch {
        markdown: Some(markdown.into()),
        ..PagePatch::default()
    }
}

fn refused<T>(result: Result<T>, code: &str) -> bool {
    matches!(result, Err(AppError::Refused { code: got, .. }) if got == code)
}

#[tokio::test]
async fn a_bot_writes_only_its_own_team_pages() {
    let (_dir, pool) = pool().await;
    let scout = Writer::Bot("scout");
    let mine = create(&pool, page("Report", None), scout).await.unwrap();
    assert_eq!(mine.summary.created_by.as_deref(), Some("scout"));
    assert_eq!(mine.summary.section, Section::Team);
    let id = mine.summary.id.clone();

    // Its own page: the body changes; Trash stays the operator's.
    let edited = update(&pool, &id, body("# Done"), scout).await.unwrap();
    assert_eq!(edited.blocks[0].kind, BlockKind::Heading);
    assert!(refused(
        update(&pool, &id, trash(true), scout).await,
        "bots_do_not_trash"
    ));

    // Not the operator's page, not another bot's, not Private.
    let operators = create(&pool, page("Plan", None), Writer::Operator)
        .await
        .unwrap();
    let theirs = create(&pool, page("Theirs", None), Writer::Bot("main"))
        .await
        .unwrap();
    for other in [&operators.summary.id, &theirs.summary.id] {
        assert!(refused(
            update(&pool, other, body("x"), scout).await,
            "page_not_yours"
        ));
    }
    let private = || NewPage {
        section: Some(Section::Private),
        ..page("Diary", None)
    };
    assert!(refused(
        create(&pool, private(), scout).await,
        "private_section"
    ));
    let diary = create(&pool, private(), Writer::Operator).await.unwrap();
    let under = page("Child", Some(&diary.summary.id));
    assert!(refused(
        create(&pool, under, scout).await,
        "private_section"
    ));

    // A bot's page under the operator's Team page is fine; once in Trash it is frozen.
    let child = create(&pool, page("Notes", Some(&operators.summary.id)), scout)
        .await
        .unwrap();
    update(&pool, &operators.summary.id, trash(true), Writer::Operator)
        .await
        .unwrap();
    assert!(refused(
        update(&pool, &child.summary.id, body("x"), scout).await,
        "page_in_trash"
    ));

    // The operator edits a bot's page.
    assert!(update(&pool, &id, body("ok"), Writer::Operator)
        .await
        .is_ok());
}

#[test]
fn markdown_becomes_blocks() {
    let blocks = markdown::to_blocks(
        "# Release 0.2\n\nFirst line\nsecond line\n\n- [ ] Ship\n- [x] Test\n> Note\n> more\n\n\
         | Name | Type |\n| --- | :-: |\n| Upload | Fix |\n| Board | |\n\n```\n# not a heading\n```\n- plain",
    );
    let kinds: Vec<_> = blocks
        .iter()
        .map(|b| (b.kind, b.text.as_str(), b.checked))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (BlockKind::Heading, "Release 0.2", false),
            (BlockKind::Paragraph, "First line\nsecond line", false),
            (BlockKind::Todo, "Ship", false),
            (BlockKind::Todo, "Test", true),
            (BlockKind::Callout, "Note\nmore", false),
            (BlockKind::Table, "", false),
            (BlockKind::Paragraph, "```\n# not a heading\n```", false),
            (BlockKind::Paragraph, "- plain", false),
        ]
    );
    let table = blocks[5].table.as_ref().unwrap();
    let names: Vec<_> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Name", "Type"]);
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.rows[1].cells.get("c2"), None);
    assert!(check_blocks(serde_json::to_value(&blocks).unwrap()).is_ok());
    // Both bodies at once are refused.
    assert!(body_blocks(Some(json!([])), Some("x".into())).is_err());
}

#[test]
fn markdown_keeps_every_cell_and_stops_at_the_limit() {
    // CRLF line ends, and a row wider than its header widens the table.
    let blocks = markdown::to_blocks("# Plan\r\n\r\n| A |\r\n| --- |\r\n| 1 | 2 |\r\n");
    assert_eq!(blocks[0].text, "Plan");
    let table = blocks[1].table.as_ref().unwrap();
    assert_eq!(table.columns.len(), 2);
    assert_eq!(table.rows[0].cells.get("c2").map(String::as_str), Some("2"));
    // An oversized body is refused, built only one block past the limit.
    let long = "- [ ] x\n".repeat(MAX_BLOCKS * 3);
    assert_eq!(markdown::to_blocks(&long).len(), MAX_BLOCKS + 1);
    assert!(body_blocks(None, Some(long)).is_err());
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
